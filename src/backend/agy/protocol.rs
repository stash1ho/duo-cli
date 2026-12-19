use super::SERVER;
use crate::backend::shared::rpc::write_rpc;
use crate::backend::RunOptions;
use crate::types::{BackendEvent, SafetyMode};
use serde_json::{json, Value};
use std::path::Path;
use tokio::io::BufReader;
use tokio::process::ChildStdin;
use tokio::sync::{mpsc, watch};

/// Build CLI args for `agy acp --stdio`.
pub(super) fn build_agy_acp_args(opts: &RunOptions) -> Vec<String> {
    let mut args = vec!["acp".to_string(), "--stdio".to_string()];

    match opts.safety {
        SafetyMode::Plan => {}
        SafetyMode::Safe => args.push("--sandbox".to_string()),
        SafetyMode::Auto => args.push("--dangerously-skip-permissions".to_string()),
    }

    let mut added_dirs: Vec<String> = Vec::new();
    for img in &opts.images {
        let trimmed = img.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(parent) = Path::new(trimmed).parent() {
            let p_str = parent.to_string_lossy().to_string();
            if !p_str.is_empty() && !added_dirs.contains(&p_str) {
                added_dirs.push(p_str.clone());
                args.push("--add-dir".to_string());
                args.push(p_str);
            }
        }
    }

    args
}

/// Pure-Rust base64 encoder for image attachments over ACP `session/prompt`.
pub(super) fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = *chunk.get(1).unwrap_or(&0) as usize;
        let b2 = *chunk.get(2).unwrap_or(&0) as usize;
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[(triple >> 18) & 0x3F] as char);
        out.push(TABLE[(triple >> 12) & 0x3F] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(triple >> 6) & 0x3F] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[triple & 0x3F] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn image_mime_type(path: &str) -> &'static str {
    match Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        _ => "image/png",
    }
}

pub(super) async fn read_response_for_id(
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    stdin: &mut ChildStdin,
    expected_id: i64,
    tx: &mpsc::UnboundedSender<BackendEvent>,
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
                    Ok(None) => return Err("agy acp неожиданно закрыл поток".to_string()),
                    Err(e) => return Err(format!("Ошибка чтения agy acp: {e}")),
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
                SERVER,
                stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "error": { "code": -32601, "message": format!("Unsupported method during setup: {method}") }
                }),
            )
            .await;
            continue;
        }

        if let Some(m) = v.get("method").and_then(Value::as_str) {
            if m == "session/update" {
                let _ = tx; // Ignore pre-prompt replay/status noise during session/load.
            }
        }
    }
}

pub(super) async fn build_agy_prompt_blocks(prompt: &str, images: &[String]) -> Vec<Value> {
    let mut prompt_blocks: Vec<Value> = Vec::new();
    let mut fallback_notes: Vec<String> = Vec::new();
    for img in images {
        let trimmed = img.trim();
        if trimmed.is_empty() {
            continue;
        }
        let img_owned = trimmed.to_string();
        let read_res = tokio::task::spawn_blocking(move || std::fs::read(&img_owned)).await;
        match read_res {
            Ok(Ok(bytes)) if !bytes.is_empty() => {
                prompt_blocks.push(json!({
                    "type": "image",
                    "data": base64_encode(&bytes),
                    "mimeType": image_mime_type(trimmed),
                }));
            }
            _ => fallback_notes.push(trimmed.to_string()),
        }
    }
    let prompt_text = if fallback_notes.is_empty() {
        prompt.to_string()
    } else {
        format!(
            "[Приложенные изображения (изучи через read_file): {}]\n\n{}",
            fallback_notes.join(", "),
            prompt
        )
    };
    prompt_blocks.push(json!({ "type": "text", "text": prompt_text }));
    prompt_blocks
}
