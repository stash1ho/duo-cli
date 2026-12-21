use super::SERVER;
use crate::backend::agy::permissions::permission_response;
use crate::backend::agy::protocol::{build_agy_acp_args, build_agy_prompt_blocks};
use crate::backend::agy::setup::{start_prompt, SetupError};
use crate::backend::agy::state::AgyAcpState;
use crate::backend::shared::process::{RpcProcess, EOF_WAIT_TIMEOUT, GRACEFUL_EXIT_TIMEOUT};
use crate::backend::shared::rpc::{
    write_rpc, write_rpc_best_effort, RpcWriteResult, CANCEL_WRITE_TIMEOUT,
};
use crate::backend::RunOptions;
use crate::sanitize::redact_diagnostic;
use crate::types::{truncate_chars, AgentKind, BackendEvent, QuestionRequest, SteerMessage};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::{mpsc, watch};

pub(in crate::backend) async fn run_agy_turn(
    opts: RunOptions,
    tx: mpsc::UnboundedSender<BackendEvent>,
    mut cancel_rx: watch::Receiver<bool>,
    mut steer_rx: mpsc::UnboundedReceiver<SteerMessage>,
) {
    if *cancel_rx.borrow() {
        let _ = tx.send(BackendEvent::Error(
            "Остановлено пользователем (Esc)".to_string(),
        ));
        return;
    }

    let mut proc = match RpcProcess::spawn(
        SERVER,
        &opts.bin_path,
        &opts.workspace,
        build_agy_acp_args(&opts),
    ) {
        Ok(p) => p,
        Err(e) => {
            let _ = tx.send(BackendEvent::Error(redact_diagnostic(&e)));
            return;
        }
    };
    let (sid, mut prompt_id, mut next_id) =
        match start_prompt(&opts, &mut proc, &tx, &mut cancel_rx).await {
            Ok(ids) => ids,
            Err(SetupError::Cancelled) => {
                proc.cancel_and_shutdown(None).await;
                let _ = tx.send(BackendEvent::Error(
                    "Остановлено пользователем (Esc)".to_string(),
                ));
                return;
            }
            Err(SetupError::Failed(msg)) => {
                let exit = proc.shutdown_on_error(true).await;
                let err_msg = if msg.contains("закрыл поток") && !exit.stderr.trim().is_empty()
                {
                    truncate_chars(&redact_diagnostic(exit.stderr.trim()), 400)
                } else {
                    redact_diagnostic(&msg)
                };
                let _ = tx.send(BackendEvent::Error(err_msg));
                return;
            }
        };

    // 6. Stream session updates + interactive permission RPCs + Send Immediately steering
    let mut state = AgyAcpState::default();
    let mut prompt_finished = false;
    let mut read_err: Option<String> = None;
    let mut steer_open = true;
    let mut cancel_open = true;
    let cancel_payload = json!({
        "jsonrpc": "2.0",
        "method": "session/cancel",
        "params": { "sessionId": sid }
    });

    loop {
        if *cancel_rx.borrow() {
            proc.cancel_and_shutdown(Some(&cancel_payload)).await;
            let _ = tx.send(BackendEvent::Error(
                "Остановлено пользователем (Esc)".to_string(),
            ));
            return;
        }

        let line = tokio::select! {
            changed = cancel_rx.changed(), if cancel_open => {
                if changed.is_err() {
                    cancel_open = false;
                    continue;
                }
                if *cancel_rx.borrow() {
                    proc.cancel_and_shutdown(Some(&cancel_payload)).await;
                    let _ = tx.send(BackendEvent::Error("Остановлено пользователем (Esc)".to_string()));
                    return;
                }
                continue;
            }
            maybe_steer = steer_rx.recv(), if steer_open => {
                match maybe_steer {
                    Some(steer) => {
                        // Gracefully cancel current prompt and immediately start the new prompt
                        // on the same warm `agy acp` session.
                        match write_rpc(SERVER, &mut proc, &cancel_payload, &mut cancel_rx).await {
                            RpcWriteResult::Written => {}
                            RpcWriteResult::Cancelled => {
                                proc.cancel_and_shutdown(None).await;
                                let _ = tx.send(BackendEvent::Error(
                                    "Остановлено пользователем (Esc)".to_string(),
                                ));
                                return;
                            }
                            RpcWriteResult::Err(_) => {
                                proc.cancel_and_shutdown(None).await;
                                let _ = tx.send(BackendEvent::SteerFallback(steer));
                                return;
                            }
                        }

                        // Drain briefly until the cancelled session/prompt settles.
                        let deadline = tokio::time::Instant::now() + Duration::from_millis(2000);
                        let mut settled = false;
                        while tokio::time::Instant::now() < deadline {
                            let next_res = tokio::select! {
                                changed = cancel_rx.changed(), if cancel_open => {
                                    if changed.is_err() {
                                        cancel_open = false;
                                        continue;
                                    }
                                    if *cancel_rx.borrow() {
                                        proc.cancel_and_shutdown(None).await;
                                        let _ = tx.send(BackendEvent::Error(
                                            "Остановлено пользователем (Esc)".to_string(),
                                        ));
                                        return;
                                    }
                                    continue;
                                }
                                r = tokio::time::timeout_at(deadline, proc.lines.next_line()) => r,
                            };
                            match next_res {
                                Ok(Ok(Some(l))) => {
                                    if let Ok(v) = serde_json::from_str::<Value>(l.trim()) {
                                        if v.get("id").and_then(Value::as_i64) == Some(prompt_id)
                                            && v.get("method").is_none()
                                        {
                                            settled = true;
                                            break;
                                        }
                                        // Decline any pending permission RPC so the cancelled turn can finish.
                                        if let (Some(req_id), Some(method)) = (
                                            v.get("id").cloned(),
                                            v.get("method").and_then(Value::as_str),
                                        ) {
                                            if method == "session/request_permission" {
                                                if let Some(ref mut stdin) = proc.stdin {
                                                    write_rpc_best_effort(
                                                        stdin,
                                                        &json!({
                                                            "jsonrpc": "2.0",
                                                            "id": req_id,
                                                            "result": { "outcome": { "outcome": "cancelled" } }
                                                        }),
                                                        CANCEL_WRITE_TIMEOUT,
                                                    )
                                                    .await;
                                                }
                                            }
                                        }
                                    }
                                }
                                _ => break,
                            }
                        }

                        if !settled {
                            proc.cancel_and_shutdown(None).await;
                            let _ = tx.send(BackendEvent::SteerFallback(steer));
                            return;
                        }

                        let new_blocks = build_agy_prompt_blocks(&steer.prompt, &steer.images).await;
                        prompt_id = next_id;
                        next_id += 1;
                        match write_rpc(
                            SERVER,
                            &mut proc,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": prompt_id,
                                "method": "session/prompt",
                                "params": { "sessionId": sid, "prompt": new_blocks }
                            }),
                            &mut cancel_rx,
                        )
                        .await
                        {
                            RpcWriteResult::Written => {}
                            RpcWriteResult::Cancelled => {
                                proc.cancel_and_shutdown(None).await;
                                let _ = tx.send(BackendEvent::Error(
                                    "Остановлено пользователем (Esc)".to_string(),
                                ));
                                return;
                            }
                            RpcWriteResult::Err(_) => {
                                proc.cancel_and_shutdown(None).await;
                                let _ = tx.send(BackendEvent::SteerFallback(steer));
                                return;
                            }
                        }

                        state = AgyAcpState::default();
                        let _ = tx.send(BackendEvent::SteerApplied(
                            "Gemini: прервано, запрос отправлен сразу".to_string(),
                        ));
                        let _ = tx.send(BackendEvent::PromptSent);
                        continue;
                    }
                    None => {
                        steer_open = false;
                        continue;
                    }
                }
            }
            res = proc.lines.next_line() => {
                match res {
                    Ok(Some(l)) => l,
                    Ok(None) => break,
                    Err(e) => {
                        read_err = Some(format!("Ошибка чтения agy acp: {e}"));
                        break;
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

        // Completion response for session/prompt
        if v.get("id").and_then(Value::as_i64) == Some(prompt_id) && v.get("method").is_none() {
            prompt_finished = true;
            if let Some(err) = v.get("error") {
                let msg = err
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Ошибка выполнения agy acp");
                proc.shutdown_on_error(false).await;
                let _ = tx.send(BackendEvent::Error(redact_diagnostic(msg)));
                return;
            }

            if let Some(u) = v.pointer("/result/usage") {
                let inp = u.get("inputTokens").and_then(Value::as_u64).unwrap_or(0);
                let out = u.get("outputTokens").and_then(Value::as_u64).unwrap_or(0);
                let thought = u
                    .get("thoughtTokens")
                    .or_else(|| u.get("reasoningTokens"))
                    .or_else(|| u.get("thoughtsTokenCount"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let visible = out.saturating_sub(thought);
                if inp > 0 || out > 0 {
                    let _ = tx.send(BackendEvent::Usage {
                        agent: AgentKind::Gemini,
                        input: inp,
                        output: out,
                        visible_output: visible,
                        cumulative: true,
                    });
                }
            }
            break;
        }

        // Incoming RPC request from AGY ACP server
        if let (Some(req_id), Some(method)) = (
            v.get("id").cloned(),
            v.get("method").and_then(Value::as_str),
        ) {
            if method == "session/request_permission" {
                let Some(rpc_resp) =
                    permission_response(&v, req_id, &tx, &mut cancel_rx, &mut proc).await
                else {
                    return;
                };
                match write_rpc(SERVER, &mut proc, &rpc_resp, &mut cancel_rx).await {
                    RpcWriteResult::Written => {}
                    RpcWriteResult::Cancelled => {
                        proc.cancel_and_shutdown(Some(&cancel_payload)).await;
                        let _ = tx.send(BackendEvent::Error(
                            "Остановлено пользователем (Esc)".to_string(),
                        ));
                        return;
                    }
                    RpcWriteResult::Err(e) => {
                        read_err = Some(e);
                        break;
                    }
                }
            } else if let Some(ref mut stdin) = proc.stdin {
                write_rpc_best_effort(
                    stdin,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "error": { "code": -32601, "message": format!("Unsupported method: {method}") }
                    }),
                    CANCEL_WRITE_TIMEOUT,
                )
                .await;
            }
            continue;
        }

        // Session update notification
        if v.get("method").and_then(Value::as_str) == Some("session/update") {
            if let Some(params) = v.get("params") {
                for ev in state.process_session_update(params) {
                    let _ = tx.send(ev);
                }
            }
        }
    }

    if !prompt_finished {
        let exit = proc
            .finish_after_eof(&mut cancel_rx, EOF_WAIT_TIMEOUT)
            .await;
        if *cancel_rx.borrow() {
            let _ = tx.send(BackendEvent::Error(
                "Остановлено пользователем (Esc)".to_string(),
            ));
            return;
        }
        let msg = if let Some(err) = read_err {
            err
        } else if let Some(ref te) = state.last_tool_error {
            format!(
                "agy не вернул ответ (ошибка инструмента: {})",
                truncate_chars(te, 300)
            )
        } else if !exit.stderr.trim().is_empty() {
            truncate_chars(&redact_diagnostic(exit.stderr.trim()), 400)
        } else if exit.timed_out {
            "agy acp закрыл поток, но не завершился вовремя (процесс остановлен)".to_string()
        } else if let Some(st) = exit.status {
            format!("agy acp завершился преждевременно ({:?})", st.code())
        } else {
            "agy acp завершился без финального ответа".to_string()
        };
        let _ = tx.send(BackendEvent::Error(redact_diagnostic(&msg)));
        return;
    }

    let _ = proc.finish_graceful(GRACEFUL_EXIT_TIMEOUT, false).await;

    if let Some(questions) = state.pending_questions.take() {
        let _ = tx.send(BackendEvent::RequestQuestion(QuestionRequest {
            agent: AgentKind::Gemini,
            questions,
            responder: None,
        }));
        let _ = tx.send(BackendEvent::Done {
            final_text: state.accumulated,
        });
        return;
    }

    if state.accumulated.trim().is_empty() {
        let msg = if let Some(ref te) = state.last_tool_error {
            format!(
                "agy не вернул ответ (ошибка инструмента: {})",
                truncate_chars(te, 300)
            )
        } else {
            "agy завершил ход без текстового ответа".to_string()
        };
        let _ = tx.send(BackendEvent::Error(redact_diagnostic(&msg)));
    } else {
        let _ = tx.send(BackendEvent::Done {
            final_text: state.accumulated,
        });
    }
}
