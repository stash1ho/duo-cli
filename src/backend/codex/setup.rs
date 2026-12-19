use super::SERVER;
use crate::backend::codex::protocol::{codex_safety_params, input_items};
use crate::backend::shared::rpc::{read_response_for_id, write_rpc};
use crate::backend::RunOptions;
use crate::types::{AgentKind, BackendEvent};
use serde_json::{json, Value};
use tokio::io::BufReader;
use tokio::process::ChildStdin;
use tokio::sync::{mpsc, watch};

pub(super) async fn start_prompt(
    opts: &RunOptions,
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    tx: &mpsc::UnboundedSender<BackendEvent>,
    cancel_rx: &mut watch::Receiver<bool>,
    stdin: &mut ChildStdin,
    child: &mut tokio::process::Child,
) -> Option<(String, i64, i64)> {
    // 1. initialize + initialized notification
    if let Err(e) = write_rpc(
        SERVER,
        stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "clientInfo": { "name": "duo", "version": env!("CARGO_PKG_VERSION") },
                "capabilities": { "experimentalApi": true }
            }
        }),
    )
    .await
    {
        let _ = tx.send(BackendEvent::Error(e));
        return None;
    }
    match read_response_for_id(SERVER, lines, stdin, 1, cancel_rx).await {
        Ok(resp) if resp.get("error").is_some() => {
            let msg = resp
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("Ошибка initialize codex app-server");
            let _ = child.kill().await;
            let _ = tx.send(BackendEvent::Error(msg.to_string()));
            return None;
        }
        Err(e) => {
            let _ = child.kill().await;
            let _ = tx.send(BackendEvent::Error(e));
            return None;
        }
        Ok(_) => {}
    }
    let _ = write_rpc(
        SERVER,
        stdin,
        &json!({ "jsonrpc": "2.0", "method": "initialized" }),
    )
    .await;

    // 2. thread/resume -> fallback thread/start
    let (approval_policy, sandbox) = codex_safety_params(opts.safety);
    let model_opt = (!opts.model.trim().is_empty()).then(|| opts.model.clone());
    let mut next_id: i64 = 2;
    let mut thread_id: Option<String> = None;

    if let Some(ref existing_sid) = opts.session_id {
        let trimmed_sid = existing_sid.trim();
        if !trimmed_sid.is_empty() {
            let req_id = next_id;
            next_id += 1;
            let mut params = json!({
                "threadId": trimmed_sid,
                "cwd": opts.workspace,
                "approvalPolicy": approval_policy,
                "sandbox": sandbox,
            });
            if let Some(ref m) = model_opt {
                params["model"] = json!(m);
            }
            if let Err(e) = write_rpc(
                SERVER,
                stdin,
                &json!({ "jsonrpc": "2.0", "id": req_id, "method": "thread/resume", "params": params }),
            )
            .await
            {
                let _ = child.kill().await;
                let _ = tx.send(BackendEvent::Error(e));
                return None;
            }
            match read_response_for_id(SERVER, lines, stdin, req_id, cancel_rx).await {
                Ok(resp) if resp.get("error").is_none() => {
                    thread_id = resp
                        .pointer("/result/thread/id")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .or_else(|| Some(trimmed_sid.to_string()));
                }
                Ok(_) => {}
                Err(e) => {
                    let _ = child.kill().await;
                    let _ = tx.send(BackendEvent::Error(e));
                    return None;
                }
            }
        }
    }

    if thread_id.is_none() {
        let req_id = next_id;
        next_id += 1;
        let mut params = json!({
            "cwd": opts.workspace,
            "approvalPolicy": approval_policy,
            "sandbox": sandbox,
        });
        if let Some(ref m) = model_opt {
            params["model"] = json!(m);
        }
        if let Err(e) = write_rpc(
            SERVER,
            stdin,
            &json!({ "jsonrpc": "2.0", "id": req_id, "method": "thread/start", "params": params }),
        )
        .await
        {
            let _ = tx.send(BackendEvent::Error(e));
            return None;
        }
        match read_response_for_id(SERVER, lines, stdin, req_id, cancel_rx).await {
            Ok(resp) if resp.get("error").is_some() => {
                let msg = resp
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("Ошибка запуска thread/start");
                let _ = child.kill().await;
                let _ = tx.send(BackendEvent::Error(msg.to_string()));
                return None;
            }
            Ok(resp) => {
                thread_id = resp
                    .pointer("/result/thread/id")
                    .and_then(Value::as_str)
                    .map(str::to_string);
            }
            Err(e) => {
                let _ = child.kill().await;
                let _ = tx.send(BackendEvent::Error(e));
                return None;
            }
        }
    }

    let Some(tid) = thread_id else {
        let _ = tx.send(BackendEvent::Error(
            "codex app-server не вернул threadId".into(),
        ));
        return None;
    };
    let _ = tx.send(BackendEvent::SessionId(AgentKind::Gpt, tid.clone()));

    // 3. turn/start (with text + localImage inputs)
    let turn_req_id = next_id;
    next_id += 1;
    let mut turn_params = json!({
        "threadId": tid,
        "cwd": opts.workspace,
        "approvalPolicy": approval_policy,
        "input": input_items(&opts.prompt, &opts.images),
    });
    if let Some(ref m) = model_opt {
        turn_params["model"] = json!(m);
    }
    if !opts.effort.trim().is_empty() {
        turn_params["effort"] = json!(opts.effort);
    }

    if let Err(e) = write_rpc(
        SERVER,
        stdin,
        &json!({ "jsonrpc": "2.0", "id": turn_req_id, "method": "turn/start", "params": turn_params }),
    )
    .await
    {
        let _ = tx.send(BackendEvent::Error(e));
        return None;
    }
    let _ = tx.send(BackendEvent::PromptSent);
    Some((tid, turn_req_id, next_id))
}
