use crate::backend::agy::parsing::{parse_acp_ask_question, parse_acp_plan_steps};
use crate::backend::agy::tools::{
    classify_acp_tool, extract_acp_edit_diff, extract_acp_tool_details, extract_tool_error,
    parse_acp_tool_summary,
};
use crate::types::{
    truncate_chars, BackendEvent, QuestionItem, ToolCallUpdate, ToolCategory, ToolStatus,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

/// Incremental state while parsing `agy acp --stdio` JSON-RPC notifications.
#[derive(Default)]
pub(super) struct AgyAcpState {
    pub(super) accumulated: String,
    tool_states: HashMap<String, (ToolStatus, String)>,
    seen_tool_errors: HashSet<String>,
    pub(super) pending_questions: Option<Vec<QuestionItem>>,
    pub(super) last_tool_error: Option<String>,
    thought_started: Option<Instant>,
    thought_snippet: String,
}

impl AgyAcpState {
    pub(super) fn process_session_update(&mut self, params: &Value) -> Vec<BackendEvent> {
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
                if !text.trim().is_empty() {
                    let start = *self.thought_started.get_or_insert_with(Instant::now);
                    if self.thought_snippet.chars().count() < 100 {
                        let clean = text.replace(['\n', '\r'], " ");
                        self.thought_snippet.push_str(&clean);
                    }
                    let secs = start.elapsed().as_secs();
                    let dur = crate::format::format_duration_secs(secs);
                    let snip = truncate_chars(self.thought_snippet.trim(), 68);
                    if !snip.is_empty() {
                        events.push(BackendEvent::ToolUpdate(ToolCallUpdate {
                            call_id: "agy-thought".to_string(),
                            category: ToolCategory::Thought,
                            status: ToolStatus::Thought,
                            summary: format!("Thought for {dur} ({snip})"),
                            target: None,
                            diff: None,
                            tool_name: None,
                            command: None,
                            files: Vec::new(),
                            output: None,
                            error: None,
                        }));
                    }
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
                let name = update.get("name").and_then(Value::as_str).unwrap_or("tool");
                let status_str = update.get("status").and_then(Value::as_str).unwrap_or("");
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
                    "cancelled" | "canceled" => ToolStatus::Cancelled,
                    "failed" | "error" => ToolStatus::Error,
                    _ => ToolStatus::Running,
                };

                let (category, target) = classify_acp_tool(name, args);
                let mut summary = parse_acp_tool_summary(update);
                let mut error_detail = None;

                if mapped_status == ToolStatus::Error {
                    if let Some(err_msg) = extract_tool_error(update) {
                        self.last_tool_error = Some(err_msg.clone());
                        error_detail = Some(truncate_chars(&err_msg, 400));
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
                    kind == "tool_call"
                        || matches!(mapped_status, ToolStatus::Error | ToolStatus::Cancelled)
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
                    let (command, files, output) = extract_acp_tool_details(name, args, update);
                    events.push(BackendEvent::ToolUpdate(ToolCallUpdate {
                        call_id: tool_id,
                        category,
                        status: mapped_status,
                        summary,
                        target,
                        diff,
                        tool_name: Some(name.to_string()),
                        command,
                        files,
                        output,
                        error: error_detail,
                    }));
                }
            }
            _ => {}
        }

        events
    }
}
