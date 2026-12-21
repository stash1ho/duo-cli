mod coordinator;
mod export;
mod history;
mod merge;
mod metadata;
mod models;
mod native;
#[cfg(test)]
mod tests;
mod threads;
mod workspaces;

use std::fs;
use std::path::Path;

pub(crate) use coordinator::{HistoryStore, StorePaths};
pub(crate) use export::save_thread_export;
pub(crate) use history::load_input_history;
pub(crate) use merge::sync_thread_with_native;
pub(crate) use metadata::chat_entry_key;
pub(crate) use models::{
    compose_agy_model_id, default_agy_role_effort, fallback_agy_models, is_agy_orchestrator_model,
    load_agy_models, load_codex_models, resolve_agy_orchestrator_acp_id, split_agy_model_effort,
    AGY_ORCHESTRATOR_MODEL_ID,
};
pub(crate) use native::{load_native_agy_messages, load_native_codex_messages};
pub(crate) use threads::{fork_thread, is_empty_thread, list_all_chats_in};
#[cfg(test)]
pub(crate) fn save_thread_to_dir(
    dir: &Path,
    thread: &crate::types::DuoThread,
) -> std::io::Result<()> {
    threads::save_thread_to_dir(dir, thread)
}
#[cfg(test)]
pub(crate) fn load_duo_thread_from(dir: &Path, id: &str) -> Option<crate::types::DuoThread> {
    threads::load_duo_thread_from(dir, id)
}
pub(crate) use workspaces::normalize_workspace_path;

/// Atomically replace `path` using a unique sibling temp file and clean it up on failure.
pub(super) fn write_file_atomic(path: &Path, body: &[u8]) -> std::io::Result<()> {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    fs::create_dir_all(parent)?;
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("file");
    let tmp = parent.join(format!(".{name}.{}.tmp", uuid::Uuid::new_v4()));
    if let Err(e) = fs::write(&tmp, body) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// Remove `path` treating `NotFound` as success while propagating all other I/O errors.
pub(super) fn remove_file_if_exists(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}
