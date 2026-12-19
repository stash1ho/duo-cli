use super::SERVER;
use crate::backend::agy::permissions::permission_response;
use crate::backend::agy::protocol::{build_agy_acp_args, build_agy_prompt_blocks};
use crate::backend::agy::setup::start_prompt;
use crate::backend::agy::state::AgyAcpState;
use crate::backend::shared::rpc::{collect_stderr, write_rpc};
use crate::backend::RunOptions;
use crate::store::is_agy_orchestrator_model;
use crate::types::{truncate_chars, AgentKind, BackendEvent, QuestionRequest, SteerMessage};
use serde_json::{json, Value};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncBufReadExt;
use tokio::io::BufReader;
use tokio::process::Command;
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

    if is_agy_orchestrator_model(&opts.model) {
        if let (Some(p), Some(e)) = (&opts.agy_orch_planner, &opts.agy_orch_executor) {
            crate::config::sync_agy_orchestrator_settings(p, e);
        }
    }

    let mut cmd = Command::new(&opts.bin_path);
    cmd.current_dir(&opts.workspace)
        .args(build_agy_acp_args(&opts))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(BackendEvent::Error(format!(
                "Не удалось запустить {}: {e}",
                opts.bin_path
            )));
            return;
        }
    };

    let Some(mut stdin) = child.stdin.take() else {
        let _ = tx.send(BackendEvent::Error(
            "Не удалось открыть stdin agy acp".into(),
        ));
        return;
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = tx.send(BackendEvent::Error(
            "Не удалось открыть stdout agy acp".into(),
        ));
        return;
    };
    let stderr_task = collect_stderr(child.stderr.take());
    let mut lines = BufReader::new(stdout).lines();
    let Some((sid, mut prompt_id, mut next_id)) = start_prompt(
        &opts,
        &mut lines,
        &tx,
        &mut cancel_rx,
        &mut stdin,
        &mut child,
    )
    .await
    else {
        stderr_task.abort();
        return;
    };
    // 6. Stream session updates + interactive permission RPCs + Send Immediately steering
    let mut state = AgyAcpState::default();
    let mut prompt_finished = false;
    let mut steer_open = true;
    let mut cancel_open = true;

    loop {
        if *cancel_rx.borrow() {
            let _ = write_rpc(
                SERVER,
                &mut stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "session/cancel",
                    "params": { "sessionId": sid }
                }),
            )
            .await;
            stderr_task.abort();
            let _ = child.kill().await;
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
                    let _ = write_rpc(
                        SERVER,
                        &mut stdin,
                        &json!({
                            "jsonrpc": "2.0",
                            "method": "session/cancel",
                            "params": { "sessionId": sid }
                        }),
                    )
                    .await;
                    stderr_task.abort();
                    let _ = child.kill().await;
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
                        if write_rpc(
                            SERVER,
                            &mut stdin,
                            &json!({
                                "jsonrpc": "2.0",
                                "method": "session/cancel",
                                "params": { "sessionId": sid }
                            }),
                        )
                        .await
                        .is_err()
                        {
                            let _ = child.kill().await;
                            stderr_task.abort();
                            let _ = tx.send(BackendEvent::SteerFallback(steer));
                            return;
                        }

                        // Drain briefly until the cancelled session/prompt settles.
                        let deadline = tokio::time::Instant::now() + Duration::from_millis(2000);
                        let mut settled = false;
                        while tokio::time::Instant::now() < deadline {
                            let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
                            let next_res = tokio::select! {
                                changed = cancel_rx.changed(), if cancel_open => {
                                    if changed.is_err() {
                                        cancel_open = false;
                                        continue;
                                    }
                                    if *cancel_rx.borrow() {
                                        stderr_task.abort();
                                        let _ = child.kill().await;
                                        let _ = tx.send(BackendEvent::Error(
                                            "Остановлено пользователем (Esc)".to_string(),
                                        ));
                                        return;
                                    }
                                    continue;
                                }
                                r = tokio::time::timeout(rem, lines.next_line()) => r,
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
                                                let _ = write_rpc(
                                                    SERVER,
                                                    &mut stdin,
                                                    &json!({
                                                        "jsonrpc": "2.0",
                                                        "id": req_id,
                                                        "result": { "outcome": { "outcome": "cancelled" } }
                                                    }),
                                                )
                                                .await;
                                            }
                                        }
                                    }
                                }
                                _ => break,
                            }
                        }

                        if !settled {
                            let _ = child.kill().await;
                            stderr_task.abort();
                            let _ = tx.send(BackendEvent::SteerFallback(steer));
                            return;
                        }

                        let new_blocks = build_agy_prompt_blocks(&steer.prompt, &steer.images).await;
                        prompt_id = next_id;
                        next_id += 1;
                        if write_rpc(
                            SERVER,
                            &mut stdin,
                            &json!({
                                "jsonrpc": "2.0",
                                "id": prompt_id,
                                "method": "session/prompt",
                                "params": { "sessionId": sid, "prompt": new_blocks }
                            }),
                        )
                        .await
                        .is_err()
                        {
                            let _ = child.kill().await;
                            stderr_task.abort();
                            let _ = tx.send(BackendEvent::SteerFallback(steer));
                            return;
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
            res = lines.next_line() => {
                match res {
                    Ok(Some(l)) => l,
                    Ok(None) => break,
                    Err(e) => {
                        let _ = tx.send(BackendEvent::Error(format!("Ошибка чтения agy acp: {e}")));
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
                let _ = tx.send(BackendEvent::Error(msg.to_string()));
                drop(stdin);
                stderr_task.abort();
                let _ = child.kill().await;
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
                    permission_response(&v, req_id, &tx, &mut cancel_rx, &mut stdin, &mut child)
                        .await
                else {
                    stderr_task.abort();
                    return;
                };
                if let Err(e) = write_rpc(SERVER, &mut stdin, &rpc_resp).await {
                    let _ = tx.send(BackendEvent::Error(e));
                    break;
                }
            } else {
                let _ = write_rpc(
                    SERVER,
                    &mut stdin,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "error": { "code": -32601, "message": format!("Unsupported method: {method}") }
                    }),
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

    drop(stdin);
    let err_text = if !prompt_finished {
        let _ = child.wait().await;
        stderr_task.await.unwrap_or_default()
    } else {
        let _ = child.kill().await;
        stderr_task.abort();
        String::new()
    };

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
        } else if !err_text.trim().is_empty() {
            truncate_chars(err_text.trim(), 400)
        } else {
            "agy завершил ход без текстового ответа".to_string()
        };
        let _ = tx.send(BackendEvent::Error(msg));
    } else {
        let _ = tx.send(BackendEvent::Done {
            final_text: state.accumulated,
        });
    }
}
