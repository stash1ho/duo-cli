use crate::store::native::file_mtime_utc;
use crate::types::{truncate_chars, AgentKind, ChatMessage, MessageRole, ToolCategory, ToolStatus};
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

pub(in crate::store) fn native_codex_mtime(session_id: &str) -> Option<DateTime<Utc>> {
    let root = dirs::home_dir()?.join(".codex/sessions");
    find_codex_rollout(&root, session_id).and_then(|p| file_mtime_utc(&p))
}
/// Load message history from a native Codex session rollout file.
pub(crate) fn load_native_codex_messages(session_id: &str) -> Vec<ChatMessage> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let root = home.join(".codex/sessions");
    let Some(path) = find_codex_rollout(&root, session_id) else {
        return Vec::new();
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    parse_codex_rollout_messages(&raw)
}

fn find_codex_rollout(dir: &Path, session_id: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if let Some(found) = find_codex_rollout(&p, session_id) {
                return Some(found);
            }
        } else if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
            if name.contains(session_id) && name.ends_with(".jsonl") {
                return Some(p);
            }
        }
    }
    None
}

fn is_codex_system_injected(text: &str) -> bool {
    let t = text.trim_start();
    t.starts_with("<environment_context>")
        || t.starts_with("<permissions instructions>")
        || t.starts_with("<INSTRUCTIONS>")
        || t.starts_with("# AGENTS.md instructions")
        || t.starts_with("<collaboration_mode>")
        || t.starts_with("<turn_aborted>")
}

fn push_dedup_message(
    msgs: &mut Vec<ChatMessage>,
    ts: DateTime<Utc>,
    role: MessageRole,
    content: String,
) {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return;
    }
    if let Some(last) = msgs.last() {
        if last.role == role && last.content == trimmed {
            return;
        }
    }
    let mut m = ChatMessage::basic(role, trimmed.to_string());
    m.timestamp = ts;
    msgs.push(m);
}

