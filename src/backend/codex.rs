use crate::backend::RunOptions;
use crate::types::{
    truncate_chars, AgentKind, BackendEvent, PermissionOption, PermissionRequest, QuestionAnswer,
    QuestionItem, QuestionOption, QuestionRequest, SafetyMode, SteerMessage, TaskStatus, TaskStep,
    ToolCallUpdate, ToolCategory, ToolStatus,
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, Command};
use tokio::sync::{mpsc, oneshot, watch};

/// Incremental state while parsing `codex app-server --stdio` notifications.
#[derive(Default)]
pub struct CodexAppState {
    turn_id: Option<String>,
    thoughts: HashMap<String, String>,
    pub accumulated: String,
    pub item_texts: HashMap<String, String>,
    pub completed_messages: HashSet<String>,
    pub seen_tools: HashSet<String>,
    pub last_usage: Option<(u64, u64, u64)>,
}

fn codex_tool_descriptor(item: &Value) -> Option<(ToolCategory, String, Option<String>)> {
    let itype = item.get("type").and_then(Value::as_str).unwrap_or("");
    match itype {
        "commandExecution" => {
            let cmd = item.get("command").and_then(Value::as_str).unwrap_or("command");
            let trimmed = truncate_chars(cmd.trim(), 70);
            Some((
                ToolCategory::Command,
                format!("codex $ {trimmed}"),
                Some(trimmed),
            ))
        }
        "mcpToolCall" => {
            let server = item.get("server").and_then(Value::as_str).unwrap_or("");
            let tool = item.get("tool").and_then(Value::as_str).unwrap_or("mcp");
            let summary = if server.is_empty() {
                format!("codex mcp: {}", truncate_chars(tool, 55))
            } else {
                format!("codex mcp: {server}.{}", truncate_chars(tool, 45))
            };
            Some((ToolCategory::Other, summary, Some(tool.to_string())))
        }
        "webSearch" => {
            let q = item.get("query").and_then(Value::as_str).unwrap_or("search");
            let clean = truncate_chars(q, 55);
            Some((
                ToolCategory::Explore,
                format!("codex search: {clean}"),
                Some(clean),
            ))
        }
        "fileChange" => {
            let names = item
                .get("changes")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|c| c.get("path").and_then(Value::as_str))
                        .map(|p| {
                            Path::new(p)
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or(p)
                                .to_string()
                        })
                        .take(3)
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            let summary = if names.is_empty() {
                "codex: изменены файлы".to_string()
            } else {
                format!("codex: edit {names}")
            };
            let target = (!names.is_empty()).then_some(names);
            Some((ToolCategory::Edit, summary, target))
        }
        _ => None,
    }
}

fn extract_codex_file_diff(item: &Value) -> Option<String> {
    let arr = item.get("changes").and_then(Value::as_array)?;
    let mut out = String::new();
    for ch in arr.iter().take(6) {
        let path = ch.get("path").and_then(Value::as_str).unwrap_or("file");
        let short = Path::new(path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(path);
        if let Some(d) = ch
            .get("diff")
            .or_else(|| ch.get("unifiedDiff"))
            .or_else(|| ch.get("patch"))
            .and_then(Value::as_str)
        {
            if !d.trim().is_empty() {
                out.push_str(&format!("--- a/{short}\n+++ b/{short}\n"));
                for line in d.lines().take(60) {
                    out.push_str(line);
                    out.push('\n');
                }
                continue;
            }
        }
        let old_t = ch.get("oldText").and_then(Value::as_str);
        let new_t = ch.get("newText").and_then(Value::as_str);
        if old_t.is_some() || new_t.is_some() {
            out.push_str(&format!("--- a/{short}\n+++ b/{short}\n@@ change @@\n"));
            if let Some(o) = old_t {
                for l in o.lines().take(30) {
                    out.push_str(&format!("- {l}\n"));
                }
            }
            if let Some(n) = new_t {
                for l in n.lines().take(30) {
                    out.push_str(&format!("+ {l}\n"));
                }
            }
        }
    }
    (!out.trim().is_empty()).then_some(out)
}

fn parse_codex_plan_steps(params: &Value) -> Vec<TaskStep> {
    let Some(arr) = params.get("plan").and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|it| {
            let title = it
                .get("step")
                .or_else(|| it.get("title"))
                .and_then(Value::as_str)?
                .trim()
                .to_string();
            if title.is_empty() {
                return None;
            }
            let st_str = it.get("status").and_then(Value::as_str).unwrap_or("pending");
            let status = match st_str.to_ascii_lowercase().as_str() {
                "completed" | "done" => TaskStatus::Done,
                "inprogress" | "in_progress" => TaskStatus::InProgress,
                "failed" | "error" => TaskStatus::Failed,
                "skipped" => TaskStatus::Skipped,
                _ => TaskStatus::Pending,
            };
            Some(TaskStep { title, status })
        })
        .collect()
}

