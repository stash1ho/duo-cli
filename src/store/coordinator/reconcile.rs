use super::commands::{CoordinatorShared, ReplayOp};
use super::recovery::prune_completed;
use crate::store::metadata::load_chat_meta_from;
use crate::store::threads::load_duo_thread_from;
use crate::types::{ChatListEntry, DuoThread};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::AtomicU64;

pub(super) fn load_duo_thread(
    shared: &CoordinatorShared,
    pending_ops: &mut VecDeque<(u64, ReplayOp)>,
    deleted_ids: &HashSet<String>,
    pin_overrides: &HashMap<String, bool>,
    id: &str,
) -> Option<DuoThread> {
    prune_completed(&shared.completed_seq, pending_ops);
    if deleted_ids.contains(id) {
        return None;
    }
    let key = format!("duo:{id}");
    let mut found_pending: Option<(u64, DuoThread)> = None;
    for (seq, op) in pending_ops.iter().rev() {
        if let ReplayOp::SaveThread(ref t) = op {
            if t.id == id {
                found_pending = Some((*seq, (**t).clone()));
                break;
            }
        }
    }
    let (base_seq, mut thread) = match found_pending {
        Some((seq, t)) => (seq, t),
        None => (0, load_duo_thread_from(&shared.paths.threads_dir, id)?),
    };
    match load_chat_meta_from(&shared.paths.meta_path) {
        Ok(meta) => {
            if let Some(custom_title) = meta.custom_titles.get(&key) {
                if !custom_title.trim().is_empty() {
                    thread.title = custom_title.clone();
                }
            }
            if let Some(&pin) = pin_overrides.get(&key) {
                thread.pinned = pin;
            } else if meta.pinned.contains(&key) {
                thread.pinned = true;
            }
        }
        Err(e) => {
            shared.emit_error(&format!("{e}; исходный файл метаданных не перезаписан"));
            if let Some(&pin) = pin_overrides.get(&key) {
                thread.pinned = pin;
            }
        }
    }
    for (seq, op) in pending_ops.iter() {
        if *seq <= base_seq {
            continue;
        }
        match op {
            ReplayOp::RenameChat {
                duo_thread_id: Some(ref did),
                new_title,
                ..
            } if did == id => thread.title = new_title.clone(),
            ReplayOp::SetPinned {
                duo_thread_id: Some(ref did),
                pinned,
                ..
            } if did == id => thread.pinned = *pinned,
            ReplayOp::DeleteChat {
                duo_thread_id: Some(ref did),
                ..
            } if did == id => return None,
            _ => {}
        }
    }
    Some(thread)
}

pub(super) fn reconcile_chat_list(
    completed_seq: &AtomicU64,
    pending_ops: &mut VecDeque<(u64, ReplayOp)>,
    deleted_ids: &HashSet<String>,
    items: &mut Vec<ChatListEntry>,
) {
    prune_completed(completed_seq, pending_ops);
    items.retain(|e| {
        e.duo_thread_id
            .as_deref()
            .is_none_or(|did| !deleted_ids.contains(did))
    });
    for (_, op) in pending_ops.iter() {
        if let ReplayOp::DeleteChat { entry_key, .. } = op {
            items.retain(|e| crate::store::chat_entry_key(e) != *entry_key);
        }
    }

    let mut surviving_agy = HashSet::new();
    let mut surviving_codex = HashSet::new();
    for e in items.iter() {
        if e.duo_thread_id.is_some() {
            if let Some(ref aid) = e.agy_id {
                surviving_agy.insert(aid.clone());
            }
            if let Some(ref cid) = e.codex_id {
                surviving_codex.insert(cid.clone());
            }
        }
    }

    for (_, op) in pending_ops.iter() {
        match op {
            ReplayOp::DeleteChat {
                agy_id, codex_id, ..
            } => {
                if let Some(aid) = agy_id {
                    if !surviving_agy.contains(aid) {
                        items.retain(|e| {
                            !(e.duo_thread_id.is_none()
                                && e.agy_id.as_deref() == Some(aid.as_str()))
                        });
                    }
                }
                if let Some(cid) = codex_id {
                    if !surviving_codex.contains(cid) {
                        items.retain(|e| {
                            !(e.duo_thread_id.is_none()
                                && e.codex_id.as_deref() == Some(cid.as_str()))
                        });
                    }
                }
            }
            ReplayOp::RenameChat {
                entry_key,
                new_title,
                ..
            } => {
                for e in items.iter_mut() {
                    if crate::store::chat_entry_key(e) == *entry_key {
                        e.title = new_title.clone();
                    }
                }
            }
            ReplayOp::SetPinned {
                entry_key, pinned, ..
            } => {
                for e in items.iter_mut() {
                    if crate::store::chat_entry_key(e) == *entry_key {
                        e.pinned = *pinned;
                    }
                }
            }
            ReplayOp::SaveThread(_) | ReplayOp::SaveInputHistory { .. } => {}
        }
    }
    items.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.sort_ts.cmp(&a.sort_ts))
    });
}
