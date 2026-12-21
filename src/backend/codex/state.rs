use crate::backend::codex::parsing::parse_codex_plan_steps;
use crate::backend::codex::tools::{
    codex_tool_descriptor, extract_codex_file_diff, extract_codex_tool_details, thought_update,
};
use crate::types::{BackendEvent, ToolCallUpdate, ToolCategory, ToolStatus};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Incremental state while parsing `codex app-server --stdio` notifications.
#[derive(Default)]
pub(super) struct CodexAppState {
    pub(super) turn_id: Option<String>,
    pub(super) thoughts: HashMap<String, String>,
    pub(super) accumulated: String,
    active_agent_item_id: Option<String>,
    item_texts: HashMap<String, String>,
    completed_messages: HashSet<String>,
    seen_tools: HashSet<String>,
    pub(super) last_usage: Option<(u64, u64, u64)>,
}

impl CodexAppState {
    pub(super) fn record_turn(&mut self, params: &Value) {
        if let Some(id) = params
            .pointer("/turn/id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        {
            self.turn_id.get_or_insert_with(|| id.to_owned());
        }
    }

    pub(super) fn steer_applied(&mut self) -> [BackendEvent; 2] {
        // Keep per-item prefixes to deduplicate late item/completed notifications.
        self.accumulated.clear();
        self.active_agent_item_id = None;
        [
            BackendEvent::SteerApplied("GPT: запрос внедрён в текущий ход (turn/steer)".into()),
            BackendEvent::PromptSent,
        ]
    }

    pub(super) fn finish(&mut self, params: &Value) -> BackendEvent {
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
        } else if self.accumulated.trim().is_empty() && !self.seen_tools.is_empty() {
            BackendEvent::Done {
                final_text: String::new(),
            }
        } else if self.accumulated.trim().is_empty() {
            BackendEvent::Error("codex завершил ход без текстового ответа".into())
        } else {
            BackendEvent::Done {
                final_text: std::mem::take(&mut self.accumulated),
            }
        }
    }

    pub(super) fn process_notification(
        &mut self,
        method: &str,
        params: &Value,
    ) -> Vec<BackendEvent> {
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
                        if let Some(item_id) = params
                            .get("itemId")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                        {
                            if self.active_agent_item_id.as_deref() != Some(item_id) {
                                self.active_agent_item_id = Some(item_id.to_string());
                                events.push(BackendEvent::TextItemBoundary(item_id.to_string()));
                            }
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
                    let iid = item
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if let Some((category, summary, target)) = codex_tool_descriptor(item) {
                        if iid.is_empty() || self.seen_tools.insert(iid.clone()) {
                            let diff = if category == ToolCategory::Edit {
                                extract_codex_file_diff(item)
                            } else {
                                None
                            };
                            let details = extract_codex_tool_details(item, false);
                            events.push(BackendEvent::ToolUpdate(ToolCallUpdate {
                                call_id: iid,
                                category,
                                status: ToolStatus::Running,
                                summary,
                                target,
                                diff,
                                tool_name: details.tool_name,
                                command: details.command,
                                files: details.files,
                                output: details.output,
                                error: details.error,
                            }));
                        }
                    }
                }
            }
            "item/completed" => {
                if let Some(item) = params.get("item") {
                    let itype = item.get("type").and_then(Value::as_str).unwrap_or("");
                    let iid = item
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    match itype {
                        "agentMessage" => {
                            if !iid.is_empty() && !self.completed_messages.insert(iid.clone()) {
                                return events;
                            }
                            if let Some(text) = item.get("text").and_then(Value::as_str) {
                                let prev =
                                    self.item_texts.get(&iid).map(String::as_str).unwrap_or("");
                                if let Some(rest) = text.strip_prefix(prev) {
                                    if !rest.is_empty() {
                                        if !iid.is_empty()
                                            && self.active_agent_item_id.as_deref()
                                                != Some(iid.as_str())
                                        {
                                            self.active_agent_item_id = Some(iid.clone());
                                            events.push(BackendEvent::TextItemBoundary(iid));
                                        }
                                        if !self.accumulated.is_empty() && prev.is_empty() {
                                            self.accumulated.push_str("\n\n");
                                        }
                                        self.accumulated.push_str(rest);
                                        events.push(BackendEvent::TextDelta(rest.to_string()));
                                    }
                                } else if prev.is_empty() && !text.is_empty() {
                                    if !iid.is_empty()
                                        && self.active_agent_item_id.as_deref()
                                            != Some(iid.as_str())
                                    {
                                        self.active_agent_item_id = Some(iid.clone());
                                        events.push(BackendEvent::TextItemBoundary(iid));
                                    }
                                    if !self.accumulated.is_empty() {
                                        self.accumulated.push_str("\n\n");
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
                                let st_str =
                                    item.get("status").and_then(Value::as_str).unwrap_or("");
                                let bad_exit = item
                                    .get("exitCode")
                                    .and_then(Value::as_i64)
                                    .is_some_and(|c| c != 0);
                                let cancelled = st_str.eq_ignore_ascii_case("cancelled")
                                    || st_str.eq_ignore_ascii_case("canceled")
                                    || st_str.eq_ignore_ascii_case("interrupted");
                                let failed = st_str.eq_ignore_ascii_case("failed")
                                    || st_str.eq_ignore_ascii_case("declined")
                                    || st_str.eq_ignore_ascii_case("error")
                                    || bad_exit;
                                let status = if cancelled {
                                    ToolStatus::Cancelled
                                } else if failed {
                                    ToolStatus::Error
                                } else {
                                    ToolStatus::Success
                                };
                                let diff = if category == ToolCategory::Edit {
                                    extract_codex_file_diff(item)
                                } else {
                                    None
                                };
                                let details = extract_codex_tool_details(item, failed);
                                if !iid.is_empty() {
                                    self.seen_tools.insert(iid.clone());
                                }
                                events.push(BackendEvent::ToolUpdate(ToolCallUpdate {
                                    call_id: iid,
                                    category,
                                    status,
                                    summary,
                                    target,
                                    diff,
                                    tool_name: details.tool_name,
                                    command: details.command,
                                    files: details.files,
                                    output: details.output,
                                    error: details.error,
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
                    let out = last
                        .get("outputTokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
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
