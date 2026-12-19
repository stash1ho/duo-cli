use crate::types::{
    AgentKind, ChatListEntry, ChatMessage, DuoThread, MessageRole, ModelOption, ThreadKind,
};
use chrono::{DateTime, Local, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use tokio::process::Command;

fn file_mtime_utc(path: &Path) -> Option<DateTime<Utc>> {
    fs::metadata(path)
        .ok()?
        .modified()
        .ok()
        .map(DateTime::<Utc>::from)
}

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

fn native_agy_mtime(conv_id: &str) -> Option<DateTime<Utc>> {
    agy_transcript_path(conv_id).and_then(|p| file_mtime_utc(&p))
}

fn native_codex_mtime(session_id: &str) -> Option<DateTime<Utc>> {
    let root = dirs::home_dir()?.join(".codex/sessions");
    find_codex_rollout(&root, session_id).and_then(|p| file_mtime_utc(&p))
}

fn format_ts_local(ts_secs: i64, fallback: DateTime<Utc>) -> String {
    DateTime::<Utc>::from_timestamp(ts_secs, 0)
        .unwrap_or(fallback)
        .with_timezone(&Local)
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

pub fn threads_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("duo")
        .join("threads")
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InputHistory {
    pub prompt: Vec<String>,
    pub bash: Vec<String>,
}

pub fn history_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("duo")
        .join("history.json")
}

fn trim_history_tail(mut items: Vec<String>, max_len: usize) -> Vec<String> {
    if items.len() > max_len {
        let drop = items.len() - max_len;
        items.drain(0..drop);
    }
    items
}

pub fn load_input_history_from(path: &Path) -> InputHistory {
    let Ok(raw) = fs::read_to_string(path) else {
        return InputHistory::default();
    };
    let Ok(mut parsed) = serde_json::from_str::<InputHistory>(&raw) else {
        return InputHistory::default();
    };
    parsed.prompt = trim_history_tail(parsed.prompt, 200);
    parsed.bash = trim_history_tail(parsed.bash, 200);
    parsed
}

pub fn load_input_history() -> InputHistory {
    load_input_history_from(&history_path())
}

pub fn save_input_history_to(
    path: &Path,
    prompt: &[String],
    bash: &[String],
) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let payload = InputHistory {
        prompt: trim_history_tail(prompt.to_vec(), 200),
        bash: trim_history_tail(bash.to_vec(), 200),
    };
    let body = serde_json::to_string(&payload)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, body)?;
    fs::rename(&tmp, path)
}

pub fn save_input_history(prompt: &[String], bash: &[String]) {
    let _ = save_input_history_to(&history_path(), prompt, bash);
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatMetaStore {
    pub pinned: HashSet<String>,
    pub custom_titles: HashMap<String, String>,
    pub hidden: HashSet<String>,
}

pub fn chat_meta_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("duo")
        .join("chat_meta.json")
}

pub fn load_chat_meta_from(path: &Path) -> ChatMetaStore {
    let Ok(raw) = fs::read_to_string(path) else {
        return ChatMetaStore::default();
    };
    serde_json::from_str::<ChatMetaStore>(&raw).unwrap_or_default()
}

pub fn load_chat_meta() -> ChatMetaStore {
    load_chat_meta_from(&chat_meta_path())
}

pub fn save_chat_meta_to(path: &Path, meta: &ChatMetaStore) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = serde_json::to_string_pretty(meta)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, body)?;
    fs::rename(&tmp, path)
}

pub fn save_chat_meta(meta: &ChatMetaStore) -> std::io::Result<()> {
    save_chat_meta_to(&chat_meta_path(), meta)
}

pub fn chat_entry_key(entry: &ChatListEntry) -> String {
    if let Some(ref did) = entry.duo_thread_id {
        format!("duo:{did}")
    } else if let Some(ref aid) = entry.agy_id {
        format!("agy:{aid}")
    } else if let Some(ref cid) = entry.codex_id {
        format!("codex:{cid}")
    } else {
        entry.id.clone()
    }
}

pub fn delete_duo_thread(thread_id: &str) -> std::io::Result<()> {
    let path = threads_dir().join(format!("{thread_id}.json"));
    if path.exists() {
        fs::remove_file(path)?;
    }
    Ok(())
}

pub fn export_thread_to_markdown(thread: &DuoThread) -> String {
    let mut out = String::new();
    let created = thread.created_at.with_timezone(&Local).format("%Y-%m-%d %H:%M");
    out.push_str(&format!("# {}\n\n", thread.title));
    out.push_str(&format!(
        "- Папка: `{}`\n- Создан: {}\n\n---\n\n",
        thread.workspace, created
    ));

    for msg in &thread.messages {
        let ts = msg.timestamp.with_timezone(&Local).format("%H:%M:%S");
        match &msg.role {
            MessageRole::User => {
                out.push_str(&format!("## Вы ({ts})\n\n{}\n\n", msg.content.trim_end()));
            }
            MessageRole::Assistant(agent) => {
                let model_part = msg
                    .model
                    .as_deref()
                    .map(|m| format!(" · {m}"))
                    .unwrap_or_default();
                out.push_str(&format!(
                    "## {}{} ({ts})\n\n{}\n\n",
                    agent.label(),
                    model_part,
                    msg.content.trim_end()
                ));
            }
            MessageRole::Bash { command, exit_code } => {
                let code_str = exit_code
                    .map(|c| format!(" (exit {c})"))
                    .unwrap_or_default();
                out.push_str(&format!("### `$ {command}`{code_str}\n\n"));
                if !msg.content.trim().is_empty() {
                    out.push_str(&format!("```text\n{}\n```\n\n", msg.content.trim_end()));
                }
            }
            MessageRole::Tool(_) => {
                out.push_str(&format!("- `{}`\n", msg.content.trim()));
                if let Some(ref diff) = msg.tool_diff {
                    if !diff.trim().is_empty() {
                        out.push_str(&format!("\n```diff\n{}\n```\n\n", diff.trim_end()));
                    }
                }
            }
            MessageRole::OrchStep { from, to, phase } => {
                out.push_str(&format!(
                    "> **Оркестратор**: {} → {} · {}\n\n",
                    from.label(),
                    to.label(),
                    phase
                ));
            }
            MessageRole::System => {
                out.push_str(&format!("_Система: {}_\n\n", msg.content.trim()));
            }
        }
    }
    out
}