pub(in crate::store) fn parse_codex_rollout_messages(raw: &str) -> Vec<ChatMessage> {
    let mut msgs = Vec::new();
    for line in raw.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let ts = v
            .get("timestamp")
            .and_then(|s| s.as_str())
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&Utc))
            .unwrap_or_else(Utc::now);
        let top = v.get("type").and_then(|s| s.as_str()).unwrap_or("");
        match top {
            "event_msg" => {
                let pt = v
                    .pointer("/payload/type")
                    .and_then(|s| s.as_str())
                    .unwrap_or("");
                match pt {
                    "user_message" => {
                        if let Some(text) = v.pointer("/payload/message").and_then(|s| s.as_str()) {
                            if !is_codex_system_injected(text) {
                                push_dedup_message(
                                    &mut msgs,
                                    ts,
                                    MessageRole::User,
                                    text.to_string(),
                                );
                            }
                        }
                    }
                    "agent_message" => {
                        if let Some(text) = v.pointer("/payload/message").and_then(|s| s.as_str()) {
                            push_dedup_message(
                                &mut msgs,
                                ts,
                                MessageRole::Assistant(AgentKind::Gpt),
                                text.to_string(),
                            );
                        }
                    }
                    _ => {}
                }
            }
            "response_item" => {
                let ptype = v
                    .pointer("/payload/type")
                    .and_then(|s| s.as_str())
                    .unwrap_or("");
                match ptype {
                    "function_call" | "custom_tool_call" | "local_shell_call"
                    | "web_search_call" => {
                        let call_id = v
                            .pointer("/payload/call_id")
                            .or_else(|| v.pointer("/payload/id"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let (cat, summary, tool_name, command) = match ptype {
                            "web_search_call" => {
                                let q = v
                                    .pointer("/payload/action/query")
                                    .or_else(|| v.pointer("/payload/query"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("search");
                                (
                                    ToolCategory::Explore,
                                    format!("codex search: {}", truncate_chars(q, 55)),
                                    Some("web_search".to_string()),
                                    None,
                                )
                            }
                            "local_shell_call" => {
                                let cmd = v
                                    .pointer("/payload/action/command")
                                    .and_then(Value::as_array)
                                    .map(|a| {
                                        a.iter()
                                            .filter_map(Value::as_str)
                                            .collect::<Vec<_>>()
                                            .join(" ")
                                    })
                                    .unwrap_or_else(|| "shell".to_string());
                                (
                                    ToolCategory::Command,
                                    format!("codex $ {}", truncate_chars(&cmd, 70)),
                                    Some("command".to_string()),
                                    Some(truncate_chars(&cmd, 240)),
                                )
                            }
                            _ => {
                                let name = v
                                    .pointer("/payload/name")
                                    .and_then(Value::as_str)
                                    .unwrap_or("tool");
                                let args = v
                                    .pointer("/payload/arguments")
                                    .or_else(|| v.pointer("/payload/input"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("");
                                let cmd_like = name.contains("shell")
                                    || name.contains("exec")
                                    || name.contains("command");
                                let cat = if cmd_like {
                                    ToolCategory::Command
                                } else if name.contains("patch")
                                    || name.contains("edit")
                                    || name.contains("write")
                                {
                                    ToolCategory::Edit
                                } else if name.contains("read")
                                    || name.contains("search")
                                    || name.contains("grep")
                                {
                                    ToolCategory::Explore
                                } else {
                                    ToolCategory::Other
                                };
                                let sum = if !args.is_empty() && cmd_like {
                                    format!("codex $ {}", truncate_chars(args, 70))
                                } else {
                                    format!("codex: {}", truncate_chars(name, 55))
                                };
                                (
                                    cat,
                                    sum,
                                    Some(name.to_string()),
                                    cmd_like.then(|| truncate_chars(args, 240)),
                                )
                            }
                        };
                        let mut m = ChatMessage::basic(MessageRole::Tool(AgentKind::Gpt), summary);
                        m.timestamp = ts;
                        m.tool_call_id = (!call_id.is_empty()).then_some(call_id);
                        m.tool_status = Some(ToolStatus::Success);
                        m.tool_category = Some(cat);
                        m.tool_name = tool_name;
                        m.tool_command = command;
                        msgs.push(m);
                    }
                    "function_call_output" | "custom_tool_call_output" => {
                        let call_id = v
                            .pointer("/payload/call_id")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let out = v
                            .pointer("/payload/output")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .unwrap_or("");
                        if !call_id.is_empty() {
                            if let Some(m) = msgs.iter_mut().rev().find(|m| {
                                matches!(m.role, MessageRole::Tool(AgentKind::Gpt))
                                    && m.tool_call_id.as_deref() == Some(call_id)
                            }) {
                                if !out.is_empty() {
                                    m.tool_output = Some(truncate_chars(out, 1500));
                                }
                                let lower = out.to_ascii_lowercase();
                                if lower.contains("exit code: 1")
                                    || lower.contains("failed")
                                    || lower.starts_with("error:")
                                {
                                    m.tool_status = Some(ToolStatus::Error);
                                    m.tool_error = Some(truncate_chars(out, 400));
                                }
                            }
                        }
                    }
                    "message" => {
                        let role_str = v
                            .pointer("/payload/role")
                            .and_then(|s| s.as_str())
                            .unwrap_or("");
                        if !matches!(role_str, "user" | "assistant") {
                            continue;
                        }
                        let Some(arr) = v.pointer("/payload/content").and_then(|x| x.as_array())
                        else {
                            continue;
                        };
                        let joined: String = arr
                            .iter()
                            .filter_map(|c| c.get("text").and_then(|t| t.as_str()))
                            .filter(|s| !s.trim().is_empty())
                            .collect::<Vec<_>>()
                            .join("\n");
                        if joined.trim().is_empty() {
                            continue;
                        }
                        if role_str == "user" {
                            if !is_codex_system_injected(&joined) {
                                push_dedup_message(&mut msgs, ts, MessageRole::User, joined);
                            }
                        } else {
                            push_dedup_message(
                                &mut msgs,
                                ts,
                                MessageRole::Assistant(AgentKind::Gpt),
                                joined,
                            );
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    msgs
}
