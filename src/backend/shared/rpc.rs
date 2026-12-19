use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStderr, ChildStdin};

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
