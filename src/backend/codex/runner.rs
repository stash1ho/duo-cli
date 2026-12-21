use super::SERVER;
use crate::backend::codex::permissions::server_response;
use crate::backend::codex::protocol::{fallback_input, steer_params};
use crate::backend::codex::setup::{start_prompt, SetupError};
use crate::backend::codex::state::CodexAppState;
use crate::backend::shared::process::{RpcProcess, EOF_WAIT_TIMEOUT, GRACEFUL_EXIT_TIMEOUT};
use crate::backend::shared::rpc::{write_rpc, RpcWriteResult};
use crate::backend::RunOptions;
use crate::sanitize::redact_diagnostic;
use crate::types::{truncate_chars, AgentKind, BackendEvent, SteerMessage};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use tokio::sync::{mpsc, watch};

pub(in crate::backend) async fn run_codex_turn(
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
        ["app-server", "--stdio"],
    ) {
        Ok(p) => p,
        Err(e) => {
            let _ = tx.send(BackendEvent::Error(redact_diagnostic(&e)));
            return;
        }
    };
    let (tid, turn_req_id, mut next_id) =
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

    // 4. Main event loop
    let mut state = CodexAppState::default();
    let mut queued = VecDeque::new();
    let mut pending_steer_reqs: HashMap<i64, SteerMessage> = HashMap::new();
    let mut steer_open = true;
    let mut cancel_open = true;

    let terminal = 'turn: loop {
        if *cancel_rx.borrow() {
            break None;
        }
        // Both turn/started and the turn/start response can unlock the queue.
        if let Some(active_turn) = state.turn_id.as_deref() {
            while let Some(steer) = queued.pop_front() {
                let id = next_id;
                next_id += 1;
                let request = json!({
                    "jsonrpc": "2.0", "id": id, "method": "turn/steer",
                    "params": steer_params(&tid, active_turn, &steer),
                });
                pending_steer_reqs.insert(id, steer);
                match write_rpc(SERVER, &mut proc, &request, &mut cancel_rx).await {
                    RpcWriteResult::Written => {}
                    RpcWriteResult::Cancelled | RpcWriteResult::Err(_) => {
                        break 'turn None;
                    }
                }
            }
        }

        let line = tokio::select! {
            changed = cancel_rx.changed(), if cancel_open => {
                cancel_open = changed.is_ok();
                continue;
            }
            msg = steer_rx.recv(), if steer_open => {
                match msg {
                    Some(steer) => queued.push_back(steer),
                    None => steer_open = false,
                }
                continue;
            }
            res = proc.lines.next_line() => {
                match res {
                    Ok(Some(l)) => l,
                    Ok(None) => break None,
                    Err(e) => break Some(BackendEvent::Error(redact_diagnostic(&format!("Ошибка чтения codex app-server: {e}")))),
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

        if v.get("method").is_none() {
            let Some(id) = v.get("id").and_then(Value::as_i64) else {
                continue;
            };
            if id == turn_req_id {
                if let Some(err) = v.get("error").filter(|err| !err.is_null()) {
                    let msg = err
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("Ошибка turn/start");
                    break Some(BackendEvent::Error(redact_diagnostic(msg)));
                }
                state.record_turn(&v["result"]);
            } else if pending_steer_reqs.contains_key(&id) {
                if !v["error"].is_null() || v.get("result").is_none() {
                    break None;
                }
                pending_steer_reqs.remove(&id);
                for event in state.steer_applied() {
                    let _ = tx.send(event);
                }
            }
            continue;
        }

        // Incoming RPC server requests (approvals + requestUserInput)
        if let (Some(req_id), Some(method)) = (
            v.get("id").cloned(),
            v.get("method").and_then(Value::as_str),
        ) {
            let Some(rpc_resp) =
                server_response(&v, req_id, method, &tx, &mut cancel_rx, &mut proc).await
            else {
                return;
            };
            match write_rpc(SERVER, &mut proc, &rpc_resp, &mut cancel_rx).await {
                RpcWriteResult::Written => {}
                RpcWriteResult::Cancelled => break None,
                RpcWriteResult::Err(e) => break Some(BackendEvent::Error(redact_diagnostic(&e))),
            }
            continue;
        }

        // Notifications
        if let Some(method) = v.get("method").and_then(Value::as_str) {
            let params = v.get("params").unwrap_or(&Value::Null);
            if params
                .get("threadId")
                .and_then(Value::as_str)
                .is_some_and(|id| id != tid)
            {
                continue;
            }
            if let (Some(active), Some(id)) = (
                state.turn_id.as_deref(),
                params
                    .get("turnId")
                    .or_else(|| params.pointer("/turn/id"))
                    .and_then(Value::as_str),
            ) {
                if id != active {
                    continue;
                }
            }
            for ev in state.process_notification(method, params) {
                let _ = tx.send(ev);
            }

            if method == "turn/completed" {
                if let Some((inp, out, reason)) = state.last_usage {
                    let visible = out.saturating_sub(reason);
                    let _ = tx.send(BackendEvent::Usage {
                        agent: AgentKind::Gpt,
                        input: inp,
                        output: out,
                        visible_output: visible,
                        cumulative: true,
                    });
                }

                break Some(state.finish(params));
            }
        }
    };

    // A completion or EOF may win select! while a steer is already in the channel.
    steer_rx.close();
    queued.extend(std::iter::from_fn(|| steer_rx.try_recv().ok()));
    let cancelled = *cancel_rx.borrow();
    let fallback = fallback_input(pending_steer_reqs, queued);
    let interrupt = cancelled || fallback.is_some();

    if interrupt {
        let interrupt_rpc = state.turn_id.as_deref().map(|active_turn| {
            json!({
                "jsonrpc": "2.0", "id": next_id, "method": "turn/interrupt",
                "params": { "threadId": tid, "turnId": active_turn }
            })
        });
        proc.cancel_and_shutdown(interrupt_rpc.as_ref()).await;
        let event = if cancelled {
            BackendEvent::Error("Остановлено пользователем (Esc)".into())
        } else {
            BackendEvent::SteerFallback(fallback.unwrap())
        };
        let _ = tx.send(event);
    } else if let Some(event) = terminal {
        let _ = proc.finish_graceful(GRACEFUL_EXIT_TIMEOUT, false).await;
        let _ = tx.send(event);
    } else {
        let exit = proc
            .finish_after_eof(&mut cancel_rx, EOF_WAIT_TIMEOUT)
            .await;
        if *cancel_rx.borrow() {
            let _ = tx.send(BackendEvent::Error(
                "Остановлено пользователем (Esc)".into(),
            ));
            return;
        }
        let msg = if !exit.stderr.trim().is_empty() {
            truncate_chars(&redact_diagnostic(exit.stderr.trim()), 400)
        } else if exit.timed_out {
            "codex app-server закрыл поток, но не завершился вовремя (процесс остановлен)"
                .to_string()
        } else if let Some(st) = exit.status {
            format!(
                "codex app-server завершился преждевременно ({:?})",
                st.code()
            )
        } else {
            "codex app-server завершился без финального ответа".to_string()
        };
        let _ = tx.send(BackendEvent::Error(redact_diagnostic(&msg)));
    }
}