pub fn save_thread_export(thread: &DuoThread, target_arg: Option<&str>) -> std::io::Result<PathBuf> {
    let dest = match target_arg.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            if let Some(rest) = raw.strip_prefix("~/") {
                dirs::home_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join(rest)
            } else {
                let p = PathBuf::from(raw);
                if p.is_absolute() {
                    p
                } else {
                    Path::new(&thread.workspace).join(p)
                }
            }
        }
        None => {
            let slug: String = thread
                .title
                .chars()
                .map(|c| if c.is_alphanumeric() { c } else { '-' })
                .take(32)
                .collect();
            let clean_slug = slug.trim_matches('-');
            let base_slug = if clean_slug.is_empty() { "chat" } else { clean_slug };
            let stamp = Local::now().format("%Y%m%d-%H%M%S");
            Path::new(&thread.workspace).join(format!("duo-export-{base_slug}-{stamp}.md"))
        }
    };
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = export_thread_to_markdown(thread);
    let tmp = dest.with_extension("md.tmp");
    fs::write(&tmp, body)?;
    fs::rename(&tmp, &dest)?;
    Ok(dest)
}

pub fn fork_thread(src: &DuoThread, custom_title: Option<&str>) -> DuoThread {
    let now = Utc::now();
    let title = match custom_title.map(str::trim).filter(|s| !s.is_empty()) {
        Some(t) => t.to_string(),
        None => format!("{} (fork)", src.title),
    };
    DuoThread {
        id: uuid::Uuid::new_v4().to_string(),
        title,
        workspace: src.workspace.clone(),
        created_at: now,
        updated_at: now,
        agy_session_id: None,
        codex_session_id: None,
        messages: src.messages.clone(),
        last_synced_agy_idx: 0,
        last_synced_codex_idx: 0,
        pinned: false,
    }
}

pub fn is_empty_thread(thread: &DuoThread) -> bool {
    thread.messages.is_empty()
        && thread.agy_session_id.is_none()
        && thread.codex_session_id.is_none()
}

pub fn save_thread(thread: &DuoThread) -> std::io::Result<()> {
    let dir = threads_dir();
    let path = dir.join(format!("{}.json", thread.id));
    if is_empty_thread(thread) {
        if path.exists() {
            let _ = fs::remove_file(&path);
        }
        return Ok(());
    }
    fs::create_dir_all(&dir)?;
    let json = serde_json::to_string_pretty(thread)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
    let tmp = dir.join(format!("{}.json.tmp", thread.id));
    fs::write(&tmp, json)?;
    fs::rename(&tmp, &path)
}

pub fn load_duo_thread(id: &str) -> Option<DuoThread> {
    let path = threads_dir().join(format!("{id}.json"));
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str::<DuoThread>(&raw).ok()
}

pub fn list_duo_threads() -> Vec<DuoThread> {
    let dir = threads_dir();
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if p.extension().and_then(|s| s.to_str()) == Some("json") {
            if let Ok(raw) = fs::read_to_string(&p) {
                if let Ok(t) = serde_json::from_str::<DuoThread>(&raw) {
                    if is_empty_thread(&t) {
                        let _ = fs::remove_file(&p);
                        continue;
                    }
                    out.push(t);
                }
            }
        }
    }
    out
}

