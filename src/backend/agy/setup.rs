use super::SERVER;
use crate::backend::agy::protocol::build_agy_prompt_blocks;
use crate::backend::shared::rpc::{read_response_for_id, write_rpc};
use crate::backend::RunOptions;
use crate::store::{
    is_agy_orchestrator_model, resolve_agy_orchestrator_acp_id, split_agy_model_effort,
    AGY_ORCHESTRATOR_MODEL_ID,
};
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
    // 1. initialize
    if let Err(e) = write_rpc(
        SERVER,
        stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": 1, "clientCapabilities": {} }
        }),
    )
    .await
    {
        let _ = child.kill().await;
        let _ = tx.send(BackendEvent::Error(e));
        return None;
    }
    match read_response_for_id(SERVER, lines, stdin, 1, cancel_rx).await {
        Ok(resp) if resp.get("error").is_some() => {
            let msg = resp
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("Ошибка initialize agy acp");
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

    // 2. session/resume -> session/load -> session/new
    let mut next_id: i64 = 2;
    let mut active_sid: Option<String> = None;

    if let Some(ref existing_sid) = opts.session_id {
        let trimmed_sid = existing_sid.trim();
        if !trimmed_sid.is_empty() {
            for method in ["session/resume", "session/load"] {
                let req_id = next_id;
                next_id += 1;
                if let Err(e) = write_rpc(
                    SERVER,
                    stdin,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "method": method,
                        "params": { "sessionId": trimmed_sid, "cwd": opts.workspace, "mcpServers": [] }
                    }),
                )
                .await
                {
                    let _ = child.kill().await;
                    let _ = tx.send(BackendEvent::Error(e));
                    return None;
                }
                match read_response_for_id(SERVER, lines, stdin, req_id, cancel_rx).await {
                    Ok(resp) if resp.get("error").is_none() => {
                        let resolved = resp
                            .pointer("/result/sessionId")
                            .and_then(Value::as_str)
                            .unwrap_or(trimmed_sid)
                            .to_string();
                        active_sid = Some(resolved);
                        break;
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
    }

    if active_sid.is_none() {
        let req_id = next_id;
        next_id += 1;
        if let Err(e) = write_rpc(
            SERVER,
            stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "session/new",
                "params": { "cwd": opts.workspace, "mcpServers": [] }
            }),
        )
        .await
        {
            let _ = child.kill().await;
            let _ = tx.send(BackendEvent::Error(e));
            return None;
        }
        match read_response_for_id(SERVER, lines, stdin, req_id, cancel_rx).await {
            Ok(resp) if resp.get("error").is_some() => {
                let msg = resp
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("Ошибка создания сессии agy acp");
                let _ = child.kill().await;
                let _ = tx.send(BackendEvent::Error(msg.to_string()));
                return None;
            }
            Ok(resp) => {
                active_sid = resp
                    .pointer("/result/sessionId")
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

    let Some(sid) = active_sid else {
        let _ = child.kill().await;
        let _ = tx.send(BackendEvent::Error("agy acp не вернул sessionId".into()));
        return None;
    };
    let _ = tx.send(BackendEvent::SessionId(AgentKind::Gemini, sid.clone()));

    // 3. session/set_mode
    let mode_id = next_id;
    next_id += 1;
    if let Err(e) = write_rpc(
        SERVER,
        stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": mode_id,
            "method": "session/set_mode",
            "params": { "sessionId": sid, "modeId": opts.safety.agy_mode_flag() }
        }),
    )
    .await
    {
        let _ = child.kill().await;
        let _ = tx.send(BackendEvent::Error(e));
        return None;
    }
    if let Err(e) = read_response_for_id(SERVER, lines, stdin, mode_id, cancel_rx).await {
        let _ = child.kill().await;
        let _ = tx.send(BackendEvent::Error(e));
        return None;
    }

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
        if let Err(e) = write_rpc(
            SERVER,
            stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": m_id,
                "method": "session/set_config_option",
                "params": { "sessionId": sid, "configId": "model", "value": acp_model }
            }),
        )
        .await
        {
            let _ = child.kill().await;
            let _ = tx.send(BackendEvent::Error(e));
            return None;
        }
        if let Err(e) = read_response_for_id(SERVER, lines, stdin, m_id, cancel_rx).await {
            let _ = child.kill().await;
            let _ = tx.send(BackendEvent::Error(e));
            return None;
        }
    } else {
        let (base_model, suffix_eff) = split_agy_model_effort(&opts.model);
        if !base_model.trim().is_empty() {
            let m_id = next_id;
            next_id += 1;
            if let Err(e) = write_rpc(
                SERVER,
                stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "id": m_id,
                    "method": "session/set_config_option",
                    "params": { "sessionId": sid, "configId": "model", "value": base_model }
                }),
            )
            .await
            {
                let _ = child.kill().await;
                let _ = tx.send(BackendEvent::Error(e));
                return None;
            }
            if let Err(e) = read_response_for_id(SERVER, lines, stdin, m_id, cancel_rx).await {
                let _ = child.kill().await;
                let _ = tx.send(BackendEvent::Error(e));
                return None;
            }
        }
        let effective_effort = suffix_eff
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| opts.effort.clone());
        if !effective_effort.trim().is_empty() {
            let e_id = next_id;
            next_id += 1;
            if let Err(e) = write_rpc(
                SERVER,
                stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "id": e_id,
                    "method": "session/set_config_option",
                    "params": { "sessionId": sid, "configId": "thought_level", "value": effective_effort }
                }),
            )
            .await
            {
                let _ = child.kill().await;
                let _ = tx.send(BackendEvent::Error(e));
                return None;
            }
            if let Err(e) = read_response_for_id(SERVER, lines, stdin, e_id, cancel_rx).await {
                let _ = child.kill().await;
                let _ = tx.send(BackendEvent::Error(e));
                return None;
            }
        }
    }

    // 5. Build prompt blocks (images + text) and send session/prompt
    let prompt_blocks = build_agy_prompt_blocks(&opts.prompt, &opts.images).await;

    let prompt_id = next_id;
    next_id += 1;
    if let Err(e) = write_rpc(
        SERVER,
        stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": prompt_id,
            "method": "session/prompt",
            "params": { "sessionId": sid, "prompt": prompt_blocks }
        }),
    )
    .await
    {
        let _ = child.kill().await;
        let _ = tx.send(BackendEvent::Error(e));
        return None;
    }
    let _ = tx.send(BackendEvent::PromptSent);
    Some((sid, prompt_id, next_id))
}
