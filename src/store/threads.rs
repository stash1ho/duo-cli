use crate::platform::run_command_bounded;
use crate::store::metadata::{chat_entry_key, load_chat_meta_from};
use crate::store::native::{
    format_ts_local, native_agy_mtime, native_codex_mtime, parse_agy_conversations_table,
};
use crate::store::workspaces::{
    format_rfc3339_local, load_agy_workspaces, load_codex_workspaces, normalize_workspace_path,
};
use crate::store::{remove_file_if_exists, write_file_atomic, StorePaths};
use crate::types::{ChatListEntry, DuoThread, ThreadKind};
use chrono::Utc;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::time::Duration;

pub(crate) struct ChatListLoad {
    pub(crate) items: Vec<ChatListEntry>,
    pub(crate) warning: Option<String>,
}

pub(super) fn delete_duo_thread_in(dir: &Path, thread_id: &str) -> std::io::Result<()> {
    let path = dir.join(format!("{thread_id}.json"));
    remove_file_if_exists(&path)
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

pub(super) fn save_thread_to_dir(dir: &Path, thread: &DuoThread) -> std::io::Result<()> {
    let path = dir.join(format!("{}.json", thread.id));
    if is_empty_thread(thread) {
        return remove_file_if_exists(&path);
    }
    let json = serde_json::to_string_pretty(thread).map_err(std::io::Error::other)?;
    write_file_atomic(&path, json.as_bytes())
}

pub(super) fn load_duo_thread_from(dir: &Path, id: &str) -> Option<DuoThread> {
    let path = dir.join(format!("{id}.json"));
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str::<DuoThread>(&raw).ok()
}

/// Return true only for regular, non-symlink `img_*.png` files directly inside `attachments_dir`.
pub(crate) fn is_managed_attachment(attachments_dir: &Path, raw_path: &str) -> bool {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return false;
    }
    let path = Path::new(trimmed);
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return false;
    }
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if !(name.starts_with("img_") && name.ends_with(".png")) {
        return false;
    }
    if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink() || !m.is_file()) {
        return false;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    match (fs::canonicalize(parent), fs::canonicalize(attachments_dir)) {
        (Ok(p_canon), Ok(dir_canon)) => p_canon == dir_canon,
        _ => parent == attachments_dir,
    }
}

pub(super) fn normalize_attachment_key(attachments_dir: &Path, raw_path: &str) -> String {
    let path = Path::new(raw_path.trim());
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        if let (Ok(p_canon), Ok(dir_canon)) =
            (fs::canonicalize(parent), fs::canonicalize(attachments_dir))
        {
            if p_canon == dir_canon {
                return p_canon.join(name).to_string_lossy().to_string();
            }
        }
    }
    raw_path.trim().to_string()
}

/// Read-only scan returning normalized managed attachment paths still referenced
/// by non-empty duo threads not listed in `exclude_ids`.
pub(super) fn collect_referenced_attachments(
    threads_dir: &Path,
    attachments_dir: &Path,
    exclude_ids: &HashSet<String>,
) -> HashSet<String> {
    let mut refs = HashSet::new();
    let Ok(entries) = fs::read_dir(threads_dir) else {
        return refs;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&p) else {
            continue;
        };
        let Ok(t) = serde_json::from_str::<DuoThread>(&raw) else {
            continue;
        };
        if exclude_ids.contains(&t.id) || is_empty_thread(&t) {
            continue;
        }
        for msg in &t.messages {
            for img in &msg.images {
                if is_managed_attachment(attachments_dir, img) {
                    refs.insert(normalize_attachment_key(attachments_dir, img));
                }
            }
        }
    }
    refs
}

/// Read-only scan returning external `(agy_session_ids, codex_session_ids)` still referenced
/// by non-empty duo threads not listed in `exclude_ids`.
pub(super) fn collect_referenced_external_sessions(
    dir: &Path,
    exclude_ids: &HashSet<String>,
) -> (HashSet<String>, HashSet<String>) {
    let mut agy_ids = HashSet::new();
    let mut codex_ids = HashSet::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return (agy_ids, codex_ids);
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&p) else {
            continue;
        };
        let Ok(t) = serde_json::from_str::<DuoThread>(&raw) else {
            continue;
        };
        if exclude_ids.contains(&t.id) || is_empty_thread(&t) {
            continue;
        }
        if let Some(aid) = t.agy_session_id {
            agy_ids.insert(aid);
        }
        if let Some(cid) = t.codex_session_id {
            codex_ids.insert(cid);
        }
    }
    (agy_ids, codex_ids)
}

