use crate::store::metadata::{chat_entry_key, load_chat_meta};
use crate::store::native::{
    format_ts_local, native_agy_mtime, native_codex_mtime, parse_agy_conversations_table,
};
use crate::store::workspaces::{
    format_rfc3339_local, load_agy_workspaces, load_codex_workspaces, normalize_workspace_path,
};
use crate::types::{ChatListEntry, DuoThread, ThreadKind};
use chrono::Utc;
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use tokio::process::Command;

fn threads_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("duo")
        .join("threads")
}

pub(crate) fn delete_duo_thread(thread_id: &str) -> std::io::Result<()> {
    let path = threads_dir().join(format!("{thread_id}.json"));
    if path.exists() {
        fs::remove_file(path)?;
    }
    Ok(())
}

pub(crate) fn fork_thread(src: &DuoThread, custom_title: Option<&str>) -> DuoThread {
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

pub(crate) fn is_empty_thread(thread: &DuoThread) -> bool {
    thread.messages.is_empty()
        && thread.agy_session_id.is_none()
        && thread.codex_session_id.is_none()
}

pub(super) fn save_thread_to_dir(dir: &std::path::Path, thread: &DuoThread) -> std::io::Result<()> {
    let path = dir.join(format!("{}.json", thread.id));
    if is_empty_thread(thread) {
        if path.exists() {
            let _ = fs::remove_file(&path);
        }
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    let json = serde_json::to_string_pretty(thread).map_err(std::io::Error::other)?;
    let tmp = dir.join(format!("{}.{}.json.tmp", thread.id, uuid::Uuid::new_v4()));
    if let Err(e) = fs::write(&tmp, json) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = fs::rename(&tmp, &path) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

pub(crate) fn save_thread(thread: &DuoThread) -> std::io::Result<()> {
    save_thread_to_dir(&threads_dir(), thread)
}

pub(crate) fn load_duo_thread(id: &str) -> Option<DuoThread> {
    let path = threads_dir().join(format!("{id}.json"));
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str::<DuoThread>(&raw).ok()
}

fn list_duo_threads() -> Vec<DuoThread> {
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
pub(crate) async fn list_all_chats(agy_bin: &str) -> Vec<ChatListEntry> {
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
    let mut agy_cmd = Command::new(agy_bin);
    agy_cmd.args(["conversations", "list"]).kill_on_drop(true);
    if let Ok(Ok(out)) =
        tokio::time::timeout(std::time::Duration::from_secs(10), agy_cmd.output()).await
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
                let eff_ts =
                    sort_ts.max(native_codex_mtime(id).map(|d| d.timestamp()).unwrap_or(0));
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

    entries.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.sort_ts.cmp(&a.sort_ts))
    });
    entries
}