fn thought_update(id: &str, text: &str) -> BackendEvent {
    let snippet = truncate_chars(text.trim(), 64);
    BackendEvent::ToolUpdate(ToolCallUpdate {
        call_id: if id.is_empty() { "codex-thought" } else { id }.into(),
        category: ToolCategory::Thought,
        status: ToolStatus::Thought,
        summary: if snippet.is_empty() {
            "Thought".into()
        } else {
            format!("Thought ({snippet})")
        },
        target: None,
        diff: None,
    })
}

impl CodexAppState {
    fn record_turn(&mut self, params: &Value) {
        if let Some(id) = params
            .pointer("/turn/id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        {
            self.turn_id.get_or_insert_with(|| id.to_owned());
        }
    }

    fn steer_applied(&mut self) -> [BackendEvent; 2] {
        // Keep per-item prefixes to deduplicate late item/completed notifications.
        self.accumulated.clear();
        [
            BackendEvent::SteerApplied("GPT: запрос внедрён в текущий ход (turn/steer)".into()),
            BackendEvent::PromptSent,
        ]
    }

    fn finish(&mut self, params: &Value) -> BackendEvent {
        let status = params.pointer("/turn/status").and_then(Value::as_str);
        if status == Some("interrupted") {
            BackendEvent::Error("Ход Codex прерван".into())
        } else if let Some(msg) = params
            .pointer("/turn/error/message")
            .or_else(|| params.pointer("/turn/error"))
            .and_then(Value::as_str)
        {
            BackendEvent::Error(msg.into())
        } else if status == Some("failed") {
            BackendEvent::Error("Ход Codex завершился с ошибкой".into())
        } else if self.accumulated.trim().is_empty() {
            BackendEvent::Error("codex завершил ход без текстового ответа".into())
        } else {
            BackendEvent::Done {
                final_text: std::mem::take(&mut self.accumulated),
            }
        }
    }