fn list_duo_threads_in(dir: &Path) -> Vec<DuoThread> {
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
pub(crate) async fn list_all_chats_in(paths: &StorePaths, agy_bin: &str) -> ChatListLoad {
    let codex_index = dirs::home_dir().map(|h| h.join(".codex/session_index.jsonl"));
    list_all_chats_with_sources(paths, Some(agy_bin), codex_index.as_deref(), true).await
}

pub(in crate::store) async fn list_all_chats_with_sources(
    paths: &StorePaths,
    agy_bin: Option<&str>,
    codex_index_path: Option<&Path>,
    include_host_workspaces: bool,
) -> ChatListLoad {
    let mut entries = Vec::new();
    let mut linked_agy: HashMap<String, Vec<usize>> = HashMap::new();
    let mut linked_codex: HashMap<String, Vec<usize>> = HashMap::new();

    for t in list_duo_threads_in(&paths.threads_dir) {
        let idx = entries.len();
        let mut eff_ts = t.updated_at.timestamp();
        if let Some(ref a) = t.agy_session_id {
            linked_agy.entry(a.clone()).or_default().push(idx);
            if include_host_workspaces {
                if let Some(mt) = native_agy_mtime(a) {
                    eff_ts = eff_ts.max(mt.timestamp());
                }
            }
        }
        if let Some(ref c) = t.codex_session_id {
            linked_codex.entry(c.clone()).or_default().push(idx);
            if include_host_workspaces {
                if let Some(mt) = native_codex_mtime(c) {
                    eff_ts = eff_ts.max(mt.timestamp());
                }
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

    if let Some(agy_bin) = agy_bin {
        let agy_workspaces = if include_host_workspaces {
            load_agy_workspaces()
        } else {
            HashMap::new()
        };
        // Native AGY conversations via `agy conversations list`
        if let Ok(out) = run_command_bounded(
            OsStr::new(agy_bin),
            &["conversations", "list"],
            None,
            Duration::from_secs(10),
            4 * 1024 * 1024,
            true,
        )
        .await
        {
            if out.status.success() && !out.truncated {
                let stdout = String::from_utf8_lossy(&out.stdout);
                for mut item in parse_agy_conversations_table(&stdout) {
                    let Some(ref aid) = item.agy_id.clone() else {
                        item.kind = ThreadKind::Agy;
                        entries.push(item);
                        continue;
                    };
                    let host_mtime = if include_host_workspaces {
                        native_agy_mtime(aid).map(|d| d.timestamp()).unwrap_or(0)
                    } else {
                        0
                    };
                    let eff_ts = item.sort_ts.max(host_mtime);
                    if eff_ts > item.sort_ts {
                        item.sort_ts = eff_ts;
                        item.updated_at = format_ts_local(eff_ts, Utc::now());
                    }
                    if let Some(indices) = linked_agy.get(aid) {
                        for &idx in indices {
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
                                entries[idx].title = item.title.clone();
                            }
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
    }

    if let Some(index_path) = codex_index_path {
        let codex_workspaces = if include_host_workspaces {
            load_codex_workspaces()
        } else {
            HashMap::new()
        };
        // Native Codex sessions via `session_index.jsonl`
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
                let host_mtime = if include_host_workspaces {
                    native_codex_mtime(id).map(|d| d.timestamp()).unwrap_or(0)
                } else {
                    0
                };
                let eff_ts = sort_ts.max(host_mtime);
                let eff_fmt = if eff_ts > sort_ts {
                    format_ts_local(eff_ts, Utc::now())
                } else {
                    updated_fmt
                };
                if let Some(indices) = linked_codex.get(id) {
                    for &idx in indices {
                        if eff_ts > entries[idx].sort_ts {
                            entries[idx].sort_ts = eff_ts;
                            entries[idx].updated_at = eff_fmt.clone();
                        }
                        if let Some(ws) = codex_workspaces.get(id) {
                            let norm = normalize_workspace_path(ws);
                            if !entries[idx].workspaces.contains(&norm) {
                                entries[idx].workspaces.push(norm);
                            }
                        }
                        if entries[idx].title == "Новый чат" && !title.is_empty() {
                            entries[idx].title = title.clone();
                        }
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

    let warning = match load_chat_meta_from(&paths.meta_path) {
        Ok(meta) => {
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
            None
        }
        Err(e) => Some(format!("{e}; исходный файл сохранён без изменений")),
    };

    entries.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.sort_ts.cmp(&a.sort_ts))
    });
    ChatListLoad {
        items: entries,
        warning,
    }
}
