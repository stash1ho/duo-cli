use crate::types::ChatListEntry;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ChatMetaStore {
    pub pinned: HashSet<String>,
    pub custom_titles: HashMap<String, String>,
    pub hidden: HashSet<String>,
}

fn chat_meta_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("duo")
        .join("chat_meta.json")
}

pub(super) fn load_chat_meta_from(path: &Path) -> ChatMetaStore {
    let Ok(raw) = fs::read_to_string(path) else {
        return ChatMetaStore::default();
    };
    serde_json::from_str::<ChatMetaStore>(&raw).unwrap_or_default()
}

pub(crate) fn load_chat_meta() -> ChatMetaStore {
    load_chat_meta_from(&chat_meta_path())
}

pub(super) fn save_chat_meta_to(path: &Path, meta: &ChatMetaStore) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = serde_json::to_string_pretty(meta).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, body)?;
    fs::rename(&tmp, path)
}

pub(crate) fn save_chat_meta(meta: &ChatMetaStore) -> std::io::Result<()> {
    save_chat_meta_to(&chat_meta_path(), meta)
}

pub(crate) fn chat_entry_key(entry: &ChatListEntry) -> String {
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