    pub fn process_notification(&mut self, method: &str, params: &Value) -> Vec<BackendEvent> {
        let mut events = Vec::new();
        match method {
            "turn/started" => self.record_turn(params),
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                if let Some(delta) = params
                    .get("delta")
                    .and_then(Value::as_str)
                    .filter(|d| !d.is_empty())
                {
                    let id = params.get("itemId").and_then(Value::as_str).unwrap_or("");
                    let text = self.thoughts.entry(id.into()).or_default();
                    let remaining = 65usize.saturating_sub(text.chars().count());
                    if remaining > 0 {
                        text.extend(delta.chars().take(remaining).map(|c| {
                            if c.is_whitespace() {
                                ' '
                            } else {
                                c
                            }
                        }));
                        events.push(thought_update(id, text));
                    }
                }
            }
            "turn/plan/updated" => {
                let steps = parse_codex_plan_steps(params);
                events.push(BackendEvent::TasksUpdated(steps));
            }
            "item/agentMessage/delta" => {
                if let Some(delta) = params.get("delta").and_then(Value::as_str) {
                    if !delta.is_empty() {
                        if let Some(item_id) = params.get("itemId").and_then(Value::as_str) {
                            self.item_texts
                                .entry(item_id.to_string())
                                .or_default()
                                .push_str(delta);
                        }
                        self.accumulated.push_str(delta);
                        events.push(BackendEvent::TextDelta(delta.to_string()));
                    }
                }
            }
            "item/started" => {
                if let Some(item) = params.get("item") {
                    let iid = item.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                    if let Some((category, summary, target)) = codex_tool_descriptor(item) {
                        if iid.is_empty() || self.seen_tools.insert(iid.clone()) {
                            let diff = if category == ToolCategory::Edit {
                                extract_codex_file_diff(item)
                            } else {
                                None
                            };
                            events.push(BackendEvent::ToolUpdate(ToolCallUpdate {
                                call_id: iid,
                                category,
                                status: ToolStatus::Running,
                                summary,
                                target,
                                diff,
                            }));
                        }
                    }
                }
            }
            "item/completed" => {
                if let Some(item) = params.get("item") {
                    let itype = item.get("type").and_then(Value::as_str).unwrap_or("");
                    let iid = item.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                    match itype {
                        "agentMessage" => {
                            if !iid.is_empty() && !self.completed_messages.insert(iid.clone()) {
                                return events;
                            }
                            if let Some(text) = item.get("text").and_then(Value::as_str) {
                                let prev = self.item_texts.get(&iid).map(String::as_str).unwrap_or("");
                                if let Some(rest) = text.strip_prefix(prev) {
                                    if !rest.is_empty() {
                                        if !self.accumulated.is_empty() && prev.is_empty() {
                                            self.accumulated.push_str("\n\n");
                                            events.push(BackendEvent::TextDelta("\n\n".into()));
                                        }
                                        self.accumulated.push_str(rest);
                                        events.push(BackendEvent::TextDelta(rest.to_string()));
                                    }
                                } else if prev.is_empty() && !text.is_empty() {
                                    if !self.accumulated.is_empty() {
                                        self.accumulated.push_str("\n\n");
                                        events.push(BackendEvent::TextDelta("\n\n".into()));
                                    }
                                    self.accumulated.push_str(text);
                                    events.push(BackendEvent::TextDelta(text.to_string()));
                                }
                            }
                        }
                        "reasoning" => {
                            let streamed = self.thoughts.remove(&iid).unwrap_or_default();
                            let summary = item
                                .get("summary")
                                .and_then(Value::as_array)
                                .and_then(|parts| {
                                    parts
                                        .iter()
                                        .filter_map(Value::as_str)
                                        .find(|s| !s.trim().is_empty())
                                })
                                .unwrap_or(&streamed);
                            events.push(thought_update(&iid, summary));
                        }
                        "commandExecution" | "fileChange" | "webSearch" | "mcpToolCall" => {
                            if let Some((category, summary, target)) = codex_tool_descriptor(item) {
                                let st_str = item
                                    .get("status")
                                    .and_then(Value::as_str)
                                    .unwrap_or("");
                                let bad_exit = item
                                    .get("exitCode")
                                    .and_then(Value::as_i64)
                                    .is_some_and(|c| c != 0);
                                let failed = st_str.eq_ignore_ascii_case("failed")
                                    || st_str.eq_ignore_ascii_case("declined")
                                    || bad_exit;
                                let diff = if category == ToolCategory::Edit {
                                    extract_codex_file_diff(item)
                                } else {
                                    None
                                };
                                events.push(BackendEvent::ToolUpdate(ToolCallUpdate {
                                    call_id: iid,
                                    category,
                                    status: if failed {
                                        ToolStatus::Error
                                    } else {
                                        ToolStatus::Success
                                    },
                                    summary,
                                    target,
                                    diff,
                                }));
                            }
                        }
                        _ => {}
                    }
                }
            }
            "thread/tokenUsage/updated" => {
                if let Some(last) = params.pointer("/tokenUsage/last") {
                    let inp = last.get("inputTokens").and_then(Value::as_u64).unwrap_or(0);
                    let out = last.get("outputTokens").and_then(Value::as_u64).unwrap_or(0);
                    let reason = last
                        .get("reasoningOutputTokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    self.last_usage = Some((inp, out, reason));
                }
            }
            "account/rateLimits/updated" => {
                if let Some(rl) = params.get("rateLimits") {
                    let lid = rl.get("limitId").and_then(Value::as_str);
                    if lid.is_none() || lid == Some("codex") {
                        let u5 = rl.pointer("/primary/usedPercent").and_then(Value::as_f64);
                        let r5 = rl.pointer("/primary/resetsAt").and_then(Value::as_i64);
                        let u7 = rl.pointer("/secondary/usedPercent").and_then(Value::as_f64);
                        let r7 = rl.pointer("/secondary/resetsAt").and_then(Value::as_i64);
                        if u5.is_some() || u7.is_some() {
                            events.push(BackendEvent::RateLimits {
                                codex_5h_used: u5,
                                codex_5h_reset: r5,
                                codex_7d_used: u7,
                                codex_7d_reset: r7,
                            });
                        }
                    }
                }
            }
            _ => {}
        }
        events
    }
}

