use crate::backend::RunOptions;
use crate::store::{
    is_agy_orchestrator_model, resolve_agy_orchestrator_acp_id, split_agy_model_effort,
    AGY_ORCHESTRATOR_MODEL_ID,
};
use crate::types::{
    truncate_chars, AgentKind, BackendEvent, PermissionOption, PermissionRequest, QuestionItem,
    QuestionOption, QuestionRequest, SafetyMode, SteerMessage, TaskStatus, TaskStep,
    ToolCallUpdate, ToolCategory, ToolStatus,
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, Command};
use tokio::sync::{mpsc, oneshot, watch};

/// Incremental state while parsing `agy acp --stdio` JSON-RPC notifications.
#[derive(Default)]
pub struct AgyAcpState {
    pub accumulated: String,
    pub tool_states: HashMap<String, (ToolStatus, String)>,
    pub seen_tool_errors: HashSet<String>,
    pub pending_questions: Option<Vec<QuestionItem>>,
    pub last_tool_error: Option<String>,
    pub thought_started: Option<Instant>,
    pub thought_snippet: String,
}

fn parse_task_status_str(raw: &str) -> TaskStatus {
    match raw.trim().to_ascii_lowercase().as_str() {
        "done" | "completed" | "finished" | "success" => TaskStatus::Done,
        "in_progress" | "running" | "active" => TaskStatus::InProgress,
        "failed" | "error" => TaskStatus::Failed,
        "skipped" | "cancelled" | "canceled" => TaskStatus::Skipped,
        _ => TaskStatus::Pending,
    }
}

fn parse_acp_plan_steps(items: &[Value]) -> Vec<TaskStep> {
    items
        .iter()
        .filter_map(|it| {
            let title = it
                .get("title")
                .or_else(|| it.get("content"))
                .or_else(|| it.get("step"))
                .and_then(Value::as_str)?
                .trim()
                .to_string();
            if title.is_empty() {
                return None;
            }
            let st_raw = it.get("status").and_then(Value::as_str).unwrap_or("pending");
            Some(TaskStep {
                title,
                status: parse_task_status_str(st_raw),
            })
        })
        .collect()
}

fn classify_acp_tool(name: &str, args: &Value) -> (ToolCategory, Option<String>) {
    match name {
        "run_command" => {
            let cmd = args
                .get("CommandLine")
                .or_else(|| args.get("command"))
                .and_then(Value::as_str)
                .map(|s| truncate_chars(s.trim(), 56));
            (ToolCategory::Command, cmd)
        }
        "read_file" | "view_file" | "view_file_outline" | "view_code_item" => {
            let path = args
                .get("Path")
                .or_else(|| args.get("AbsolutePath"))
                .or_else(|| args.get("path"))
                .and_then(Value::as_str)
                .map(short_path);
            (ToolCategory::Explore, path)
        }
        "grep_search" | "find_by_name" | "list_dir" => {
            let q = args
                .get("Query")
                .or_else(|| args.get("Pattern"))
                .or_else(|| args.get("SearchPath"))
                .or_else(|| args.get("DirectoryPath"))
                .and_then(Value::as_str)
                .map(|s| truncate_chars(s.trim(), 40));
            (ToolCategory::Explore, q)
        }
        "edit_file"
        | "write_file"
        | "replace_file_content"
        | "multi_replace_file_content"
        | "write_to_file" => {
            let path = args
                .get("Path")
                .or_else(|| args.get("TargetFile"))
                .or_else(|| args.get("path"))
                .and_then(Value::as_str)
                .map(short_path);
            (ToolCategory::Edit, path)
        }
        "read_url_content" => {
            let url = args
                .get("Url")
                .or_else(|| args.get("url"))
                .and_then(Value::as_str)
                .map(|s| truncate_chars(s.trim(), 48));
            (ToolCategory::Explore, url)
        }
        "search_web" | "web_search" => {
            let q = args
                .get("query")
                .or_else(|| args.get("Query"))
                .and_then(Value::as_str)
                .map(|s| truncate_chars(s.trim(), 48));
            (ToolCategory::Other, q)
        }
        _ => (ToolCategory::Other, None),
    }
}

