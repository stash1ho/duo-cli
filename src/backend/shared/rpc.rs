use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStderr, ChildStdin, ChildStdout};
use tokio::sync::watch;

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