/// Map `SafetyMode` to `(approvalPolicy, sandbox)` for `codex app-server`.
pub fn codex_safety_params(safety: SafetyMode) -> (&'static str, &'static str) {
    match safety {
        SafetyMode::Plan => ("untrusted", "read-only"),
        SafetyMode::Safe => ("on-request", "workspace-write"),
        SafetyMode::Auto => ("never", "workspace-write"),
    }
}

/// Parse `item/tool/requestUserInput` server request parameters into `Vec<QuestionItem>`.
pub fn parse_codex_user_input_questions(params: &Value) -> Vec<QuestionItem> {
    let Some(arr) = params.get("questions").and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .enumerate()
        .filter_map(|(idx, q)| {
            let id = q
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| format!("q_{idx}"));
            let header = q
                .get("header")
                .and_then(Value::as_str)
                .unwrap_or("Вопрос")
                .to_string();
            let prompt = q.get("question").and_then(Value::as_str)?.trim().to_string();
            if prompt.is_empty() {
                return None;
            }
            let options = q
                .get("options")
                .and_then(Value::as_array)
                .map(|opts| {
                    opts.iter()
                        .filter_map(|o| {
                            let label = o.get("label").and_then(Value::as_str)?.to_string();
                            let description = o
                                .get("description")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            Some(QuestionOption { label, description })
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(QuestionItem {
                id,
                header,
                prompt,
                options,
                multi_select: false,
            })
        })
        .collect()
}

fn format_user_input_rpc_response(answers: Option<Vec<QuestionAnswer>>) -> Value {
    let mut map = serde_json::Map::new();
    if let Some(items) = answers {
        for item in items {
            map.insert(item.id, json!({ "answers": item.answers }));
        }
    }
    json!({ "answers": map })
}

async fn write_rpc(stdin: &mut ChildStdin, payload: &Value) -> Result<(), String> {
    let mut line = serde_json::to_string(payload).map_err(|e| e.to_string())?;
    line.push('\n');
    stdin
        .write_all(line.as_bytes())
        .await
        .map_err(|e| format!("Ошибка записи в codex app-server: {e}"))?;
    stdin
        .flush()
        .await
        .map_err(|e| format!("Ошибка flush в codex app-server: {e}"))
}

async fn read_response_for_id(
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

        if let (Some(req_id), Some(method)) =
            (v.get("id").cloned(), v.get("method").and_then(Value::as_str))
        {
            let _ = write_rpc(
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

fn input_items(prompt: &str, images: &[String]) -> Vec<Value> {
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

fn steer_params(thread: &str, turn: &str, steer: &SteerMessage) -> Value {
    json!({
        "threadId": thread,
        "expectedTurnId": turn,
        "input": input_items(&steer.prompt, &steer.images),
    })
}

// App replaces the receiver on the first fallback. Replay all unconfirmed input together.
fn fallback_input(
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

pub async fn run_codex_turn(
    opts: RunOptions,
    tx: mpsc::UnboundedSender<BackendEvent>,
    mut cancel_rx: watch::Receiver<bool>,
    mut steer_rx: mpsc::UnboundedReceiver<SteerMessage>,
) {
    if *cancel_rx.borrow() {
        let _ = tx.send(BackendEvent::Error("Остановлено пользователем (Esc)".to_string()));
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
        let _ = tx.send(BackendEvent::Error("Не удалось открыть stdin codex app-server".into()));
        return;
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = tx.send(BackendEvent::Error("Не удалось открыть stdout codex app-server".into()));
        return;
    };
    let stderr = child.stderr.take();
    let stderr_task = tokio::spawn(async move {
        let mut buf = String::new();
        if let Some(err) = stderr {
            let mut reader = BufReader::new(err).lines();
            while let Ok(Some(l)) = reader.next_line().await {
                if !buf.is_empty() {
                    buf.push('\n');
                }
                buf.push_str(&l);
            }
        }
        buf
    });

    let mut lines = BufReader::new(stdout).lines();

    // 1. initialize + initialized notification
    if let Err(e) = write_rpc(
        &mut stdin,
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
        return;
    }
    match read_response_for_id(&mut lines, &mut stdin, 1, &mut cancel_rx).await {
        Ok(resp) if resp.get("error").is_some() => {
            let msg = resp
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("Ошибка initialize codex app-server");
            let _ = tx.send(BackendEvent::Error(msg.to_string()));
            return;
        }
        Err(e) => {
            let _ = child.kill().await;
            let _ = tx.send(BackendEvent::Error(e));
            return;
        }
        Ok(_) => {}
    }
    let _ = write_rpc(&mut stdin, &json!({ "jsonrpc": "2.0", "method": "initialized" })).await;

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
            if write_rpc(
                &mut stdin,
                &json!({ "jsonrpc": "2.0", "id": req_id, "method": "thread/resume", "params": params }),
            )
            .await
            .is_ok()
            {
                if let Ok(resp) =
                    read_response_for_id(&mut lines, &mut stdin, req_id, &mut cancel_rx).await
                {
                    if resp.get("error").is_none() {
                        thread_id = resp
                            .pointer("/result/thread/id")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .or_else(|| Some(trimmed_sid.to_string()));
                    }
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
            &mut stdin,
            &json!({ "jsonrpc": "2.0", "id": req_id, "method": "thread/start", "params": params }),
        )
        .await
        {
            let _ = tx.send(BackendEvent::Error(e));
            return;
        }
        match read_response_for_id(&mut lines, &mut stdin, req_id, &mut cancel_rx).await {
            Ok(resp) if resp.get("error").is_some() => {
                let msg = resp
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("Ошибка запуска thread/start");
                let _ = tx.send(BackendEvent::Error(msg.to_string()));
                return;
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
                return;
            }
        }
    }

    let Some(tid) = thread_id else {
        let _ = tx.send(BackendEvent::Error("codex app-server не вернул threadId".into()));
        return;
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
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "id": turn_req_id, "method": "turn/start", "params": turn_params }),
    )
    .await
    {
        let _ = tx.send(BackendEvent::Error(e));
        return;
    }
    let _ = tx.send(BackendEvent::PromptSent);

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
                if write_rpc(&mut stdin, &request).await.is_err() {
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
        if let (Some(req_id), Some(method)) =
            (v.get("id").cloned(), v.get("method").and_then(Value::as_str))
        {
            let params = v.get("params").unwrap_or(&Value::Null);
            let rpc_resp = match method {
                "item/commandExecution/requestApproval" | "execCommandApproval" => {
                    let cmd_str = params
                        .get("command")
                        .and_then(Value::as_str)
                        .unwrap_or("команда");
                    let reason = params
                        .get("reason")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let detail = if reason.is_empty() {
                        format!("$ {}", truncate_chars(cmd_str, 80))
                    } else {
                        format!("$ {} — {}", truncate_chars(cmd_str, 55), truncate_chars(reason, 45))
                    };
                    let options = vec![
                        PermissionOption { id: "accept".into(), label: "Разрешить".into(), is_allow: true },
                        PermissionOption { id: "acceptForSession".into(), label: "Разрешить на сессию".into(), is_allow: true },
                        PermissionOption { id: "decline".into(), label: "Отклонить".into(), is_allow: false },
                        PermissionOption { id: "cancel".into(), label: "Отменить ход".into(), is_allow: false },
                    ];
                    let decision = await_permission_from_ui(
                        &tx,
                        &mut cancel_rx,
                        &mut stdin,
                        &req_id,
                        &mut child,
                        "Выполнить команду Codex",
                        detail,
                        options,
                    )
                    .await;
                    let Some(chosen) = decision else { return; };
                    json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "result": { "decision": chosen }
                    })
                }
                "item/fileChange/requestApproval" | "applyPatchApproval" => {
                    let reason = params
                        .get("reason")
                        .and_then(Value::as_str)
                        .unwrap_or("Изменение файлов в проекте");
                    let options = vec![
                        PermissionOption { id: "accept".into(), label: "Принять правки".into(), is_allow: true },
                        PermissionOption { id: "acceptForSession".into(), label: "Принять на сессию".into(), is_allow: true },
                        PermissionOption { id: "decline".into(), label: "Отклонить".into(), is_allow: false },
                        PermissionOption { id: "cancel".into(), label: "Отменить ход".into(), is_allow: false },
                    ];
                    let decision = await_permission_from_ui(
                        &tx,
                        &mut cancel_rx,
                        &mut stdin,
                        &req_id,
                        &mut child,
                        "Изменить файлы (Codex)",
                        truncate_chars(reason, 90),
                        options,
                    )
                    .await;
                    let Some(chosen) = decision else { return; };
                    json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "result": { "decision": chosen }
                    })
                }
                "item/tool/requestUserInput" => {
                    let questions = parse_codex_user_input_questions(params);
                    if questions.is_empty() {
                        json!({ "jsonrpc": "2.0", "id": req_id, "result": { "answers": {} } })
                    } else {
                        let (resp_tx, mut resp_rx) = oneshot::channel();
                        let _ = tx.send(BackendEvent::RequestQuestion(QuestionRequest {
                            agent: AgentKind::Gpt,
                            questions,
                            responder: Some(resp_tx),
                        }));
                        let answers = tokio::select! {
                            r = &mut resp_rx => r.ok().flatten(),
                            changed = cancel_rx.changed() => {
                                if changed.is_ok() && *cancel_rx.borrow() {
                                    let _ = write_rpc(
                                        &mut stdin,
                                        &json!({ "jsonrpc": "2.0", "id": req_id, "result": { "answers": {} } }),
                                    )
                                    .await;
                                    let _ = child.kill().await;
                                    let _ = tx.send(BackendEvent::Error("Остановлено пользователем (Esc)".into()));
                                    return;
                                }
                                resp_rx.await.ok().flatten()
                            }
                        };
                        json!({
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "result": format_user_input_rpc_response(answers)
                        })
                    }
                }
                _ => json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "error": { "code": -32601, "message": format!("Unsupported method: {method}") }
                }),
            };

            if let Err(e) = write_rpc(&mut stdin, &rpc_resp).await {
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

#[allow(clippy::too_many_arguments)]
async fn await_permission_from_ui(
    tx: &mpsc::UnboundedSender<BackendEvent>,
    cancel_rx: &mut watch::Receiver<bool>,
    stdin: &mut ChildStdin,
    req_id: &Value,
    child: &mut tokio::process::Child,
    title: &str,
    detail: String,
    options: Vec<PermissionOption>,
) -> Option<String> {
    let (resp_tx, mut resp_rx) = oneshot::channel();
    let _ = tx.send(BackendEvent::RequestPermission(PermissionRequest {
        agent: AgentKind::Gpt,
        title: title.to_string(),
        detail,
        options,
        responder: resp_tx,
    }));

    let chosen = tokio::select! {
        r = &mut resp_rx => r.ok().flatten(),
        changed = cancel_rx.changed() => {
            if changed.is_ok() && *cancel_rx.borrow() {
                let _ = write_rpc(
                    stdin,
                    &json!({ "jsonrpc": "2.0", "id": req_id, "result": { "decision": "cancel" } }),
                )
                .await;
                let _ = child.kill().await;
                let _ = tx.send(BackendEvent::Error("Остановлено пользователем (Esc)".to_string()));
                return None;
            }
            resp_rx.await.ok().flatten()
        }
    };

    Some(chosen.unwrap_or_else(|| "decline".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steer(prompt: &str) -> SteerMessage {
        SteerMessage {
            prompt: prompt.into(),
            images: vec![format!("{prompt}.png")],
        }
    }

    #[test]
    fn steer_uses_active_turn_and_shared_input_format() {
        let mut msg = steer("hello");
        msg.images.extend(["  ".into(), " /tmp/photo.jpg ".into()]);
        assert_eq!(
            steer_params("thread", "active", &msg),
            json!({
                "threadId": "thread", "expectedTurnId": "active",
                "input": [
                    {"type": "text", "text": "hello", "text_elements": []},
                    {"type": "localImage", "path": "hello.png"},
                    {"type": "localImage", "path": "/tmp/photo.jpg"}
                ]
            })
        );
    }

    #[test]
    fn started_unlocks_steer_before_start_reply() {
        let mut state = CodexAppState::default();
        state.process_notification("turn/started", &json!({"turn": {"id": "early"}}));
        assert_eq!(state.turn_id.as_deref(), Some("early"));
        state.record_turn(&json!({}));
        assert_eq!(state.turn_id.as_deref(), Some("early"));
    }

    #[test]
    fn reasoning_deltas_update_one_thought_per_item() {
        for method in [
            "item/reasoning/summaryTextDelta",
            "item/reasoning/textDelta",
        ] {
            let mut state = CodexAppState::default();
            for (delta, expected) in [
                ("План", "Thought (План)"),
                (" действий", "Thought (План действий)"),
            ] {
                let events =
                    state.process_notification(method, &json!({"itemId": "r", "delta": delta}));
                assert!(matches!(events.as_slice(), [BackendEvent::ToolUpdate(u)]
                    if u.call_id == "r" && u.category == ToolCategory::Thought
                        && u.status == ToolStatus::Thought && u.summary == expected));
            }
            let events = state.process_notification(
                "item/completed",
                &json!({"item": {"id": "r", "type": "reasoning", "summary": []}}),
            );
            assert!(matches!(events.as_slice(), [BackendEvent::ToolUpdate(u)]
                if u.summary == "Thought (План действий)"));
            assert!(state.thoughts.is_empty() && state.accumulated.is_empty());
        }
    }

    #[test]
    fn steer_resets_answer_and_preserves_item_deduplication() {
        let mut state = CodexAppState::default();
        state.process_notification(
            "item/agentMessage/delta",
            &json!({"itemId":"a","delta":"old"}),
        );
        assert!(matches!(
            state.steer_applied(),
            [BackendEvent::SteerApplied(_), BackendEvent::PromptSent]
        ));
        assert!(state.accumulated.is_empty());
        state.process_notification(
            "item/completed",
            &json!({"item":{"type":"agentMessage","id":"a","text":"old"}}),
        );
        state.process_notification(
            "item/agentMessage/delta",
            &json!({"itemId":"b","delta":"new"}),
        );
        assert!(
            matches!(state.finish(&json!({"turn":{"status":"completed"}})),
            BackendEvent::Done { final_text } if final_text == "new")
        );
    }

    #[test]
    fn interrupted_or_failed_turn_never_finishes_with_partial_text() {
        let mut state = CodexAppState::default();
        state.accumulated.push_str("partial");
        for status in ["interrupted", "failed"] {
            assert!(matches!(
                state.finish(&json!({"turn":{"status":status}})),
                BackendEvent::Error(_)
            ));
        }
    }

    #[test]
    fn fallback_preserves_pending_and_queued_messages_in_order() {
        let pending = HashMap::from([(5, steer("b")), (4, steer("a"))]);
        let msg = fallback_input(pending, VecDeque::from([steer("c")])).unwrap();
        assert_eq!(msg.prompt, "a\n\nb\n\nc");
        assert_eq!(msg.images, ["a.png", "b.png", "c.png"]);
    }

    #[test]
    fn test_codex_safety_params_mapping() {
        assert_eq!(codex_safety_params(SafetyMode::Plan), ("untrusted", "read-only"));
        assert_eq!(codex_safety_params(SafetyMode::Safe), ("on-request", "workspace-write"));
        assert_eq!(codex_safety_params(SafetyMode::Auto), ("never", "workspace-write"));
    }

    #[test]
    fn test_codex_app_server_streaming_and_rate_limits() {
        let mut st = CodexAppState::default();

        let e1 = st.process_notification(
            "item/started",
            &json!({ "item": { "id": "cmd1", "type": "commandExecution", "command": "cargo test" } }),
        );
        assert!(matches!(
            &e1[0],
            BackendEvent::ToolUpdate(u)
                if u.call_id == "cmd1"
                    && u.status == ToolStatus::Running
                    && u.summary == "codex $ cargo test"
        ));

        let e1_done = st.process_notification(
            "item/completed",
            &json!({ "item": { "id": "cmd1", "type": "commandExecution", "command": "cargo test", "exitCode": 1 } }),
        );
        assert!(matches!(
            &e1_done[0],
            BackendEvent::ToolUpdate(u)
                if u.call_id == "cmd1" && u.status == ToolStatus::Error
        ));

        let ep = st.process_notification(
            "turn/plan/updated",
            &json!({ "plan": [
                { "step": "Изучить код", "status": "completed" },
                { "step": "Добавить тесты", "status": "inProgress" }
            ] }),
        );
        assert!(matches!(
            &ep[0],
            BackendEvent::TasksUpdated(steps)
                if steps.len() == 2
                    && steps[0].status == TaskStatus::Done
                    && steps[1].status == TaskStatus::InProgress
        ));

        let e2 = st.process_notification(
            "item/agentMessage/delta",
            &json!({ "itemId": "m1", "delta": "Привет, " }),
        );
        let e3 = st.process_notification(
            "item/agentMessage/delta",
            &json!({ "itemId": "m1", "delta": "мир!" }),
        );
        assert!(matches!(&e2[0], BackendEvent::TextDelta(s) if s == "Привет, "));
        assert!(matches!(&e3[0], BackendEvent::TextDelta(s) if s == "мир!"));

        // Completed item matching accumulated deltas must not duplicate text.
        let e4 = st.process_notification(
            "item/completed",
            &json!({ "item": { "id": "m1", "type": "agentMessage", "text": "Привет, мир!" } }),
        );
        assert!(e4.is_empty());

        st.process_notification(
            "thread/tokenUsage/updated",
            &json!({ "tokenUsage": { "last": { "inputTokens": 100, "outputTokens": 50, "reasoningOutputTokens": 30 } } }),
        );
        assert_eq!(st.last_usage, Some((100, 50, 30)));

        let e5 = st.process_notification(
            "account/rateLimits/updated",
            &json!({
                "rateLimits": {
                    "limitId": "codex",
                    "primary": { "usedPercent": 12.0, "resetsAt": 1000 },
                    "secondary": { "usedPercent": 45.0, "resetsAt": 2000 }
                }
            }),
        );
        assert!(matches!(
            e5[0],
            BackendEvent::RateLimits {
                codex_5h_used: Some(12.0),
                codex_7d_used: Some(45.0),
                ..
            }
        ));
    }

    #[test]
    fn test_parse_codex_user_input_questions() {
        let params = json!({
            "questions": [{
                "id": "theme_q",
                "header": "Тема",
                "question": "Выбери тему",
                "options": [
                    { "label": "Dark", "description": "Тёмная" },
                    { "label": "Light", "description": "Светлая" }
                ]
            }]
        });
        let qs = parse_codex_user_input_questions(&params);
        assert_eq!(qs.len(), 1);
        assert_eq!(qs[0].id, "theme_q");
        assert_eq!(qs[0].options.len(), 2);
        assert_eq!(qs[0].options[1].description, "Светлая");
    }
}
