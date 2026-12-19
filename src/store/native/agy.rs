use crate::store::native::file_mtime_utc;
use crate::types::{AgentKind, ChatListEntry, ChatMessage, MessageRole, ThreadKind};
use chrono::TimeZone;
use chrono::{DateTime, Local, Utc};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;

fn agy_transcript_path(conv_id: &str) -> Option<PathBuf> {
    let logs = dirs::home_dir()?
        .join(".gemini/antigravity-cli/brain")
        .join(conv_id)
        .join(".system_generated/logs");
    let full = logs.join("transcript_full.jsonl");
    if full.is_file() {
        return Some(full);
    }
    let compact = logs.join("transcript.jsonl");
    if compact.is_file() {
        return Some(compact);
    }
    None
}

pub(in crate::store) fn native_agy_mtime(conv_id: &str) -> Option<DateTime<Utc>> {
    agy_transcript_path(conv_id).and_then(|p| file_mtime_utc(&p))
}

pub(in crate::store) fn parse_agy_conversations_table(raw: &str) -> Vec<ChatListEntry> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        // UUID lines start with 36-char hyphenated hex ID
        let Some(first_tok) = trimmed.split_whitespace().next() else {
            continue;
        };
        if uuid::Uuid::parse_str(first_tok).is_err() {
            continue;
        }
        // Format: <UUID>  <SIZE> <UNIT>  <YYYY-MM-DD HH:MM>  <STATUS>  <TITLE...>
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() < 7 {
            continue;
        }
        let id = parts[0].to_string();
        let date_str = format!("{} {}", parts[3], parts[4]);
        let sort_ts = chrono::NaiveDateTime::parse_from_str(&date_str, "%Y-%m-%d %H:%M")
            .map(|ndt| {
                Local
                    .from_local_datetime(&ndt)
                    .earliest()
                    .or_else(|| Local.from_local_datetime(&ndt).latest())
                    .map(|dt| dt.timestamp())
                    .unwrap_or_else(|| ndt.and_utc().timestamp())
            })
            .unwrap_or(0);
        let title = parts[6..].join(" ");
        out.push(ChatListEntry {
            id: id.clone(),
            title,
            updated_at: date_str,
            sort_ts,
            kind: ThreadKind::Agy,
            agy_id: Some(id),
            codex_id: None,
            duo_thread_id: None,
            workspaces: Vec::new(),
            pinned: false,
        });
    }
    out
}

/// Strip `<USER_REQUEST>...</USER_REQUEST>` wrapper from AGY transcript inputs.
pub(in crate::store) fn clean_user_request_tags(raw: &str) -> String {
    if let Some(start) = raw.find("<USER_REQUEST>") {
        let after = &raw[start + "<USER_REQUEST>".len()..];
        if let Some(end) = after.find("</USER_REQUEST>") {
            return after[..end].trim().to_string();
        }
        return after.trim().to_string();
    }
    raw.trim().to_string()
}

/// Load message history from a native AGY conversation transcript (full log preferred).
pub(crate) fn load_native_agy_messages(conv_id: &str) -> Vec<ChatMessage> {
    let Some(path) = agy_transcript_path(conv_id) else {
        return Vec::new();
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    parse_agy_transcript_jsonl(&raw)
}

pub(in crate::store) fn parse_agy_transcript_jsonl(raw: &str) -> Vec<ChatMessage> {
    let mut msgs = Vec::new();
    for line in raw.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let kind = v.get("type").and_then(|s| s.as_str()).unwrap_or("");
        let ts = v
            .get("created_at")
            .and_then(|s| s.as_str())
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&Utc))
            .unwrap_or_else(Utc::now);
        match kind {
            "USER_INPUT" => {
                if let Some(content) = v.get("content").and_then(|s| s.as_str()) {
                    let cleaned = clean_user_request_tags(content);
                    if !cleaned.is_empty() {
                        let mut m = ChatMessage::basic(MessageRole::User, cleaned);
                        m.timestamp = ts;
                        msgs.push(m);
                    }
                }
            }
            "PLANNER_RESPONSE" => {
                let text = v
                    .get("response")
                    .or_else(|| v.get("content"))
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .trim();
                if !text.is_empty() {
                    let model = v
                        .get("model")
                        .and_then(|s| s.as_str())
                        .map(|s| s.to_string());
                    let mut m = ChatMessage::basic(
                        MessageRole::Assistant(AgentKind::Gemini),
                        text.to_string(),
                    );
                    m.timestamp = ts;
                    m.model = model;
                    msgs.push(m);
                }
            }
            _ => {}
        }
    }
    msgs
}
