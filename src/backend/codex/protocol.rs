use super::SERVER;
use crate::backend::shared::rpc::write_rpc;
use crate::types::{SafetyMode, SteerMessage};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use tokio::io::BufReader;
use tokio::process::ChildStdin;
use tokio::sync::watch;

/// Map `SafetyMode` to `(approvalPolicy, sandbox)` for `codex app-server`.
pub(super) fn codex_safety_params(safety: SafetyMode) -> (&'static str, &'static str) {
    match safety {
        SafetyMode::Plan => ("untrusted", "read-only"),
        SafetyMode::Safe => ("on-request", "workspace-write"),
        SafetyMode::Auto => ("never", "workspace-write"),
    }
}

pub(super) async fn read_response_for_id(
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    stdin: &mut ChildStdin,
    expected_id: i64,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<Value, String> {
    loop {
        if *cancel_rx.borrow() {
            return Err("Остановлено пользователем (Esc)".to_string());
        }
        let line = tokio::select! {
            changed = cancel_rx.changed() => {
                if changed.is_ok() && *cancel_rx.borrow() {
                    return Err("Остановлено пользователем (Esc)".to_string());
                }
                continue;
            }
            res = lines.next_line() => {
                match res {
                    Ok(Some(l)) => l,
                    Ok(None) => return Err("codex app-server неожиданно закрыл поток".to_string()),
                    Err(e) => return Err(format!("Ошибка чтения codex app-server: {e}")),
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

        if let (Some(req_id), Some(method)) = (
            v.get("id").cloned(),
            v.get("method").and_then(Value::as_str),
        ) {
            let _ = write_rpc(
                SERVER,
                stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "error": { "code": -32601, "message": format!("Unsupported setup request: {method}") }
                }),
            )
            .await;
        }
    }
}

pub(super) fn input_items(prompt: &str, images: &[String]) -> Vec<Value> {
    let mut items = vec![json!({ "type": "text", "text": prompt, "text_elements": [] })];
    for path in images
        .iter()
        .map(|img| img.trim())
        .filter(|p| !p.is_empty())
    {
        items.push(json!({ "type": "localImage", "path": path }));
    }
    items
}

pub(super) fn steer_params(thread: &str, turn: &str, steer: &SteerMessage) -> Value {
    json!({
        "threadId": thread,
        "expectedTurnId": turn,
        "input": input_items(&steer.prompt, &steer.images),
    })
}

// App replaces the receiver on the first fallback. Replay all unconfirmed input together.
pub(super) fn fallback_input(
    pending: HashMap<i64, SteerMessage>,
    queued: VecDeque<SteerMessage>,
) -> Option<SteerMessage> {
    let mut requests: Vec<_> = pending.into_iter().collect();
    requests.sort_unstable_by_key(|(id, _)| *id);
    requests
        .into_iter()
        .map(|(_, msg)| msg)
        .chain(queued)
        .reduce(|mut first, next| {
            first.prompt.push_str("\n\n");
            first.prompt.push_str(&next.prompt);
            first.images.extend(next.images);
            first
        })
}