/// Merge duo threads with native `agy` and `codex` local conversations.
pub async fn list_all_chats(agy_bin: &str) -> Vec<ChatListEntry> {
    let mut entries = Vec::new();
    let mut linked_agy: HashMap<String, usize> = HashMap::new();
    let mut linked_codex: HashMap<String, usize> = HashMap::new();

    for t in list_duo_threads() {
        let idx = entries.len();
        let mut eff_ts = t.updated_at.timestamp();
        if let Some(ref a) = t.agy_session_id {
            linked_agy.insert(a.clone(), idx);
            if let Some(mt) = native_agy_mtime(a) {
                eff_ts = eff_ts.max(mt.timestamp());
            }
        }
        if let Some(ref c) = t.codex_session_id {
            linked_codex.insert(c.clone(), idx);
            if let Some(mt) = native_codex_mtime(c) {
                eff_ts = eff_ts.max(mt.timestamp());
            }
        }
        entries.push(ChatListEntry {
            id: t.id.clone(),
            title: t.title.clone(),
            updated_at: format_ts_local(eff_ts, t.updated_at),
            sort_ts: eff_ts,
            kind: t.kind(),
            agy_id: t.agy_session_id.clone(),
            codex_id: t.codex_session_id.clone(),
            duo_thread_id: Some(t.id.clone()),
            workspaces: vec![normalize_workspace_path(&t.workspace)],
            pinned: t.pinned,
        });
    }

    let agy_workspaces = load_agy_workspaces();
    // Native AGY conversations via `agy conversations list`
    if let Ok(out) = Command::new(agy_bin)
        .args(["conversations", "list"])
        .output()
        .await
    {
        if out.status.success() {
            let stdout = String::from_utf8_lossy(&out.stdout);
            for mut item in parse_agy_conversations_table(&stdout) {
                let Some(ref aid) = item.agy_id.clone() else {
                    item.kind = ThreadKind::Agy;
                    entries.push(item);
                    continue;
                };
                let eff_ts = item
                    .sort_ts
                    .max(native_agy_mtime(aid).map(|d| d.timestamp()).unwrap_or(0));
                if eff_ts > item.sort_ts {
                    item.sort_ts = eff_ts;
                    item.updated_at = format_ts_local(eff_ts, Utc::now());
                }
                if let Some(&idx) = linked_agy.get(aid) {
                    if eff_ts > entries[idx].sort_ts {
                        entries[idx].sort_ts = eff_ts;
                        entries[idx].updated_at = item.updated_at.clone();
                    }
                    if let Some(ws_list) = agy_workspaces.get(aid) {
                        for ws in ws_list {
                            let norm = normalize_workspace_path(ws);
                            if !entries[idx].workspaces.contains(&norm) {
                                entries[idx].workspaces.push(norm);
                            }
                        }
                    }
                    if entries[idx].title == "Новый чат" && !item.title.is_empty() {
                        entries[idx].title = item.title;
                    }
                    continue;
                }
                if let Some(ws) = agy_workspaces.get(aid) {
                    item.workspaces = ws.clone();
                }
                item.kind = ThreadKind::Agy;
                entries.push(item);
            }
        }
    }

    let codex_workspaces = load_codex_workspaces();
    // Native Codex sessions via `~/.codex/session_index.jsonl`
    if let Some(home) = dirs::home_dir() {
        let index_path = home.join(".codex/session_index.jsonl");
        if let Ok(raw) = fs::read_to_string(index_path) {
            for line in raw.lines() {
                let Ok(v) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                let Some(id) = v.get("id").and_then(|s| s.as_str()) else {
                    continue;
                };
                let title = v
                    .get("thread_name")
                    .and_then(|s| s.as_str())
                    .unwrap_or("Codex session")
                    .to_string();
                let updated_raw = v.get("updated_at").and_then(|s| s.as_str()).unwrap_or("");
                let (sort_ts, updated_fmt) = format_rfc3339_local(updated_raw);
                let eff_ts = sort_ts
                    .max(native_codex_mtime(id).map(|d| d.timestamp()).unwrap_or(0));
                let eff_fmt = if eff_ts > sort_ts {
                    format_ts_local(eff_ts, Utc::now())
                } else {
                    updated_fmt
                };
                if let Some(&idx) = linked_codex.get(id) {
                    if eff_ts > entries[idx].sort_ts {
                        entries[idx].sort_ts = eff_ts;
                        entries[idx].updated_at = eff_fmt;
                    }
                    if let Some(ws) = codex_workspaces.get(id) {
                        let norm = normalize_workspace_path(ws);
                        if !entries[idx].workspaces.contains(&norm) {
                            entries[idx].workspaces.push(norm);
                        }
                    }
                    if entries[idx].title == "Новый чат" && !title.is_empty() {
                        entries[idx].title = title;
                    }
                    continue;
                }
                let workspaces = codex_workspaces
                    .get(id)
                    .map(|w| vec![w.clone()])
                    .unwrap_or_default();
                entries.push(ChatListEntry {
                    id: id.to_string(),
                    title,
                    updated_at: eff_fmt,
                    sort_ts: eff_ts,
                    kind: ThreadKind::Gpt,
                    agy_id: None,
                    codex_id: Some(id.to_string()),
                    duo_thread_id: None,
                    workspaces,
                    pinned: false,
                });
            }
        }
    }

    let meta = load_chat_meta();
    entries.retain(|e| {
        let key = chat_entry_key(e);
        !meta.hidden.contains(&key)
    });
    for e in &mut entries {
        let key = chat_entry_key(e);
        if meta.pinned.contains(&key) {
            e.pinned = true;
        }
        if let Some(custom) = meta.custom_titles.get(&key) {
            if !custom.trim().is_empty() {
                e.title = custom.clone();
            }
        }
    }

    entries.sort_by(|a, b| b.pinned.cmp(&a.pinned).then_with(|| b.sort_ts.cmp(&a.sort_ts)));
    entries
}

