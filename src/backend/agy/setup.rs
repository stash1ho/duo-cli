use super::SERVER;
use crate::backend::agy::protocol::build_agy_prompt_blocks;
use crate::backend::shared::process::RpcProcess;
use crate::backend::shared::rpc::{
    read_response_for_id, write_rpc, ReadResponseError, RpcWriteResult,
};
use crate::backend::RunOptions;
use crate::store::{
    is_agy_orchestrator_model, resolve_agy_orchestrator_acp_id, split_agy_model_effort,
    AGY_ORCHESTRATOR_MODEL_ID,
};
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
    // 1. initialize
    send_step(
        proc,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": 1, "clientCapabilities": {} }
        }),
        cancel_rx,
    )
    .await?;
    let init_resp = read_step(proc, 1, cancel_rx).await?;
    if init_resp.get("error").is_some() {
        let msg = init_resp
            .pointer("/error/message")
            .and_then(Value::as_str)
            .unwrap_or("Ошибка initialize agy acp");
        return Err(SetupError::Failed(msg.to_string()));
    }

    // 2. session/resume -> session/load -> session/new
    let mut next_id: i64 = 2;
    let mut active_sid: Option<String> = None;

    if let Some(ref existing_sid) = opts.session_id {
        let trimmed_sid = existing_sid.trim();
        if !trimmed_sid.is_empty() {
            for method in ["session/resume", "session/load"] {
                let req_id = next_id;
                next_id += 1;
                send_step(
                    proc,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "method": method,
                        "params": { "sessionId": trimmed_sid, "cwd": opts.workspace, "mcpServers": [] }
                    }),
                    cancel_rx,
                )
                .await?;
                let resp = read_step(proc, req_id, cancel_rx).await?;
                if resp.get("error").is_none() {
                    let resolved = resp
                        .pointer("/result/sessionId")
                        .and_then(Value::as_str)
                        .unwrap_or(trimmed_sid)
                        .to_string();
                    active_sid = Some(resolved);
                    break;
                }
            }
        }
    }

    if active_sid.is_none() {
        let req_id = next_id;
        next_id += 1;
        send_step(
            proc,
            &json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "session/new",
                "params": { "cwd": opts.workspace, "mcpServers": [] }
            }),
            cancel_rx,
        )
        .await?;
        let resp = read_step(proc, req_id, cancel_rx).await?;
        if resp.get("error").is_some() {
            let msg = resp
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("Ошибка создания сессии agy acp");
            return Err(SetupError::Failed(msg.to_string()));
        }
        active_sid = resp
            .pointer("/result/sessionId")
            .and_then(Value::as_str)
            .map(str::to_string);
    }

    let Some(sid) = active_sid else {
        return Err(SetupError::Failed("agy acp не вернул sessionId".into()));
    };
    let _ = tx.send(BackendEvent::SessionId(AgentKind::Gemini, sid.clone()));

    // 3. session/set_mode
    let mode_id = next_id;
    next_id += 1;
    send_step(
        proc,
        &json!({
            "jsonrpc": "2.0",
            "id": mode_id,
            "method": "session/set_mode",
            "params": { "sessionId": sid, "modeId": opts.safety.agy_mode_flag() }
        }),
        cancel_rx,
    )
    .await?;
    read_step(proc, mode_id, cancel_rx).await?;

    // 4. session/set_config_option for model & thought_level
    if is_agy_orchestrator_model(&opts.model) {
        let acp_model = if opts
            .model
            .trim()
            .eq_ignore_ascii_case(AGY_ORCHESTRATOR_MODEL_ID)
        {
            let planner_base = opts
                .agy_orch_planner
                .as_deref()
                .map(|p| split_agy_model_effort(p).0)
                .unwrap_or_else(|| "gemini-4-neon".to_string());
            resolve_agy_orchestrator_acp_id(&planner_base).to_string()
        } else {
            opts.model.clone()
        };
        let m_id = next_id;
        next_id += 1;
        send_step(
            proc,
            &json!({
                "jsonrpc": "2.0",
                "id": m_id,
                "method": "session/set_config_option",
                "params": { "sessionId": sid, "configId": "model", "value": acp_model }
            }),
            cancel_rx,
        )
        .await?;
        read_step(proc, m_id, cancel_rx).await?;
    } else {
        let (base_model, suffix_eff) = split_agy_model_effort(&opts.model);
        if !base_model.trim().is_empty() {
            let m_id = next_id;
            next_id += 1;
            send_step(
                proc,
                &json!({
                    "jsonrpc": "2.0",
                    "id": m_id,
                    "method": "session/set_config_option",
                    "params": { "sessionId": sid, "configId": "model", "value": base_model }
                }),
                cancel_rx,
            )
            .await?;
            read_step(proc, m_id, cancel_rx).await?;
        }
        let effective_effort = suffix_eff
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| opts.effort.clone());
        if !effective_effort.trim().is_empty() {
            let e_id = next_id;
            next_id += 1;
            send_step(
                proc,
                &json!({
                    "jsonrpc": "2.0",
                    "id": e_id,
                    "method": "session/set_config_option",
                    "params": { "sessionId": sid, "configId": "thought_level", "value": effective_effort }
                }),
                cancel_rx,
            )
            .await?;
            read_step(proc, e_id, cancel_rx).await?;
        }
    }

    // 5. Build prompt blocks (images + text) and send session/prompt
    let prompt_blocks = build_agy_prompt_blocks(&opts.prompt, &opts.images).await;

    let prompt_id = next_id;
    next_id += 1;
    send_step(
        proc,
        &json!({
            "jsonrpc": "2.0",
            "id": prompt_id,
            "method": "session/prompt",
            "params": { "sessionId": sid, "prompt": prompt_blocks }
        }),
        cancel_rx,
    )
    .await?;
    let _ = tx.send(BackendEvent::PromptSent);
    Ok((sid, prompt_id, next_id))
}
