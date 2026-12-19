use super::SERVER;
use crate::backend::codex::permissions::server_response;
use crate::backend::codex::protocol::{fallback_input, steer_params};
use crate::backend::codex::setup::start_prompt;
use crate::backend::codex::state::CodexAppState;
use crate::backend::shared::rpc::{collect_stderr, write_rpc};
use crate::backend::RunOptions;
use crate::types::{truncate_chars, AgentKind, BackendEvent, SteerMessage};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::process::Stdio;
use tokio::io::AsyncBufReadExt;
use tokio::io::BufReader;
use tokio::process::Command;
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

    let mut cmd = Command::new(&opts.bin_path);
    cmd.current_dir(&opts.workspace)
        .args(["app-server", "--stdio"])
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
            "Не удалось открыть stdin codex app-server".into(),
        ));
        return;
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = tx.send(BackendEvent::Error(
            "Не удалось открыть stdout codex app-server".into(),
        ));
        return;
    };
    let stderr_task = collect_stderr(child.stderr.take());
    let mut lines = BufReader::new(stdout).lines();
    let Some((tid, turn_req_id, mut next_id)) = start_prompt(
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
                if write_rpc(SERVER, &mut stdin, &request).await.is_err() {
                    break 'turn None;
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
            res = lines.next_line() => {
                match res {
                    Ok(Some(l)) => l,
                    Ok(None) => break None,
                    Err(e) => break Some(BackendEvent::Error(format!("Ошибка чтения codex app-server: {e}"))),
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
                    break Some(BackendEvent::Error(msg.into()));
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
            let Some(rpc_resp) = server_response(
                &v,
                req_id,
                method,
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
            if let Err(e) = write_rpc(SERVER, &mut stdin, &rpc_resp).await {
                break Some(BackendEvent::Error(e));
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
        if let Some(active_turn) = state.turn_id {
            let _ = write_rpc(
                SERVER,
                &mut stdin,
                &json!({
                    "jsonrpc": "2.0", "id": next_id, "method": "turn/interrupt",
                    "params": { "threadId": tid, "turnId": active_turn }
                }),
            )
            .await;
        }
    }
    drop(stdin);
    let event = if cancelled {
        Some(BackendEvent::Error(
            "Остановлено пользователем (Esc)".into(),
        ))
    } else {
        fallback.map(BackendEvent::SteerFallback).or(terminal)
    };
    if let Some(event) = event {
        // Give the server a short chance to process interrupt before forcing exit.
        if !interrupt
            || tokio::time::timeout(std::time::Duration::from_millis(100), child.wait())
                .await
                .is_err()
        {
            let _ = child.kill().await;
        }
        stderr_task.abort();
        let _ = tx.send(event);
    } else {
        let status = child.wait().await;
        let err_text = stderr_task.await.unwrap_or_default();
        let msg = match status {
            Ok(st) if !st.success() && !err_text.trim().is_empty() => {
                truncate_chars(err_text.trim(), 400)
            }
            Ok(st) => format!(
                "codex app-server завершился преждевременно ({:?})",
                st.code()
            ),
            Err(e) => format!("Ошибка ожидания codex app-server: {e}"),
        };
        let _ = tx.send(BackendEvent::Error(msg));
    }
}