pub fn parse_agy_conversations_table(raw: &str) -> Vec<ChatListEntry> {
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
pub fn clean_user_request_tags(raw: &str) -> String {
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
pub fn load_native_agy_messages(conv_id: &str) -> Vec<ChatMessage> {
    let Some(path) = agy_transcript_path(conv_id) else {
        return Vec::new();
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    parse_agy_transcript_jsonl(&raw)
}

fn set_synced_idx(thread: &mut DuoThread, agent: AgentKind, len: usize) {
    match agent {
        AgentKind::Gemini => thread.last_synced_agy_idx = len,
        AgentKind::Gpt => thread.last_synced_codex_idx = len,
    }
}

fn messages_match_for_merge(existing: &ChatMessage, native: &ChatMessage) -> bool {
    if existing.role != native.role {
        return false;
    }
    let et = existing.content.trim();
    let nt = native.content.trim();
    if et == nt {
        return true;
    }
    if et.contains("<truncated") {
        let prefix = et.split("<truncated").next().unwrap_or(et);
        if !prefix.is_empty() && nt.starts_with(prefix) {
            return true;
        }
    }
    false
}

fn merge_native_messages(
    thread: &mut DuoThread,
    agent: AgentKind,
    mut native_msgs: Vec<ChatMessage>,
    native_mtime: Option<DateTime<Utc>>,
) -> bool {
    let other_sid = match agent {
        AgentKind::Gemini => thread.codex_session_id.is_some(),
        AgentKind::Gpt => thread.agy_session_id.is_some(),
    };
    let has_mixed_roles = thread.messages.iter().any(|m| {
        matches!(m.role, MessageRole::Bash { .. } | MessageRole::OrchStep { .. })
            || matches!(m.role, MessageRole::Assistant(a) if a != agent)
    });
    let is_single_native = !other_sid && !has_mixed_roles;

    if native_msgs.is_empty() {
        if let Some(mt) = native_mtime {
            if mt > thread.updated_at {
                thread.updated_at = mt;
                return true;
            }
        }
        return false;
    }

    if is_single_native {
        let existing_ua_count = thread
            .messages
            .iter()
            .filter(|m| {
                matches!(m.role, MessageRole::User)
                    || matches!(m.role, MessageRole::Assistant(a) if a == agent)
            })
            .count();
        let existing_last_ts = thread.messages.iter().map(|m| m.timestamp).max();
        let native_last_ts = native_msgs.iter().map(|m| m.timestamp).max();
        let existing_has_trunc = thread
            .messages
            .iter()
            .any(|m| m.content.contains("<truncated"));
        let native_has_trunc = native_msgs.iter().any(|m| m.content.contains("<truncated"));

        let newer_ts = match (native_last_ts, existing_last_ts) {
            (Some(n), Some(e)) => n > e,
            (Some(_), None) => true,
            _ => false,
        };
        let should_replace = native_msgs.len() > existing_ua_count
            || newer_ts
            || (native_msgs.len() == existing_ua_count && existing_has_trunc && !native_has_trunc);

        if should_replace {
            for nm in &mut native_msgs {
                if let Some(old) = thread
                    .messages
                    .iter()
                    .find(|om| messages_match_for_merge(om, nm))
                {
                    if nm.model.is_none() {
                        nm.model = old.model.clone();
                    }
                    if nm.tokens_per_sec.is_none() {
                        nm.tokens_per_sec = old.tokens_per_sec;
                    }
                    if nm.response_secs.is_none() {
                        nm.response_secs = old.response_secs;
                    }
                }
            }
            thread.messages = native_msgs;
            set_synced_idx(thread, agent, thread.messages.len());
            let best_ts = [Some(thread.updated_at), native_last_ts, native_mtime]
                .into_iter()
                .flatten()
                .max()
                .unwrap_or(thread.updated_at);
            thread.updated_at = best_ts;
            return true;
        }
        if let Some(mt) = native_mtime {
            if mt > thread.updated_at {
                thread.updated_at = mt;
                return true;
            }
        }
        return false;
    }

    // MIX / Bash-containing thread path: append tail strictly newer than the last anchor message.
    let anchor_idx = thread.messages.iter().rposition(|m| {
        matches!(m.role, MessageRole::User)
            || matches!(m.role, MessageRole::Assistant(a) if a == agent)
    });
    let tail: Vec<ChatMessage> = if let Some(a_idx) = anchor_idx {
        let anchor = &thread.messages[a_idx];
        if let Some(pos) = native_msgs
            .iter()
            .rposition(|nm| messages_match_for_merge(anchor, nm))
        {
            native_msgs.into_iter().skip(pos + 1).collect()
        } else {
            let anchor_ts = anchor.timestamp;
            native_msgs
                .into_iter()
                .filter(|nm| nm.timestamp > anchor_ts)
                .collect()
        }
    } else {
        native_msgs
    };

    if !tail.is_empty() {
        let tail_last_ts = tail.iter().map(|m| m.timestamp).max();
        thread.messages.extend(tail);
        set_synced_idx(thread, agent, thread.messages.len());
        let best_ts = [Some(thread.updated_at), tail_last_ts, native_mtime]
            .into_iter()
            .flatten()
            .max()
            .unwrap_or(thread.updated_at);
        thread.updated_at = best_ts;
        return true;
    }
    if let Some(mt) = native_mtime {
        if mt > thread.updated_at {
            thread.updated_at = mt;
            return true;
        }
    }
    false
}

/// Synchronize a cached `DuoThread` with any newer messages recorded in native AGY/Codex logs.
pub fn sync_thread_with_native(thread: &mut DuoThread) -> bool {
    let mut changed = false;
    if let Some(aid) = thread.agy_session_id.clone() {
        let msgs = load_native_agy_messages(&aid);
        let mt = native_agy_mtime(&aid);
        changed |= merge_native_messages(thread, AgentKind::Gemini, msgs, mt);
    }
    if let Some(cid) = thread.codex_session_id.clone() {
        let msgs = load_native_codex_messages(&cid);
        let mt = native_codex_mtime(&cid);
        changed |= merge_native_messages(thread, AgentKind::Gpt, msgs, mt);
    }
    changed
}

pub fn parse_agy_transcript_jsonl(raw: &str) -> Vec<ChatMessage> {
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

/// Load message history from a native Codex session rollout file.
pub fn load_native_codex_messages(session_id: &str) -> Vec<ChatMessage> {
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

fn push_dedup_message(msgs: &mut Vec<ChatMessage>, ts: DateTime<Utc>, role: MessageRole, content: String) {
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

pub fn parse_codex_rollout_messages(raw: &str) -> Vec<ChatMessage> {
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
                                push_dedup_message(&mut msgs, ts, MessageRole::User, text.to_string());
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
                let role_str = v.pointer("/payload/role").and_then(|s| s.as_str()).unwrap_or("");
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

/// Load selectable Codex models from `~/.codex/models_cache.json`.
pub fn load_codex_models() -> Vec<ModelOption> {
    let Some(home) = dirs::home_dir() else {
        return fallback_codex_models();
    };
    let path = home.join(".codex/models_cache.json");
    let Ok(raw) = fs::read_to_string(path) else {
        return fallback_codex_models();
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return fallback_codex_models();
    };
    let Some(arr) = val.get("models").and_then(|v| v.as_array()) else {
        return fallback_codex_models();
    };
    let mut models = Vec::new();
    for item in arr {
        let vis = item
            .get("visibility")
            .and_then(|v| v.as_str())
            .unwrap_or("list");
        if vis != "list" {
            continue;
        }
        let Some(slug) = item.get("slug").and_then(|v| v.as_str()) else {
            continue;
        };
        let display = item
            .get("display_name")
            .and_then(|v| v.as_str())
            .unwrap_or(slug)
            .to_string();
        let default_effort = item
            .get("default_reasoning_level")
            .and_then(|v| v.as_str())
            .unwrap_or("high")
            .to_string();
        let efforts: Vec<String> = item
            .get("supported_reasoning_levels")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|e| e.get("effort").and_then(|s| s.as_str()).map(String::from))
                    .collect()
            })
            .filter(|v: &Vec<String>| !v.is_empty())
            .unwrap_or_else(|| {
                vec![
                    "low".to_string(),
                    "medium".to_string(),
                    "high".to_string(),
                    "xhigh".to_string(),
                ]
            });
        models.push(ModelOption {
            id: slug.to_string(),
            display_name: display,
            efforts,
            default_effort,
        });
    }
    if models.is_empty() {
        fallback_codex_models()
    } else {
        models
    }
}

fn fallback_codex_models() -> Vec<ModelOption> {
    vec![
        ModelOption {
            id: "gpt-6.2-sol".into(),
            display_name: "GPT-6.2-Sol".into(),
            efforts: vec!["low".into(), "medium".into(), "high".into(), "xhigh".into(), "max".into()],
            default_effort: "high".into(),
        },
        ModelOption {
            id: "gpt-6.2-astra".into(),
            display_name: "GPT-6.2-Astra".into(),
            efforts: vec!["low".into(), "medium".into(), "high".into(), "xhigh".into(), "max".into()],
            default_effort: "high".into(),
        },
    ]
}

/// Load selectable AGY models via `agy models` (with safe fallback).
pub async fn load_agy_models(agy_bin: &str) -> Vec<ModelOption> {
    if let Ok(out) = Command::new(agy_bin).arg("models").output().await {
        if out.status.success() {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let parsed = parse_agy_models_output(&stdout);
            if !parsed.is_empty() {
                return parsed;
            }
        }
    }
    fallback_agy_models()
}

pub const AGY_ORCHESTRATOR_MODEL_ID: &str = "orchestrator";
const AGY_EFFORT_ORDER: &[&str] = &["low", "medium", "high", "xhigh", "max"];

/// Return true if `model_id` (or display string) selects AGY's Orchestrator bundle.
pub fn is_agy_orchestrator_model(model_id: &str) -> bool {
    let lower = model_id.trim().to_ascii_lowercase();
    lower == AGY_ORCHESTRATOR_MODEL_ID
        || lower == "gemini-pro-orchestrator"
        || lower.starts_with("gemini-pro-orchestrator-")
        || lower.starts_with("orchestrator (")
}

/// Resolve an AGY ACP `model` ID matching the selected Orchestrator Planner family.
pub fn resolve_agy_orchestrator_acp_id(planner_base: &str) -> &'static str {
    let lower = planner_base.trim().to_ascii_lowercase();
    if lower.starts_with("gemini-4-carbon") {
        "gemini-pro-orchestrator"
    } else if lower.starts_with("gemini-4-argon") {
        "gemini-pro-orchestrator-argon"
    } else {
        "gemini-pro-orchestrator-neon"
    }
}

/// Default thinking effort for AGY models and Orchestrator sub-roles (`high` if available, else highest).
pub fn default_agy_role_effort(efforts: &[String]) -> String {
    if efforts.iter().any(|e| e == "high") {
        "high".to_string()
    } else {
        efforts.last().cloned().unwrap_or_default()
    }
}

/// Split trailing effort suffix (`-low`, `-medium`, `-high`, `-xhigh`, `-max`) from an AGY model ID.
pub fn split_agy_model_effort(model_id: &str) -> (String, Option<String>) {
    for eff in AGY_EFFORT_ORDER {
        let suffix = format!("-{eff}");
        if let Some(base) = model_id.strip_suffix(&suffix) {
            if !base.is_empty() {
                return (base.to_string(), Some((*eff).to_string()));
            }
        }
    }
    (model_id.to_string(), None)
}

/// Compose the full AGY model ID from base ID and effort (when the model supports efforts).
pub fn compose_agy_model_id(base_id: &str, effort: &str, has_efforts: bool) -> String {
    if has_efforts && !effort.trim().is_empty() {
        format!("{base_id}-{effort}")
    } else {
        base_id.to_string()
    }
}

fn strip_display_effort_suffix(display: &str) -> String {
    for tag in [" (Low)", " (Medium)", " (High)", " (XHigh)", " (Max)"] {
        if let Some(stripped) = display.strip_suffix(tag) {
            return stripped.trim().to_string();
        }
    }
    display.trim().to_string()
}

pub fn parse_agy_models_output(raw: &str) -> Vec<ModelOption> {
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, ModelOption> = HashMap::new();

    for raw_line in raw.lines() {
        let line = raw_line.rsplit('\r').next().unwrap_or(raw_line);
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("Fetching") {
            continue;
        }
        let (id, display) = match trimmed.split_once(char::is_whitespace) {
            Some((left, right)) => {
                let l = left.trim();
                let r = right.trim();
                (l, if r.is_empty() { l } else { r })
            }
            None => (trimmed, trimmed),
        };
        if id.is_empty() {
            continue;
        }

        if is_agy_orchestrator_model(id) {
            groups
                .entry(AGY_ORCHESTRATOR_MODEL_ID.to_string())
                .or_insert_with(|| {
                    order.push(AGY_ORCHESTRATOR_MODEL_ID.to_string());
                    ModelOption {
                        id: AGY_ORCHESTRATOR_MODEL_ID.to_string(),
                        display_name: "Orchestrator".to_string(),
                        efforts: Vec::new(),
                        default_effort: String::new(),
                    }
                });
            continue;
        }

        let (base_id, maybe_eff) = split_agy_model_effort(id);
        let entry = groups.entry(base_id.clone()).or_insert_with(|| {
            order.push(base_id.clone());
            let clean_display = if maybe_eff.is_some() {
                strip_display_effort_suffix(display)
            } else {
                display.to_string()
            };
            ModelOption {
                id: base_id.clone(),
                display_name: clean_display,
                efforts: Vec::new(),
                default_effort: String::new(),
            }
        });

        if let Some(eff) = maybe_eff {
            if !entry.efforts.contains(&eff) {
                entry.efforts.push(eff);
            }
        }
    }

    let mut out = Vec::with_capacity(order.len());
    for base_id in order {
        if let Some(mut m) = groups.remove(&base_id) {
            m.efforts.sort_by_key(|e| {
                AGY_EFFORT_ORDER
                    .iter()
                    .position(|x| x == e)
                    .unwrap_or(usize::MAX)
            });
            if !m.efforts.is_empty() {
                m.default_effort = default_agy_role_effort(&m.efforts);
            }
            out.push(m);
        }
    }
    out
}

pub fn fallback_agy_models() -> Vec<ModelOption> {
    let gem_effs = vec![
        "low".into(),
        "medium".into(),
        "high".into(),
        "xhigh".into(),
    ];
    let claude_effs = vec!["low".into(), "medium".into(), "high".into()];
    vec![
        ModelOption {
            id: "gemini-4-neon".into(),
            display_name: "Gemini 4 Neon".into(),
            efforts: gem_effs.clone(),
            default_effort: "high".into(),
        },
        ModelOption {
            id: "gemini-4-carbon".into(),
            display_name: "Gemini 4 Carbon".into(),
            efforts: vec!["low".into(), "medium".into(), "high".into()],
            default_effort: "high".into(),
        },
        ModelOption {
            id: "gemini-4-hydrogen".into(),
            display_name: "Gemini 4 Hydrogen".into(),
            efforts: gem_effs,
            default_effort: "high".into(),
        },
        ModelOption {
            id: AGY_ORCHESTRATOR_MODEL_ID.into(),
            display_name: "Orchestrator".into(),
            efforts: Vec::new(),
            default_effort: String::new(),
        },
        ModelOption {
            id: "claude-opus-5-5".into(),
            display_name: "Claude Opus 5.5".into(),
            efforts: claude_effs.clone(),
            default_effort: "high".into(),
        },
        ModelOption {
            id: "claude-sonnet-5-5".into(),
            display_name: "Claude Sonnet 5.5".into(),
            efforts: claude_effs,
            default_effort: "high".into(),
        },
    ]
}

pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn normalize_workspace_path(p: &str) -> String {
    let stripped = p.trim().strip_prefix("file://").unwrap_or(p.trim());
    let decoded = percent_decode(stripped);
    if decoded.len() > 1 {
        decoded.trim_end_matches('/').to_string()
    } else {
        decoded
    }
}

pub fn parse_agy_metadata_workspaces(raw: &str) -> HashMap<String, Vec<String>> {
    let mut map = HashMap::new();
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return map;
    };
    let Some(convs) = val.get("conversations").and_then(|v| v.as_object()) else {
        return map;
    };
    for (id, entry) in convs {
        if let Some(uris) = entry.pointer("/summary/WorkspaceURIs").and_then(|v| v.as_array()) {
            let paths: Vec<String> = uris
                .iter()
                .filter_map(|u| u.as_str())
                .map(normalize_workspace_path)
                .filter(|s| !s.is_empty())
                .collect();
            if !paths.is_empty() {
                map.insert(id.clone(), paths);
            }
        }
    }
    map
}

fn load_agy_workspaces() -> HashMap<String, Vec<String>> {
    let Some(home) = dirs::home_dir() else {
        return HashMap::new();
    };
    let path = home.join(".gemini/antigravity-cli/cache/conversation_metadata.json");
    let Ok(raw) = fs::read_to_string(path) else {
        return HashMap::new();
    };
    parse_agy_metadata_workspaces(&raw)
}

pub fn parse_codex_session_meta_cwd(first_line: &str) -> Option<(String, String)> {
    let v = serde_json::from_str::<Value>(first_line).ok()?;
    let id = v.pointer("/payload/id")?.as_str()?.to_string();
    let cwd = v.pointer("/payload/cwd")?.as_str()?;
    Some((id, normalize_workspace_path(cwd)))
}

fn load_codex_workspaces() -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Some(home) = dirs::home_dir() else {
        return map;
    };
    let root = home.join(".codex/sessions");
    if !root.exists() {
        return map;
    }
    collect_codex_cwds(&root, &mut map);
    map
}

fn collect_codex_cwds(dir: &Path, map: &mut HashMap<String, String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_codex_cwds(&p, map);
        } else if p.extension().and_then(|s| s.to_str()) == Some("jsonl") {
            if let Ok(file) = fs::File::open(&p) {
                let mut reader = BufReader::new(file);
                let mut first_line = String::new();
                if reader.read_line(&mut first_line).is_ok() {
                    if let Some((id, cwd)) = parse_codex_session_meta_cwd(&first_line) {
                        map.insert(id, cwd);
                    }
                }
            }
        }
    }
}

