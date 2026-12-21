#[cfg(test)]
use super::commands::{op_label, TestHook};
use super::commands::{
    CoalescedReceiver, CoordinatorShared, FlushMode, HistoryCommand, StorePaths,
};
use crate::store::history::save_input_history_to;
use crate::store::metadata::{load_chat_meta_from, save_chat_meta_to};
use crate::store::threads::{
    collect_referenced_attachments, collect_referenced_external_sessions, delete_duo_thread_in,
    is_managed_attachment, load_duo_thread_from, normalize_attachment_key, save_thread_to_dir,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::sync::oneshot;

struct RecordedError {
    msg: String,
    seen_by_barrier: bool,
}

pub(super) struct WorkerState {
    pub(super) shared: CoordinatorShared,
    pub(super) expected_gen: u64,
    pub(super) deleted_threads: HashSet<String>,
    pub(super) pin_overrides: HashMap<String, bool>,
    pending_errors: Vec<RecordedError>,
}

impl WorkerState {
    pub(super) fn new(shared: CoordinatorShared, expected_gen: u64) -> Self {
        Self {
            shared,
            expected_gen,
            deleted_threads: HashSet::new(),
            pin_overrides: HashMap::new(),
            pending_errors: Vec::new(),
        }
    }

    fn record_error(&mut self, msg: String) {
        self.shared.emit_error(&msg);
        self.pending_errors.push(RecordedError {
            msg,
            seen_by_barrier: false,
        });
    }

    fn reply_flush(&mut self, reply: oneshot::Sender<Result<(), Vec<String>>>, mode: FlushMode) {
        let errs: Vec<String> = match mode {
            FlushMode::Barrier => self
                .pending_errors
                .iter()
                .filter(|e| !e.seen_by_barrier)
                .map(|e| e.msg.clone())
                .collect(),
            FlushMode::Acknowledge => self.pending_errors.iter().map(|e| e.msg.clone()).collect(),
        };
        let res = if errs.is_empty() { Ok(()) } else { Err(errs) };
        if reply.send(res).is_ok() {
            match mode {
                FlushMode::Barrier => {
                    for e in &mut self.pending_errors {
                        e.seen_by_barrier = true;
                    }
                }
                FlushMode::Acknowledge => {
                    self.pending_errors.clear();
                }
            }
        }
    }

    fn reply_shutdown(&mut self, reply: oneshot::Sender<Result<(), Vec<String>>>) {
        self.reply_flush(reply, FlushMode::Acknowledge);
    }
}

fn push_unique(vec: &mut Vec<String>, id: String) {
    if !vec.iter().any(|existing| existing == &id) {
        vec.push(id);
    }
}

pub(super) fn execute_sync_command(
    paths: &StorePaths,
    deleted_threads: &mut HashSet<String>,
    pin_overrides: &mut HashMap<String, bool>,
    cmd: HistoryCommand,
    #[cfg(test)] hook: Option<&TestHook>,
) -> Vec<String> {
    #[cfg(test)]
    if let (Some(h), Some(label)) = (hook, op_label(&cmd)) {
        h(&label);
    }

    let mut errors = Vec::new();
    match cmd {
        HistoryCommand::SaveThread(t) => {
            if deleted_threads.contains(&t.id) {
                return errors;
            }
            let key = format!("duo:{}", t.id);
            let mut new_title: Option<String> = None;
            let mut new_pinned: Option<bool> = None;
            match load_chat_meta_from(&paths.meta_path) {
                Ok(meta) => {
                    if let Some(custom_title) = meta.custom_titles.get(&key) {
                        if !custom_title.trim().is_empty() && custom_title != &t.title {
                            new_title = Some(custom_title.clone());
                        }
                    }
                    let target_pin = pin_overrides
                        .get(&key)
                        .copied()
                        .unwrap_or_else(|| meta.pinned.contains(&key));
                    if target_pin && !t.pinned {
                        new_pinned = Some(true);
                    } else if pin_overrides.contains_key(&key) && target_pin != t.pinned {
                        new_pinned = Some(target_pin);
                    }
                }
                Err(e) => {
                    errors.push(format!("{e}; исходный файл метаданных не перезаписан"));
                    if let Some(&pin) = pin_overrides.get(&key) {
                        if pin != t.pinned {
                            new_pinned = Some(pin);
                        }
                    }
                }
            }
            let save_res = if new_title.is_some() || new_pinned.is_some() {
                let mut owned = Arc::unwrap_or_clone(t);
                if let Some(title) = new_title {
                    owned.title = title;
                }
                if let Some(pin) = new_pinned {
                    owned.pinned = pin;
                }
                save_thread_to_dir(&paths.threads_dir, &owned)
            } else {
                save_thread_to_dir(&paths.threads_dir, &t)
            };
            if let Err(e) = save_res {
                errors.push(format!("Ошибка сохранения чата: {e}"));
            }
        }
        HistoryCommand::DeleteChat {
            entry_key,
            duo_thread_id,
            agy_id,
            codex_id,
        } => {
            let mut linked_agy_ids = Vec::new();
            let mut linked_codex_ids = Vec::new();
            let mut candidate_attachments = Vec::new();
            if let Some(ref aid) = agy_id {
                push_unique(&mut linked_agy_ids, aid.clone());
            }
            if let Some(ref cid) = codex_id {
                push_unique(&mut linked_codex_ids, cid.clone());
            }
            if let Some(ref did) = duo_thread_id {
                if let Some(existing) = load_duo_thread_from(&paths.threads_dir, did) {
                    if let Some(aid) = existing.agy_session_id {
                        push_unique(&mut linked_agy_ids, aid);
                    }
                    if let Some(cid) = existing.codex_session_id {
                        push_unique(&mut linked_codex_ids, cid);
                    }
                    for img in existing.messages.iter().flat_map(|m| m.images.iter()) {
                        if is_managed_attachment(&paths.attachments_dir, img) {
                            push_unique(&mut candidate_attachments, img.clone());
                        }
                    }
                }
                if let Err(e) = delete_duo_thread_in(&paths.threads_dir, did) {
                    errors.push(format!("Ошибка удаления чата: {e}"));
                    return errors;
                }
                deleted_threads.insert(did.clone());
                pin_overrides.remove(&format!("duo:{did}"));
                if !candidate_attachments.is_empty() {
                    let still_refs = collect_referenced_attachments(
                        &paths.threads_dir,
                        &paths.attachments_dir,
                        deleted_threads,
                    );
                    for cand in candidate_attachments {
                        let key = normalize_attachment_key(&paths.attachments_dir, &cand);
                        if !still_refs.contains(&key)
                            && is_managed_attachment(&paths.attachments_dir, &cand)
                        {
                            let _ = crate::store::remove_file_if_exists(Path::new(&cand));
                        }
                    }
                }
            }
            let mut meta = match load_chat_meta_from(&paths.meta_path) {
                Ok(meta) => meta,
                Err(e) => {
                    errors.push(format!("{e}; исходный файл метаданных не перезаписан"));
                    return errors;
                }
            };
            let original = meta.clone();
            meta.pinned.remove(&entry_key);
            meta.custom_titles.remove(&entry_key);
            if duo_thread_id.is_some() {
                meta.hidden.remove(&entry_key);
                if !linked_agy_ids.is_empty() || !linked_codex_ids.is_empty() {
                    let (still_agy, still_codex) =
                        collect_referenced_external_sessions(&paths.threads_dir, deleted_threads);
                    for aid in linked_agy_ids {
                        if !still_agy.contains(&aid) {
                            meta.hidden.insert(format!("agy:{aid}"));
                        }
                    }
                    for cid in linked_codex_ids {
                        if !still_codex.contains(&cid) {
                            meta.hidden.insert(format!("codex:{cid}"));
                        }
                    }
                }
            } else {
                meta.hidden.insert(entry_key);
                if let Some(aid) = agy_id {
                    meta.hidden.insert(format!("agy:{aid}"));
                }
                if let Some(cid) = codex_id {
                    meta.hidden.insert(format!("codex:{cid}"));
                }
            }
            if meta != original {
                if let Err(e) = save_chat_meta_to(&paths.meta_path, &meta) {
                    errors.push(format!("Ошибка сохранения метаданных чата: {e}"));
                }
            }
        }
        HistoryCommand::RenameChat {
            entry_key,
            duo_thread_id,
            new_title,
        } => {
            match load_chat_meta_from(&paths.meta_path) {
                Ok(mut meta) => {
                    meta.custom_titles.insert(entry_key, new_title.clone());
                    if let Err(e) = save_chat_meta_to(&paths.meta_path, &meta) {
                        errors.push(format!("Ошибка сохранения метаданных чата: {e}"));
                    }
                }
                Err(e) => {
                    errors.push(format!("{e}; исходный файл метаданных не перезаписан"));
                }
            }
            if let Some(ref did) = duo_thread_id {
                if !deleted_threads.contains(did) {
                    if let Some(mut t) = load_duo_thread_from(&paths.threads_dir, did) {
                        t.title = new_title;
                        if let Err(e) = save_thread_to_dir(&paths.threads_dir, &t) {
                            errors.push(format!("Ошибка сохранения названия чата: {e}"));
                        }
                    }
                }
            }
        }
        HistoryCommand::SetPinned {
            entry_key,
            duo_thread_id,
            pinned,
        } => {
            pin_overrides.insert(entry_key.clone(), pinned);
            match load_chat_meta_from(&paths.meta_path) {
                Ok(mut meta) => {
                    if pinned {
                        meta.pinned.insert(entry_key);
                    } else {
                        meta.pinned.remove(&entry_key);
                    }
                    if let Err(e) = save_chat_meta_to(&paths.meta_path, &meta) {
                        errors.push(format!("Ошибка сохранения метаданных чата: {e}"));
                    }
                }
                Err(e) => {
                    errors.push(format!("{e}; исходный файл метаданных не перезаписан"));
                }
            }
            if let Some(ref did) = duo_thread_id {
                if !deleted_threads.contains(did) {
                    if let Some(mut t) = load_duo_thread_from(&paths.threads_dir, did) {
                        t.pinned = pinned;
                        if let Err(e) = save_thread_to_dir(&paths.threads_dir, &t) {
                            errors.push(format!("Ошибка сохранения закрепления чата: {e}"));
                        }
                    }
                }
            }
        }
        HistoryCommand::SaveInputHistory { prompt, bash } => {
            if let Err(e) = save_input_history_to(&paths.history_path, &prompt, &bash) {
                errors.push(format!("Ошибка сохранения истории ввода: {e}"));
            }
        }
        HistoryCommand::Flush { .. } | HistoryCommand::Shutdown(_) => {}
    }
    errors
}

pub(super) async fn run_history_worker(mut rx: CoalescedReceiver, mut state: WorkerState) {
    while let Some(batch) = rx.recv_batch().await {
        for env in batch {
            match env.cmd {
                HistoryCommand::Flush { reply, mode } => {
                    state.reply_flush(reply, mode);
                }
                HistoryCommand::Shutdown(reply) => {
                    state.reply_shutdown(reply);
                    return;
                }
                other => {
                    let shared = state.shared.clone();
                    let expected_gen = state.expected_gen;
                    let mut deleted = state.deleted_threads.clone();
                    let mut pins = state.pin_overrides.clone();
                    let res = tokio::task::spawn_blocking(move || {
                        #[cfg(test)]
                        let label = op_label(&other);
                        #[cfg(test)]
                        if let (Some(h), Some(ref lbl)) = (&shared.hook, &label) {
                            h(&format!("before_lock:{lbl}"));
                        }
                        let _io_guard = shared.io_gate.lock().unwrap_or_else(|e| e.into_inner());
                        if shared.generation.load(Ordering::Acquire) != expected_gen {
                            #[cfg(test)]
                            if let (Some(h), Some(ref lbl)) = (&shared.hook, &label) {
                                h(&format!("skipped_stale:{lbl}"));
                            }
                            return (deleted, pins, Vec::new());
                        }
                        let errs = execute_sync_command(
                            &shared.paths,
                            &mut deleted,
                            &mut pins,
                            other,
                            #[cfg(test)]
                            shared.hook.as_ref(),
                        );
                        (deleted, pins, errs)
                    })
                    .await;
                    match res {
                        Ok((deleted, pins, errs)) => {
                            state.deleted_threads = deleted;
                            state.pin_overrides = pins;
                            for err in errs {
                                state.record_error(err);
                            }
                        }
                        Err(join_err) => {
                            state.record_error(format!(
                                "Сбой задачи сохранения истории: {join_err}"
                            ));
                        }
                    }
                    if env.seq > 0
                        && state.shared.generation.load(Ordering::Acquire) == state.expected_gen
                    {
                        state.shared.completed_seq.store(env.seq, Ordering::Release);
                    }
                }
            }
        }
    }
}
