use crate::backend::shared::process::RpcProcess;
use crate::types::BackendEvent;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::ChildStdin;
use tokio::sync::{mpsc, oneshot, watch};

pub(in crate::backend) const RPC_WRITE_TIMEOUT: Duration = Duration::from_secs(5);
pub(in crate::backend) const CANCEL_WRITE_TIMEOUT: Duration = Duration::from_millis(150);
pub(in crate::backend) const INIT_STEP_TIMEOUT: Duration = Duration::from_secs(30);

pub(in crate::backend) enum RpcWriteResult {
    Written,
    Cancelled,
    Err(String),
}

pub(in crate::backend) enum ReadResponseError {
    Cancelled,
    Err(String),
}

pub(in crate::backend) async fn write_rpc_best_effort(
    stdin: &mut ChildStdin,
    payload: &Value,
    timeout: Duration,
) {
    let Ok(mut line) = serde_json::to_string(payload) else {
        return;
    };
    line.push('\n');
    let _ = tokio::time::timeout(timeout, async {
        stdin.write_all(line.as_bytes()).await?;
        stdin.flush().await
    })
    .await;
}

pub(in crate::backend) async fn write_rpc_with_timeout(
    server: &str,
    stdin: &mut ChildStdin,
    payload: &Value,
    cancel_rx: &mut watch::Receiver<bool>,
    timeout: Duration,
) -> RpcWriteResult {
    if *cancel_rx.borrow() {
        return RpcWriteResult::Cancelled;
    }
    let mut line = match serde_json::to_string(payload) {
        Ok(s) => s,
        Err(e) => return RpcWriteResult::Err(e.to_string()),
    };
    line.push('\n');

    let write_fut = tokio::time::timeout(timeout, async {
        stdin.write_all(line.as_bytes()).await?;
        stdin.flush().await
    });
    tokio::pin!(write_fut);

    let mut cancel_open = true;
    loop {
        tokio::select! {
            changed = cancel_rx.changed(), if cancel_open => {
                if changed.is_err() {
                    cancel_open = false;
                    continue;
                }
                if *cancel_rx.borrow() {
                    return RpcWriteResult::Cancelled;
                }
            }
            res = &mut write_fut => {
                return match res {
                    Ok(Ok(())) => RpcWriteResult::Written,
                    Ok(Err(e)) => RpcWriteResult::Err(format!("Ошибка записи в {server}: {e}")),
                    Err(_) => RpcWriteResult::Err(format!(
                        "Таймаут записи в {server} (процесс перестал читать stdin)"
                    )),
                };
            }
        }
    }
}

pub(in crate::backend) async fn write_rpc(
    server: &str,
    proc: &mut RpcProcess,
    payload: &Value,
    cancel_rx: &mut watch::Receiver<bool>,
) -> RpcWriteResult {
    let Some(ref mut stdin) = proc.stdin else {
        return RpcWriteResult::Err(format!("Канал stdin {server} закрыт"));
    };
    write_rpc_with_timeout(server, stdin, payload, cancel_rx, RPC_WRITE_TIMEOUT).await
}

/// Wait for a UI response on `oneshot` while honoring cancellation cleanly.
/// Returns `None` if cancelled (cancel RPC sent, child process group stopped, error emitted).
pub(in crate::backend) async fn request_ui_response<T>(
    proc: &mut RpcProcess,
    tx: &mpsc::UnboundedSender<BackendEvent>,
    cancel_rx: &mut watch::Receiver<bool>,
    cancel_rpc: Value,
    build_event: impl FnOnce(oneshot::Sender<Option<T>>) -> BackendEvent,
) -> Option<Option<T>> {
    if *cancel_rx.borrow() {
        proc.cancel_and_shutdown(Some(&cancel_rpc)).await;
        let _ = tx.send(BackendEvent::Error(
            "Остановлено пользователем (Esc)".to_string(),
        ));
        return None;
    }

    let (resp_tx, mut resp_rx) = oneshot::channel();
    let _ = tx.send(build_event(resp_tx));

    let mut cancel_open = true;
    loop {
        tokio::select! {
            r = &mut resp_rx => return Some(r.ok().flatten()),
            changed = cancel_rx.changed(), if cancel_open => {
                if changed.is_err() {
                    cancel_open = false;
                    continue;
                }
                if *cancel_rx.borrow() {
                    proc.cancel_and_shutdown(Some(&cancel_rpc)).await;
                    let _ = tx.send(BackendEvent::Error(
                        "Остановлено пользователем (Esc)".to_string(),
                    ));
                    return None;
                }
            }
        }
    }
}

pub(in crate::backend) async fn read_response_for_id(
    server: &str,
    proc: &mut RpcProcess,
    expected_id: i64,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<Value, ReadResponseError> {
    read_response_for_id_with_timeout(server, proc, expected_id, cancel_rx, INIT_STEP_TIMEOUT).await
}

pub(in crate::backend) async fn read_response_for_id_with_timeout(
    server: &str,
    proc: &mut RpcProcess,
    expected_id: i64,
    cancel_rx: &mut watch::Receiver<bool>,
    timeout: Duration,
) -> Result<Value, ReadResponseError> {
    let deadline = tokio::time::Instant::now() + timeout;
    let mut cancel_open = true;
    loop {
        if *cancel_rx.borrow() {
            return Err(ReadResponseError::Cancelled);
        }
        let line = tokio::select! {
            changed = cancel_rx.changed(), if cancel_open => {
                if changed.is_err() {
                    cancel_open = false;
                    continue;
                }
                if *cancel_rx.borrow() {
                    return Err(ReadResponseError::Cancelled);
                }
                continue;
            }
            res = tokio::time::timeout_at(deadline, proc.lines.next_line()) => {
                match res {
                    Ok(Ok(Some(l))) => l,
                    Ok(Ok(None)) => {
                        return Err(ReadResponseError::Err(format!(
                            "{server} неожиданно закрыл поток"
                        )));
                    }
                    Ok(Err(e)) => {
                        return Err(ReadResponseError::Err(format!(
                            "Ошибка чтения {server}: {e}"
                        )));
                    }
                    Err(_) => {
                        return Err(ReadResponseError::Err(format!(
                            "Таймаут ожидания ответа от {server} при инициализации"
                        )));
                    }
                }
            }
        };

        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };

        if v.get("id").and_then(Value::as_i64) == Some(expected_id) && v.get("method").is_none() {
            return Ok(v);
        }

        // Answer unexpected server RPC calls cleanly during setup without risking a stdin deadlock.
        if let (Some(req_id), Some(method)) = (
            v.get("id").cloned(),
            v.get("method").and_then(Value::as_str),
        ) {
            if let Some(ref mut stdin) = proc.stdin {
                write_rpc_best_effort(
                    stdin,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "error": { "code": -32601, "message": format!("Unsupported method during setup: {method}") }
                    }),
                    CANCEL_WRITE_TIMEOUT,
                )
                .await;
            }
        }
    }
}