pub fn format_rfc3339_local(raw: &str) -> (i64, String) {
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        let ts = dt.timestamp();
        let fmt = dt.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string();
        (ts, fmt)
    } else {
        (0, raw.chars().take(16).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clean_user_request_tags() {
        let raw = "<USER_REQUEST>\nПривет мир\n</USER_REQUEST>\n<ADDITIONAL_METADATA>x</ADDITIONAL_METADATA>";
        assert_eq!(clean_user_request_tags(raw), "Привет мир");
    }

    #[test]
    fn test_parse_agy_conversations_table() {
        let sample = "ID  SIZE  MODIFIED  STATUS  TITLE\nabc3960e-dc28-4767-8b78-031a136e14f4  4.6 MB   2026-12-04 13:58  active  AI Terminal Client Recommendations\n";
        let rows = parse_agy_conversations_table(sample);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "AI Terminal Client Recommendations");
    }

    #[test]
    fn test_format_rfc3339_local() {
        let raw = "2026-12-04T10:02:44Z";
        let (ts, formatted) = format_rfc3339_local(raw);
        let expected = DateTime::parse_from_rfc3339(raw)
            .unwrap()
            .with_timezone(&Local)
            .format("%Y-%m-%d %H:%M")
            .to_string();
        assert_eq!(ts, DateTime::parse_from_rfc3339(raw).unwrap().timestamp());
        assert_eq!(formatted, expected);
    }

    #[test]
    fn test_normalize_workspace_path_percent_decode() {
        assert_eq!(
            normalize_workspace_path("file:///home/user/My%20project/"),
            "/home/user/My project"
        );
        assert_eq!(normalize_workspace_path("/"), "/");
    }

    #[test]
    fn test_parse_agy_metadata_workspaces() {
        let sample = r#"{"conversations":{"c1":{"summary":{"WorkspaceURIs":["file:///home/user/My%20project"]}}}}"#;
        let map = parse_agy_metadata_workspaces(sample);
        assert_eq!(
            map.get("c1").cloned(),
            Some(vec!["/home/user/My project".to_string()])
        );
    }

    #[test]
    fn test_parse_codex_session_meta_cwd() {
        let sample = r#"{"timestamp":"2026-12-04T10:39:16Z","type":"session_meta","payload":{"id":"s-1","cwd":"/home/user/projects/demo-app/"}}"#;
        let parsed = parse_codex_session_meta_cwd(sample);
        assert_eq!(
            parsed,
            Some(("s-1".to_string(), "/home/user/projects/demo-app".to_string()))
        );
    }

    #[test]
    fn test_parse_codex_rollout_response_items() {
        let sample = concat!(
            r#"{"timestamp":"2026-12-04T10:00:00Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>\n<cwd>/home/user</cwd>\n</environment_context>"}]}}"#,
            "\n",
            r#"{"timestamp":"2026-12-04T10:00:01Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Привет"}]}}"#,
            "\n",
            r#"{"timestamp":"2026-12-04T10:00:02Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Привет! Чем помочь?"}]}}"#
        );
        let msgs = parse_codex_rollout_messages(sample);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].role, MessageRole::User);
        assert_eq!(msgs[0].content, "Привет");
        assert_eq!(msgs[1].role, MessageRole::Assistant(AgentKind::Gpt));
        assert_eq!(msgs[1].content, "Привет! Чем помочь?");
    }

    #[test]
    fn test_parse_agy_models_grouped_by_effort() {
        let sample = concat!(
            "\r⠋ Fetching available models...\rgemini-4-hydrogen-high         Gemini 4 Hydrogen (High)\n",
            "gemini-4-hydrogen-medium\tGemini 4 Hydrogen (Medium)\n",
            "gemini-4-hydrogen-xhigh        Gemini 4 Hydrogen (XHigh)\n",
            "gemini-pro-orchestrator-neon   Orchestrator (Neon)\n",
            "gemini-pro-orchestrator        Orchestrator (Carbon)\n",
            "gemini-pro-orchestrator-argon  Orchestrator (Argon)\n"
        );
        let models = parse_agy_models_output(sample);
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].id, "gemini-4-hydrogen");
        assert_eq!(models[0].display_name, "Gemini 4 Hydrogen");
        assert_eq!(
            models[0].efforts,
            vec![
                "medium".to_string(),
                "high".to_string(),
                "xhigh".to_string()
            ]
        );
        assert_eq!(models[0].default_effort, "high");
        assert_eq!(models[1].id, AGY_ORCHESTRATOR_MODEL_ID);
        assert_eq!(models[1].display_name, "Orchestrator");
        assert!(models[1].efforts.is_empty());
        assert!(is_agy_orchestrator_model("gemini-pro-orchestrator"));
        assert!(is_agy_orchestrator_model("gemini-pro-orchestrator-neon"));
        assert!(is_agy_orchestrator_model("orchestrator"));
        assert_eq!(resolve_agy_orchestrator_acp_id("gemini-4-carbon"), "gemini-pro-orchestrator");
        assert_eq!(resolve_agy_orchestrator_acp_id("gemini-4-neon"), "gemini-pro-orchestrator-neon");
    }

    fn mk_msg(role: MessageRole, content: &str, ts_secs: i64) -> ChatMessage {
        let mut m = ChatMessage::basic(role, content.to_string());
        m.timestamp = DateTime::<Utc>::from_timestamp(ts_secs, 0).unwrap();
        m
    }

    #[test]
    fn test_merge_native_messages_replaces_stale_single_agent_and_clears_truncated() {
        let mut t = DuoThread::new("/tmp".to_string());
        t.agy_session_id = Some("agy-1".to_string());
        let mut old_reply = mk_msg(
            MessageRole::Assistant(AgentKind::Gemini),
            "Начало ответа... <truncated 500 bytes>",
            100,
        );
        old_reply.tokens_per_sec = Some(42.5);
        old_reply.response_secs = Some(2.0);
        t.messages = vec![
            mk_msg(MessageRole::User, "Вопрос", 90),
            old_reply,
        ];
        t.updated_at = DateTime::<Utc>::from_timestamp(100, 0).unwrap();

        let native = vec![
            mk_msg(MessageRole::User, "Вопрос", 90),
            mk_msg(
                MessageRole::Assistant(AgentKind::Gemini),
                "Начало ответа... и полный финал.",
                100,
            ),
            mk_msg(MessageRole::User, "Ещё вопрос", 200),
            mk_msg(MessageRole::Assistant(AgentKind::Gemini), "Новый ответ", 210),
        ];

        assert!(merge_native_messages(
            &mut t,
            AgentKind::Gemini,
            native,
            DateTime::<Utc>::from_timestamp(220, 0)
        ));
        assert_eq!(t.messages.len(), 4);
        assert_eq!(t.messages[1].content, "Начало ответа... и полный финал.");
        assert_eq!(t.messages[1].tokens_per_sec, Some(42.5));
        assert_eq!(t.messages[3].content, "Новый ответ");
        assert_eq!(t.last_synced_agy_idx, 4);
        assert_eq!(t.updated_at.timestamp(), 220);
    }

    #[test]
    fn test_merge_native_messages_appends_tail_in_mix_thread_without_losing_other_agent() {
        let mut t = DuoThread::new("/tmp".to_string());
        t.agy_session_id = Some("agy-1".to_string());
        t.codex_session_id = Some("codex-1".to_string());
        t.messages = vec![
            mk_msg(MessageRole::User, "Запрос в AGY", 100),
            mk_msg(MessageRole::Assistant(AgentKind::Gemini), "Ответ AGY", 110),
            mk_msg(MessageRole::User, "Запрос в Codex", 200),
            mk_msg(MessageRole::Assistant(AgentKind::Gpt), "Ответ Codex 1", 210),
        ];
        t.updated_at = DateTime::<Utc>::from_timestamp(210, 0).unwrap();

        let native_codex = vec![
            mk_msg(MessageRole::User, "Запрос в Codex", 200),
            mk_msg(MessageRole::Assistant(AgentKind::Gpt), "Ответ Codex 1", 210),
            mk_msg(MessageRole::User, "Продолжение в Codex CLI", 300),
            mk_msg(MessageRole::Assistant(AgentKind::Gpt), "Ответ Codex 2", 310),
        ];

        assert!(merge_native_messages(
            &mut t,
            AgentKind::Gpt,
            native_codex,
            None
        ));
        assert_eq!(t.messages.len(), 6);
        assert_eq!(t.messages[1].content, "Ответ AGY");
        assert_eq!(t.messages[4].content, "Продолжение в Codex CLI");
        assert_eq!(t.messages[5].content, "Ответ Codex 2");
        assert_eq!(t.last_synced_codex_idx, 6);
        assert_eq!(t.updated_at.timestamp(), 310);
    }

    #[test]
    fn test_empty_thread_detection() {
        let mut t = DuoThread::new("/tmp".to_string());
        assert!(is_empty_thread(&t));

        t.agy_session_id = Some("agy-1".to_string());
        assert!(!is_empty_thread(&t));

        t.agy_session_id = None;
        t.messages.push(mk_msg(MessageRole::User, "hi", 10));
        assert!(!is_empty_thread(&t));
    }

    #[test]
    fn test_input_history_roundtrip() {
        let tmp = std::env::temp_dir().join("duo_hist_test.json");
        let _ = fs::remove_file(&tmp);

        let prompts: Vec<String> = (0..210).map(|i| format!("prompt-{i}")).collect();
        let bash = vec!["ls -la".to_string(), "git status".to_string()];
        save_input_history_to(&tmp, &prompts, &bash).expect("save history");

        let loaded = load_input_history_from(&tmp);
        assert_eq!(loaded.prompt.len(), 200);
        assert_eq!(loaded.prompt.first().map(String::as_str), Some("prompt-10"));
        assert_eq!(loaded.prompt.last().map(String::as_str), Some("prompt-209"));
        assert_eq!(loaded.bash, bash);

        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn test_chat_meta_export_and_fork() {
        let meta_path = std::env::temp_dir().join("duo_meta_test.json");
        let _ = fs::remove_file(&meta_path);

        let mut meta = ChatMetaStore::default();
        meta.pinned.insert("duo:1".to_string());
        meta.custom_titles
            .insert("duo:1".to_string(), "Переименованный чат".to_string());
        save_chat_meta_to(&meta_path, &meta).unwrap();
        let loaded = load_chat_meta_from(&meta_path);
        assert!(loaded.pinned.contains("duo:1"));
        assert_eq!(
            loaded.custom_titles.get("duo:1").map(String::as_str),
            Some("Переименованный чат")
        );
        let _ = fs::remove_file(&meta_path);

        let mut th = DuoThread::new("/tmp".into());
        th.title = "Исходный".into();
        th.agy_session_id = Some("agy-parent".into());
        th.messages.push(ChatMessage::basic(MessageRole::User, "Привет"));
        th.messages.push(ChatMessage::basic(
            MessageRole::Assistant(AgentKind::Gemini),
            "Ответ",
        ));

        let md = export_thread_to_markdown(&th);
        assert!(md.contains("# Исходный"));
        assert!(md.contains("## Вы"));
        assert!(md.contains("Ответ"));

        let forked = fork_thread(&th, None);
        assert_ne!(forked.id, th.id);
        assert_eq!(forked.title, "Исходный (fork)");
        assert!(forked.agy_session_id.is_none());
        assert_eq!(forked.messages.len(), 2);
        assert_eq!(forked.last_synced_agy_idx, 0);
    }
}