impl AgyAcpState {
    pub fn process_session_update(&mut self, params: &Value) -> Vec<BackendEvent> {
        let mut events = Vec::new();
        let Some(update) = params.get("update") else {
            return events;
        };
        let kind = update
            .get("sessionUpdate")
            .and_then(Value::as_str)
            .unwrap_or("");

        match kind {
            "agent_message_chunk" => {
                if let Some(text) = update.pointer("/content/text").and_then(Value::as_str) {
                    if !text.is_empty() {
                        self.accumulated.push_str(text);
                        events.push(BackendEvent::TextDelta(text.to_string()));
                    }
                }
            }
            "agent_thought_chunk" | "thought" => {
                let text = update
                    .pointer("/content/text")
                    .or_else(|| update.get("text"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if !text.is_empty() {
                    let start = *self.thought_started.get_or_insert_with(Instant::now);
                    if self.thought_snippet.chars().count() < 100 {
                        let clean = text.replace(['\n', '\r'], " ");
                        self.thought_snippet.push_str(&clean);
                    }
                    let secs = start.elapsed().as_secs();
                    let snip = truncate_chars(self.thought_snippet.trim(), 68);
                    let summary = if snip.is_empty() {
                        format!("Thought for {secs}s")
                    } else {
                        format!("Thought for {secs}s ({snip})")
                    };
                    events.push(BackendEvent::ToolUpdate(ToolCallUpdate {
                        call_id: "agy-thought".to_string(),
                        category: ToolCategory::Thought,
                        status: ToolStatus::Thought,
                        summary,
                        target: None,
                        diff: None,
                    }));
                }
            }
            "plan" => {
                if let Some(entries) = update.get("entries").and_then(Value::as_array) {
                    let steps = parse_acp_plan_steps(entries);
                    if !steps.is_empty() {
                        events.push(BackendEvent::TasksUpdated(steps));
                    }
                }
            }
            "tool_call" | "tool_call_update" => {
                let tool_id = update
                    .get("toolCallId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let name = update
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("tool");
                let status_str = update
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let args = update
                    .get("args")
                    .or_else(|| update.get("rawInput"))
                    .unwrap_or(&Value::Null);

                if name == "ask_question" {
                    if let Some(qs) = parse_acp_ask_question(update) {
                        if !qs.is_empty() {
                            self.pending_questions = Some(qs);
                        }
                    }
                    return events;
                }

                if name == "update_steps" {
                    if let Some(arr) = args.get("steps").and_then(Value::as_array) {
                        let steps = parse_acp_plan_steps(arr);
                        events.push(BackendEvent::TasksUpdated(steps));
                    }
                    return events;
                }

                let mapped_status = match status_str.to_ascii_lowercase().as_str() {
                    "completed" | "done" | "succeeded" | "success" => ToolStatus::Success,
                    "failed" | "error" | "cancelled" | "canceled" => ToolStatus::Error,
                    _ => ToolStatus::Running,
                };

                let (category, target) = classify_acp_tool(name, args);
                let mut summary = parse_acp_tool_summary(update);

                if mapped_status == ToolStatus::Error {
                    if let Some(err_msg) = extract_tool_error(update) {
                        self.last_tool_error = Some(err_msg.clone());
                        summary = format!(
                            "agy ! {}: {}",
                            truncate_chars(name, 24),
                            truncate_chars(&err_msg, 72)
                        );
                    }
                    if !tool_id.is_empty() {
                        self.seen_tool_errors.insert(tool_id.clone());
                    }
                }

                let should_emit = if tool_id.is_empty() {
                    kind == "tool_call" || mapped_status == ToolStatus::Error
                } else {
                    match self.tool_states.get(&tool_id) {
                        Some((prev_st, prev_sum)) => {
                            *prev_st != mapped_status || *prev_sum != summary
                        }
                        None => true,
                    }
                };

                if !tool_id.is_empty() {
                    self.tool_states
                        .insert(tool_id.clone(), (mapped_status, summary.clone()));
                }

                if should_emit {
                    let diff = if category == ToolCategory::Edit {
                        extract_acp_edit_diff(name, args, update)
                    } else {
                        None
                    };
                    events.push(BackendEvent::ToolUpdate(ToolCallUpdate {
                        call_id: tool_id,
                        category,
                        status: mapped_status,
                        summary,
                        target,
                        diff,
                    }));
                }
            }
            _ => {}
        }

        events
    }
}

fn append_diff_lines(out: &mut String, prefix: char, text: &str, max_lines: usize) {
    for line in text.lines().take(max_lines) {
        out.push(prefix);
        out.push(' ');
        out.push_str(line);
        out.push('\n');
    }
}

fn extract_acp_edit_diff(name: &str, args: &Value, update: &Value) -> Option<String> {
    if let Some(raw) = update
        .pointer("/rawOutput/diff")
        .or_else(|| update.get("diff"))
        .and_then(Value::as_str)
    {
        if !raw.trim().is_empty() {
            return Some(raw.to_string());
        }
    }
    let path = args
        .get("Path")
        .or_else(|| args.get("TargetFile"))
        .or_else(|| args.get("path"))
        .and_then(Value::as_str)
        .map(short_path)
        .unwrap_or_else(|| "file".to_string());

    let mut diff = String::new();
    match name {
        "edit_file" => {
            diff.push_str(&format!("--- a/{path}\n+++ b/{path}\n"));
            if let Some(edits) = args.get("Edits").and_then(Value::as_array) {
                for (i, e) in edits.iter().take(6).enumerate() {
                    diff.push_str(&format!("@@ hunk {} @@\n", i + 1));
                    if let Some(t) = e.get("Target").and_then(Value::as_str) {
                        append_diff_lines(&mut diff, '-', t, 25);
                    }
                    if let Some(r) = e.get("Replacement").and_then(Value::as_str) {
                        append_diff_lines(&mut diff, '+', r, 25);
                    }
                }
            } else {
                diff.push_str("@@ edit @@\n");
                if let Some(t) = args.get("Target").and_then(Value::as_str) {
                    append_diff_lines(&mut diff, '-', t, 40);
                }
                if let Some(r) = args.get("Replacement").and_then(Value::as_str) {
                    append_diff_lines(&mut diff, '+', r, 40);
                }
            }
        }
        "replace_file_content" | "multi_replace_file_content" => {
            diff.push_str(&format!("--- a/{path}\n+++ b/{path}\n"));
            if let Some(chunks) = args.get("ReplacementChunks").and_then(Value::as_array) {
                for (i, ch) in chunks.iter().take(6).enumerate() {
                    diff.push_str(&format!("@@ chunk {} @@\n", i + 1));
                    if let Some(t) = ch.get("TargetContent").and_then(Value::as_str) {
                        append_diff_lines(&mut diff, '-', t, 25);
                    }
                    if let Some(r) = ch.get("ReplacementContent").and_then(Value::as_str) {
                        append_diff_lines(&mut diff, '+', r, 25);
                    }
                }
            } else {
                diff.push_str("@@ replace @@\n");
                if let Some(t) = args.get("TargetContent").and_then(Value::as_str) {
                    append_diff_lines(&mut diff, '-', t, 40);
                }
                if let Some(r) = args.get("ReplacementContent").and_then(Value::as_str) {
                    append_diff_lines(&mut diff, '+', r, 40);
                }
            }
        }
        "write_file" | "write_to_file" => {
            if let Some(c) = args
                .get("Content")
                .or_else(|| args.get("CodeContent"))
                .and_then(Value::as_str)
            {
                diff.push_str(&format!("+++ b/{path}\n@@ new/overwrite @@\n"));
                append_diff_lines(&mut diff, '+', c, 50);
            }
        }
        _ => {}
    }
    if diff.lines().count() > 2 {
        Some(diff)
    } else {
        None
    }
}

fn extract_tool_error(update: &Value) -> Option<String> {
    update
        .pointer("/error/message")
        .or_else(|| update.pointer("/rawOutput/error/message"))
        .or_else(|| update.pointer("/rawOutput/error"))
        .or_else(|| update.get("error"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Format a human-readable summary line for an ACP `tool_call` update.
pub fn parse_acp_tool_summary(update: &Value) -> String {
    let name = update
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("tool");
    let args = update
        .get("args")
        .or_else(|| update.get("rawInput"))
        .unwrap_or(&Value::Null);
    let title = update.get("title").and_then(Value::as_str).unwrap_or("");

    match name {
        "run_command" => {
            if let Some(cmd) = args
                .get("CommandLine")
                .or_else(|| args.get("command"))
                .and_then(Value::as_str)
            {
                return format!("agy $ {}", truncate_chars(cmd.trim(), 70));
            }
        }
        "read_file" | "view_file" | "view_file_outline" | "view_code_item" => {
            if let Some(path) = args
                .get("Path")
                .or_else(|| args.get("AbsolutePath"))
                .or_else(|| args.get("path"))
                .and_then(Value::as_str)
            {
                return format!("agy: read {}", short_path(path));
            }
        }
        "edit_file" | "write_file" | "replace_file_content" | "write_to_file" => {
            if let Some(path) = args
                .get("Path")
                .or_else(|| args.get("TargetFile"))
                .or_else(|| args.get("path"))
                .and_then(Value::as_str)
            {
                return format!("agy: edit {}", short_path(path));
            }
        }
        "grep_search" | "find_by_name" | "list_dir" => {
            if let Some(q) = args
                .get("Query")
                .or_else(|| args.get("Pattern"))
                .or_else(|| args.get("SearchPath"))
                .or_else(|| args.get("DirectoryPath"))
                .and_then(Value::as_str)
            {
                return format!("agy: {name} {}", truncate_chars(q, 55));
            }
        }
        "search_web" | "web_search" => {
            if let Some(q) = args
                .get("query")
                .or_else(|| args.get("Query"))
                .and_then(Value::as_str)
            {
                return format!("agy: search {}", truncate_chars(q.trim(), 58));
            }
        }
        "read_url_content" => {
            if let Some(u) = args
                .get("Url")
                .or_else(|| args.get("url"))
                .and_then(Value::as_str)
            {
                return format!("agy: read {}", truncate_chars(u.trim(), 58));
            }
        }
        _ => {}
    }

    if !title.trim().is_empty() && title != name {
        format!("agy: {}", truncate_chars(title.trim(), 68))
    } else {
        format!("agy: {}", truncate_chars(name, 60))
    }
}

fn short_path(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| truncate_chars(path, 50))
}

/// Extract structured `ask_question` items from an ACP `tool_call` update.
pub fn parse_acp_ask_question(update: &Value) -> Option<Vec<QuestionItem>> {
    let args = update
        .get("args")
        .or_else(|| update.get("rawInput"))?;
    let arr = args.get("questions")?.as_array()?;
    let mut items = Vec::with_capacity(arr.len());

    for (idx, q) in arr.iter().enumerate() {
        let prompt = q.get("question").and_then(Value::as_str)?.trim().to_string();
        if prompt.is_empty() {
            continue;
        }
        let multi = q
            .get("is_multi_select")
            .or_else(|| q.get("isMultiSelect"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let options = q
            .get("options")
            .and_then(Value::as_array)
            .map(|opts| {
                opts.iter()
                    .filter_map(|o| {
                        if let Some(s) = o.as_str() {
                            Some(QuestionOption {
                                label: s.to_string(),
                                description: String::new(),
                            })
                        } else {
                            let label = o.get("label").or_else(|| o.get("name")).and_then(Value::as_str)?;
                            let desc = o.get("description").and_then(Value::as_str).unwrap_or("");
                            Some(QuestionOption {
                                label: label.to_string(),
                                description: desc.to_string(),
                            })
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();

        items.push(QuestionItem {
            id: format!("q_{idx}"),
            header: format!("Вопрос {}", idx + 1),
            prompt,
            options,
            multi_select: multi,
        });
    }

    if items.is_empty() {
        None
    } else {
        Some(items)
    }
}

/// Build CLI args for `agy acp --stdio`.
pub fn build_agy_acp_args(opts: &RunOptions) -> Vec<String> {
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
pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(((input.len() + 2) / 3) * 4);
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

async fn write_rpc(stdin: &mut ChildStdin, payload: &Value) -> Result<(), String> {
    let mut line = serde_json::to_string(payload).map_err(|e| e.to_string())?;
    line.push('\n');
    stdin
        .write_all(line.as_bytes())
        .await
        .map_err(|e| format!("Ошибка записи в agy acp: {e}"))?;
    stdin
        .flush()
        .await
        .map_err(|e| format!("Ошибка flush в agy acp: {e}"))
}

async fn read_response_for_id(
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
        if let (Some(req_id), Some(method)) = (v.get("id").cloned(), v.get("method").and_then(Value::as_str)) {
            let _ = write_rpc(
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

async fn build_agy_prompt_blocks(prompt: &str, images: &[String]) -> Vec<Value> {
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

pub async fn run_agy_turn(
    opts: RunOptions,
    tx: mpsc::UnboundedSender<BackendEvent>,
    mut cancel_rx: watch::Receiver<bool>,
    mut steer_rx: mpsc::UnboundedReceiver<SteerMessage>,
) {
    if *cancel_rx.borrow() {
        let _ = tx.send(BackendEvent::Error("Остановлено пользователем (Esc)".to_string()));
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
        let _ = tx.send(BackendEvent::Error("Не удалось открыть stdin agy acp".into()));
        return;
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = tx.send(BackendEvent::Error("Не удалось открыть stdout agy acp".into()));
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

    // 1. initialize
    if let Err(e) = write_rpc(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": 1, "clientCapabilities": {} }
        }),
    )
    .await
    {
        let _ = tx.send(BackendEvent::Error(e));
        return;
    }
    match read_response_for_id(&mut lines, &mut stdin, 1, &tx, &mut cancel_rx).await {
        Ok(resp) if resp.get("error").is_some() => {
            let msg = resp
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("Ошибка initialize agy acp");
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

    // 2. session/resume -> session/load -> session/new
    let mut next_id: i64 = 2;
    let mut active_sid: Option<String> = None;

    if let Some(ref existing_sid) = opts.session_id {
        let trimmed_sid = existing_sid.trim();
        if !trimmed_sid.is_empty() {
            for method in ["session/resume", "session/load"] {
                let req_id = next_id;
                next_id += 1;
                if write_rpc(
                    &mut stdin,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "method": method,
                        "params": { "sessionId": trimmed_sid, "cwd": opts.workspace, "mcpServers": [] }
                    }),
                )
                .await
                .is_err()
                {
                    break;
                }
                if let Ok(resp) =
                    read_response_for_id(&mut lines, &mut stdin, req_id, &tx, &mut cancel_rx).await
                {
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
    }

    if active_sid.is_none() {
        let req_id = next_id;
        next_id += 1;
        if let Err(e) = write_rpc(
            &mut stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "session/new",
                "params": { "cwd": opts.workspace, "mcpServers": [] }
            }),
        )
        .await
        {
            let _ = tx.send(BackendEvent::Error(e));
            return;
        }
        match read_response_for_id(&mut lines, &mut stdin, req_id, &tx, &mut cancel_rx).await {
            Ok(resp) if resp.get("error").is_some() => {
                let msg = resp
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("Ошибка создания сессии agy acp");
                let _ = tx.send(BackendEvent::Error(msg.to_string()));
                return;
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
                return;
            }
        }
    }

    let Some(sid) = active_sid else {
        let _ = tx.send(BackendEvent::Error("agy acp не вернул sessionId".into()));
        return;
    };
    let _ = tx.send(BackendEvent::SessionId(AgentKind::Gemini, sid.clone()));

    // 3. session/set_mode
    let mode_id = next_id;
    next_id += 1;
    let _ = write_rpc(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": mode_id,
            "method": "session/set_mode",
            "params": { "sessionId": sid, "modeId": opts.safety.agy_mode_flag() }
        }),
    )
    .await;
    let _ = read_response_for_id(&mut lines, &mut stdin, mode_id, &tx, &mut cancel_rx).await;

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
        let _ = write_rpc(
            &mut stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": m_id,
                "method": "session/set_config_option",
                "params": { "sessionId": sid, "configId": "model", "value": acp_model }
            }),
        )
        .await;
        let _ = read_response_for_id(&mut lines, &mut stdin, m_id, &tx, &mut cancel_rx).await;
    } else {
        let (base_model, suffix_eff) = split_agy_model_effort(&opts.model);
        if !base_model.trim().is_empty() {
            let m_id = next_id;
            next_id += 1;
            let _ = write_rpc(
                &mut stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "id": m_id,
                    "method": "session/set_config_option",
                    "params": { "sessionId": sid, "configId": "model", "value": base_model }
                }),
            )
            .await;
            let _ = read_response_for_id(&mut lines, &mut stdin, m_id, &tx, &mut cancel_rx).await;
        }
        let effective_effort = suffix_eff
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| opts.effort.clone());
        if !effective_effort.trim().is_empty() {
            let e_id = next_id;
            next_id += 1;
            let _ = write_rpc(
                &mut stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "id": e_id,
                    "method": "session/set_config_option",
                    "params": { "sessionId": sid, "configId": "thought_level", "value": effective_effort }
                }),
            )
            .await;
            let _ = read_response_for_id(&mut lines, &mut stdin, e_id, &tx, &mut cancel_rx).await;
        }
    }

    // 5. Build prompt blocks (images + text) and send session/prompt
    let prompt_blocks = build_agy_prompt_blocks(&opts.prompt, &opts.images).await;

    let mut prompt_id = next_id;
    next_id += 1;
    if let Err(e) = write_rpc(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": prompt_id,
            "method": "session/prompt",
            "params": { "sessionId": sid, "prompt": prompt_blocks }
        }),
    )
    .await
    {
        let _ = tx.send(BackendEvent::Error(e));
        return;
    }
    let _ = tx.send(BackendEvent::PromptSent);

    // 6. Stream session updates + interactive permission RPCs + Send Immediately steering
    let mut state = AgyAcpState::default();
    let mut prompt_finished = false;
    let mut steer_open = true;

    loop {
        if *cancel_rx.borrow() {
            let _ = write_rpc(
                &mut stdin,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "session/cancel",
                    "params": { "sessionId": sid }
                }),
            )
            .await;
            let _ = child.kill().await;
            let _ = tx.send(BackendEvent::Error("Остановлено пользователем (Esc)".to_string()));
            return;
        }

        let line = tokio::select! {
            changed = cancel_rx.changed() => {
                if changed.is_ok() && *cancel_rx.borrow() {
                    let _ = write_rpc(
                        &mut stdin,
                        &json!({
                            "jsonrpc": "2.0",
                            "method": "session/cancel",
                            "params": { "sessionId": sid }
                        }),
                    )
                    .await;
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
                            match tokio::time::timeout(rem, lines.next_line()).await {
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
        if let (Some(req_id), Some(method)) =
            (v.get("id").cloned(), v.get("method").and_then(Value::as_str))
        {
            if method == "session/request_permission" {
                let params = v.get("params").unwrap_or(&Value::Null);
                let tool_call = params.get("toolCall").unwrap_or(&Value::Null);
                let title = tool_call
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("tool")
                    .to_string();
                let detail = parse_acp_tool_summary(tool_call);
                let mut options: Vec<PermissionOption> = params
                    .get("options")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|o| {
                                let id = o.get("optionId").and_then(Value::as_str)?;
                                let label = o.get("name").and_then(Value::as_str).unwrap_or(id);
                                let kind = o.get("kind").and_then(Value::as_str).unwrap_or("");
                                Some(PermissionOption {
                                    id: id.to_string(),
                                    label: label.to_string(),
                                    is_allow: kind.starts_with("allow")
                                        || id.eq_ignore_ascii_case("allow"),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if options.is_empty() {
                    options.push(PermissionOption {
                        id: "allow".into(),
                        label: "Allow".into(),
                        is_allow: true,
                    });
                    options.push(PermissionOption {
                        id: "deny".into(),
                        label: "Deny".into(),
                        is_allow: false,
                    });
                }

                let (resp_tx, mut resp_rx) = oneshot::channel();
                let _ = tx.send(BackendEvent::RequestPermission(PermissionRequest {
                    agent: AgentKind::Gemini,
                    title,
                    detail,
                    options,
                    responder: resp_tx,
                }));

                let decision = tokio::select! {
                    r = &mut resp_rx => r.ok().flatten(),
                    changed = cancel_rx.changed() => {
                        if changed.is_ok() && *cancel_rx.borrow() {
                            let _ = write_rpc(
                                &mut stdin,
                                &json!({
                                    "jsonrpc": "2.0",
                                    "id": req_id,
                                    "result": { "outcome": { "outcome": "cancelled" } }
                                }),
                            )
                            .await;
                            let _ = child.kill().await;
                            let _ = tx.send(BackendEvent::Error("Остановлено пользователем (Esc)".to_string()));
                            return;
                        }
                        resp_rx.await.ok().flatten()
                    }
                };

                let rpc_resp = match decision {
                    Some(option_id) => json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "result": { "outcome": { "outcome": "selected", "optionId": option_id } }
                    }),
                    None => json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "result": { "outcome": { "outcome": "cancelled" } }
                    }),
                };
                if let Err(e) = write_rpc(&mut stdin, &rpc_resp).await {
                    let _ = tx.send(BackendEvent::Error(e));
                    break;
                }
            } else {
                let _ = write_rpc(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_base64_encode() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn test_build_agy_acp_args_safety_and_add_dir() {
        let base = RunOptions {
            bin_path: "agy".into(),
            workspace: "/tmp".into(),
            model: "gemini-4-neon-high".into(),
            effort: "high".into(),
            safety: SafetyMode::Safe,
            session_id: None,
            prompt: "Привет".into(),
            images: vec!["/home/user/pics/shot.png".into()],
            agy_orch_planner: None,
            agy_orch_executor: None,
        };
        let safe_args = build_agy_acp_args(&base);
        assert_eq!(&safe_args[..2], &["acp", "--stdio"]);
        assert!(safe_args.contains(&"--sandbox".to_string()));
        assert!(safe_args.contains(&"--add-dir".to_string()));
        assert!(safe_args.contains(&"/home/user/pics".to_string()));

        let auto_args = build_agy_acp_args(&RunOptions {
            safety: SafetyMode::Auto,
            ..base
        });
        assert!(auto_args.contains(&"--dangerously-skip-permissions".to_string()));
        assert!(!auto_args.contains(&"--sandbox".to_string()));
    }

    #[test]
    fn test_acp_tool_summary_dedup_and_ask_question() {
        let mut st = AgyAcpState::default();

        let p1 = json!({
            "update": {
                "sessionUpdate": "tool_call",
                "toolCallId": "c1",
                "name": "run_command",
                "args": { "CommandLine": "wc -l src/*.rs" },
                "status": "in_progress"
            }
        });
        let p2 = json!({
            "update": {
                "sessionUpdate": "tool_call_update",
                "toolCallId": "c1",
                "name": "run_command",
                "args": { "CommandLine": "wc -l src/*.rs" },
                "status": "completed"
            }
        });
        let evs1 = st.process_session_update(&p1);
        assert_eq!(evs1.len(), 1);
        assert!(matches!(
            &evs1[0],
            BackendEvent::ToolUpdate(u)
                if u.call_id == "c1"
                    && u.status == ToolStatus::Running
                    && u.category == ToolCategory::Command
                    && u.summary == "agy $ wc -l src/*.rs"
        ));

        let evs2 = st.process_session_update(&p2);
        assert_eq!(evs2.len(), 1);
        assert!(matches!(
            &evs2[0],
            BackendEvent::ToolUpdate(u)
                if u.call_id == "c1" && u.status == ToolStatus::Success
        ));
        assert!(st.process_session_update(&p2).is_empty());

        let plan = json!({
            "update": {
                "sessionUpdate": "plan",
                "entries": [
                    { "content": "Прочитать код", "status": "completed" },
                    { "content": "Собрать релиз", "status": "in_progress" }
                ]
            }
        });
        let evs_plan = st.process_session_update(&plan);
        assert!(matches!(
            &evs_plan[0],
            BackendEvent::TasksUpdated(steps)
                if steps.len() == 2
                    && steps[0].status == TaskStatus::Done
                    && steps[1].status == TaskStatus::InProgress
        ));

        let q = json!({
            "update": {
                "sessionUpdate": "tool_call",
                "toolCallId": "c2",
                "name": "ask_question",
                "args": {
                    "questions": [{
                        "question": "Какую тему?",
                        "options": ["Светлая", "Тёмная"],
                        "is_multi_select": false
                    }]
                }
            }
        });
        let evs_q = st.process_session_update(&q);
        assert!(evs_q.is_empty());
        let parsed = st.pending_questions.as_ref().unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].options.len(), 2);
        assert_eq!(parsed[0].options[0].label, "Светлая");

        let chunk = json!({
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": "Готово" }
            }
        });
        let evs_c = st.process_session_update(&chunk);
        assert!(matches!(&evs_c[0], BackendEvent::TextDelta(t) if t == "Готово"));
    }
}
