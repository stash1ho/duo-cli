use super::SERVER;
use crate::backend::codex::protocol::{codex_safety_params, input_items};
use crate::backend::shared::process::RpcProcess;
use crate::backend::shared::rpc::{
    read_response_for_id, write_rpc, write_rpc_best_effort, ReadResponseError, RpcWriteResult,
    RPC_WRITE_TIMEOUT,
};
use crate::backend::RunOptions;
use crate::types::{AgentKind, BackendEvent};
use serde_json::{json, Value};
use tokio::sync::{mpsc, watch};

pub(super) enum SetupError {
    Cancelled,
    Failed(String),
}

async fn send_step(
    proc: &mut RpcProcess,
    payload: &Value,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<(), SetupError> {
    match write_rpc(SERVER, proc, payload, cancel_rx).await {
        RpcWriteResult::Written => Ok(()),
        RpcWriteResult::Cancelled => Err(SetupError::Cancelled),
        RpcWriteResult::Err(e) => Err(SetupError::Failed(e)),
    }
}

async fn read_step(
    proc: &mut RpcProcess,
    req_id: i64,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<Value, SetupError> {
    read_response_for_id(SERVER, proc, req_id, cancel_rx)
        .await
        .map_err(|e| match e {
            ReadResponseError::Cancelled => SetupError::Cancelled,
            ReadResponseError::Err(msg) => SetupError::Failed(msg),
        })
}

pub(super) async fn start_prompt(
    opts: &RunOptions,
    proc: &mut RpcProcess,
    tx: &mpsc::UnboundedSender<BackendEvent>,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<(String, i64, i64), SetupError> {
    // 1. initialize + initialized notification
    send_step(
        proc,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "clientInfo": { "name": "duo", "version": env!("CARGO_PKG_VERSION") },
                "capabilities": { "experimentalApi": true }
            }
        }),
        cancel_rx,
    )
    .await?;
    let init_resp = read_step(proc, 1, cancel_rx).await?;
    if init_resp.get("error").is_some() {
        let msg = init_resp
            .pointer("/error/message")
            .and_then(Value::as_str)
            .unwrap_or("Ошибка initialize codex app-server");
        return Err(SetupError::Failed(msg.to_string()));
    }
    if let Some(ref mut stdin) = proc.stdin {
        write_rpc_best_effort(
            stdin,
            &json!({ "jsonrpc": "2.0", "method": "initialized" }),
            RPC_WRITE_TIMEOUT,
        )
        .await;
    }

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
            send_step(
                proc,
                &json!({ "jsonrpc": "2.0", "id": req_id, "method": "thread/resume", "params": params }),
                cancel_rx,
            )
            .await?;
            let resp = read_step(proc, req_id, cancel_rx).await?;
            if resp.get("error").is_none() {
                thread_id = resp
                    .pointer("/result/thread/id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or_else(|| Some(trimmed_sid.to_string()));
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
        send_step(
            proc,
            &json!({ "jsonrpc": "2.0", "id": req_id, "method": "thread/start", "params": params }),
            cancel_rx,
        )
        .await?;
        let resp = read_step(proc, req_id, cancel_rx).await?;
        if resp.get("error").is_some() {
            let msg = resp
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("Ошибка запуска thread/start");
            return Err(SetupError::Failed(msg.to_string()));
        }
        thread_id = resp
            .pointer("/result/thread/id")
            .and_then(Value::as_str)
            .map(str::to_string);
    }

    let Some(tid) = thread_id else {
        return Err(SetupError::Failed(
            "codex app-server не вернул threadId".into(),
        ));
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

    send_step(
        proc,
        &json!({ "jsonrpc": "2.0", "id": turn_req_id, "method": "turn/start", "params": turn_params }),
        cancel_rx,
    )
    .await?;
    let _ = tx.send(BackendEvent::PromptSent);
    Ok((tid, turn_req_id, next_id))
}
