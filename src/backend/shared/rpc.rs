use crate::types::BackendEvent;
use serde_json::{json, Value};
use std::ffi::OsStr;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::sync::{mpsc, oneshot, watch};

pub(in crate::backend) struct RpcProcess {
    pub(in crate::backend) child: Child,
    pub(in crate::backend) stdin: ChildStdin,
    pub(in crate::backend) lines: tokio::io::Lines<BufReader<ChildStdout>>,
    pub(in crate::backend) stderr_task: tokio::task::JoinHandle<String>,
}

pub(in crate::backend) fn spawn_rpc_process<I, S>(
    server: &str,
    bin_path: &str,
    workspace: &str,
    args: I,
) -> Result<RpcProcess, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut cmd = Command::new(bin_path);
    cmd.current_dir(workspace)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Не удалось запустить {bin_path}: {e}"))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| format!("Не удалось открыть stdin {server}"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| format!("Не удалось открыть stdout {server}"))?;
    let stderr_task = collect_stderr(child.stderr.take());
    let lines = BufReader::new(stdout).lines();

    Ok(RpcProcess {
        child,
        stdin,
        lines,
        stderr_task,
    })
}

pub(in crate::backend) struct RpcUiCtx<'a> {
    pub(in crate::backend) server: &'static str,
    pub(in crate::backend) tx: &'a mpsc::UnboundedSender<BackendEvent>,
    pub(in crate::backend) cancel_rx: &'a mut watch::Receiver<bool>,
    pub(in crate::backend) stdin: &'a mut ChildStdin,
    pub(in crate::backend) child: &'a mut Child,
}

async fn cancel_ui_wait(ctx: &mut RpcUiCtx<'_>, cancel_rpc: &Value) {
    let _ = write_rpc(ctx.server, ctx.stdin, cancel_rpc).await;
    if tokio::time::timeout(std::time::Duration::from_millis(100), ctx.child.wait())
        .await
        .is_err()
    {
        let _ = ctx.child.kill().await;
    }
    let _ = ctx.tx.send(BackendEvent::Error(
        "Остановлено пользователем (Esc)".to_string(),
    ));
}

/// Wait for a UI response on `oneshot` while honoring cancellation cleanly.
/// Returns `None` if cancelled (cancel RPC sent, child stopped, error emitted).
pub(in crate::backend) async fn request_ui_response<T>(
    mut ctx: RpcUiCtx<'_>,
    cancel_rpc: Value,
    build_event: impl FnOnce(oneshot::Sender<Option<T>>) -> BackendEvent,
) -> Option<Option<T>> {
    if *ctx.cancel_rx.borrow() {
        cancel_ui_wait(&mut ctx, &cancel_rpc).await;
        return None;
    }

    let (resp_tx, mut resp_rx) = oneshot::channel();
    let _ = ctx.tx.send(build_event(resp_tx));

    let mut cancel_open = true;
    loop {
        tokio::select! {
            r = &mut resp_rx => return Some(r.ok().flatten()),
            changed = ctx.cancel_rx.changed(), if cancel_open => {
                if changed.is_err() {
                    cancel_open = false;
                    continue;
                }
                if *ctx.cancel_rx.borrow() {
                    cancel_ui_wait(&mut ctx, &cancel_rpc).await;
                    return None;
                }
            }
        }
    }
}

pub(in crate::backend) async fn write_rpc(
    server: &str,
    stdin: &mut ChildStdin,
    payload: &Value,
) -> Result<(), String> {
    let mut line = serde_json::to_string(payload).map_err(|e| e.to_string())?;
    line.push('\n');
    stdin
        .write_all(line.as_bytes())
        .await
        .map_err(|e| format!("Ошибка записи в {server}: {e}"))?;
    stdin
        .flush()
        .await
        .map_err(|e| format!("Ошибка flush в {server}: {e}"))
}

pub(in crate::backend) async fn read_response_for_id(
    server: &str,
    lines: &mut tokio::io::Lines<BufReader<ChildStdout>>,
    stdin: &mut ChildStdin,
    expected_id: i64,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<Value, String> {
    let mut cancel_open = true;
    loop {
        if *cancel_rx.borrow() {
            return Err("Остановлено пользователем (Esc)".to_string());
        }
        let line = tokio::select! {
            changed = cancel_rx.changed(), if cancel_open => {
                if changed.is_err() {
                    cancel_open = false;
                    continue;
                }
                if *cancel_rx.borrow() {
                    return Err("Остановлено пользователем (Esc)".to_string());
                }
                continue;
            }
            res = lines.next_line() => {
                match res {
                    Ok(Some(l)) => l,
                    Ok(None) => return Err(format!("{server} неожиданно закрыл поток")),
                    Err(e) => return Err(format!("Ошибка чтения {server}: {e}")),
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

        // Answer unexpected server RPC calls cleanly during setup.
        if let (Some(req_id), Some(method)) = (
            v.get("id").cloned(),
            v.get("method").and_then(Value::as_str),
        ) {
            let _ = write_rpc(
                server,
                stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "error": { "code": -32601, "message": format!("Unsupported method during setup: {method}") }
                }),
            )
            .await;
        }
    }
}

pub(in crate::backend) fn collect_stderr(
    stderr: Option<ChildStderr>,
) -> tokio::task::JoinHandle<String> {
    tokio::spawn(async move {
        let mut buf = String::new();
        if let Some(err) = stderr {
            let mut reader = BufReader::new(err).lines();
            while let Ok(Some(l)) = reader.next_line().await {
                if !buf.is_empty() {
                    buf.push('\n');
                }
                buf.push_str(&l);
            }
        }
        buf
    })
}
