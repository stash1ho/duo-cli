use crate::store::native::file_mtime_utc;
use crate::types::{AgentKind, ChatMessage, MessageRole};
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
                if v.pointer("/payload/type").and_then(|s| s.as_str()) != Some("message") {
                    continue;
                }
                let role_str = v
                    .pointer("/payload/role")
                    .and_then(|s| s.as_str())
                    .unwrap_or("");
                if !matches!(role_str, "user" | "assistant") {
                    continue;
                }
                let Some(arr) = v.pointer("/payload/content").and_then(|x| x.as_array()) else {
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
    msgs
}
