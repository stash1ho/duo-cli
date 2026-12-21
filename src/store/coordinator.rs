use crate::store::history::save_input_history_to;
use crate::store::metadata::{load_chat_meta_from, save_chat_meta_to};
use crate::store::threads::{delete_duo_thread_in, load_duo_thread_from, save_thread_to_dir};
use crate::types::{ChatListEntry, DuoThread};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};

pub(crate) type ErrorCallback = Arc<dyn Fn(String) + Send + Sync>;

#[cfg(test)]
pub(crate) type TestHook = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Debug, Clone)]
pub(crate) struct StorePaths {
    pub(crate) threads_dir: PathBuf,
    pub(crate) meta_path: PathBuf,
    pub(crate) history_path: PathBuf,
}

impl StorePaths {
    pub(crate) fn default_paths() -> Self {
        let base = dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("duo");
        Self::in_dir(&base)
    }

    pub(crate) fn in_dir(root: &Path) -> Self {
        Self {
            threads_dir: root.join("threads"),
            meta_path: root.join("chat_meta.json"),
            history_path: root.join("history.json"),
        }
    }
}

enum HistoryCommand {
    SaveThread(DuoThread),
    DeleteChat {
        entry_key: String,
        duo_thread_id: Option<String>,
        hide_in_meta: bool,
    },
    RenameChat {
        entry_key: String,
        duo_thread_id: Option<String>,
        new_title: String,
    },
    SetPinned {
        entry_key: String,
        duo_thread_id: Option<String>,
        pinned: bool,
    },
    SaveInputHistory {
        prompt: Vec<String>,
        bash: Vec<String>,
    },
    Flush(oneshot::Sender<Result<(), Vec<String>>>),
    Shutdown(oneshot::Sender<Result<(), Vec<String>>>),
}

struct Envelope {
    seq: u64,
    cmd: HistoryCommand,
}

#[derive(Clone)]
enum ReplayOp {
    SaveThread(DuoThread),
    DeleteChat {
        entry_key: String,
        duo_thread_id: Option<String>,
        hide_in_meta: bool,
    },
    RenameChat {
        entry_key: String,
        duo_thread_id: Option<String>,
        new_title: String,
    },
    SetPinned {
        entry_key: String,
        duo_thread_id: Option<String>,
        pinned: bool,
    },
    SaveInputHistory {
        prompt: Vec<String>,
        bash: Vec<String>,
    },
}

impl ReplayOp {
    fn to_command(&self) -> HistoryCommand {
        match self {
            Self::SaveThread(t) => HistoryCommand::SaveThread(t.clone()),
            Self::DeleteChat {
                entry_key,
                duo_thread_id,
                hide_in_meta,
            } => HistoryCommand::DeleteChat {
                entry_key: entry_key.clone(),
                duo_thread_id: duo_thread_id.clone(),
                hide_in_meta: *hide_in_meta,
            },
            Self::RenameChat {
                entry_key,
                duo_thread_id,
                new_title,
            } => HistoryCommand::RenameChat {
                entry_key: entry_key.clone(),
                duo_thread_id: duo_thread_id.clone(),
                new_title: new_title.clone(),
            },
            Self::SetPinned {
                entry_key,
                duo_thread_id,
                pinned,
            } => HistoryCommand::SetPinned {
                entry_key: entry_key.clone(),
                duo_thread_id: duo_thread_id.clone(),
                pinned: *pinned,
            },
            Self::SaveInputHistory { prompt, bash } => HistoryCommand::SaveInputHistory {
                prompt: prompt.clone(),
                bash: bash.clone(),
            },
        }
    }

    fn touches_thread(&self, thread_id: &str) -> bool {
        match self {
            Self::SaveThread(t) => t.id == thread_id,
            Self::DeleteChat { duo_thread_id, .. }
            | Self::RenameChat { duo_thread_id, .. }
            | Self::SetPinned { duo_thread_id, .. } => duo_thread_id.as_deref() == Some(thread_id),
            Self::SaveInputHistory { .. } => false,
        }
    }
}

/// Cloneable barrier handle allowing async chat-list loaders to flush pending ops before reading.
#[derive(Clone)]
pub(crate) struct HistoryFlushHandle {
    tx: Option<mpsc::UnboundedSender<Envelope>>,
}

impl HistoryFlushHandle {
    pub(crate) async fn flush(&self) {
        let Some(ref tx) = self.tx else {
            return;
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        if tx
            .send(Envelope {
                seq: 0,
                cmd: HistoryCommand::Flush(reply_tx),
            })
            .is_ok()
        {
            let _ = reply_rx.await;
        }
    }
}

struct WorkerState {
    paths: StorePaths,
    deleted_threads: HashSet<String>,
    pin_overrides: HashMap<String, bool>,
    pending_errors: Vec<String>,
    completed_seq: Arc<AtomicU64>,
    on_error: Option<ErrorCallback>,
    #[cfg(test)]
    hook: Option<TestHook>,
}

impl WorkerState {
    fn record_error(&mut self, msg: String) {
        if let Some(ref cb) = self.on_error {
            cb(msg.clone());
        }
        self.pending_errors.push(msg);
    }

    fn take_result(&mut self) -> Result<(), Vec<String>> {
        if self.pending_errors.is_empty() {
            Ok(())
        } else {
            Err(std::mem::take(&mut self.pending_errors))
        }
    }
}

#[cfg(test)]
fn op_label(cmd: &HistoryCommand) -> Option<String> {
    match cmd {
        HistoryCommand::SaveThread(t) => Some(format!("save:{}", t.id)),
        HistoryCommand::DeleteChat { entry_key, .. } => Some(format!("delete:{entry_key}")),
        HistoryCommand::RenameChat { entry_key, .. } => Some(format!("rename:{entry_key}")),
        HistoryCommand::SetPinned { entry_key, .. } => Some(format!("pin:{entry_key}")),
        HistoryCommand::SaveInputHistory { .. } => Some("history".to_string()),
        HistoryCommand::Flush(_) | HistoryCommand::Shutdown(_) => None,
    }
}

fn command_touches_thread(cmd: &HistoryCommand, thread_id: &str) -> bool {
    match cmd {
        HistoryCommand::SaveThread(t) => t.id == thread_id,
        HistoryCommand::DeleteChat { duo_thread_id, .. }
        | HistoryCommand::RenameChat { duo_thread_id, .. }
        | HistoryCommand::SetPinned { duo_thread_id, .. } => {
            duo_thread_id.as_deref() == Some(thread_id)
        }
        HistoryCommand::SaveInputHistory { .. }
        | HistoryCommand::Flush(_)
        | HistoryCommand::Shutdown(_) => false,
    }
}

fn coalesce_batch(raw: Vec<Envelope>) -> Vec<Envelope> {
    let mut out: Vec<Envelope> = Vec::with_capacity(raw.len());
    let mut segment_start = 0usize;

    for env in raw {
        match &env.cmd {
            HistoryCommand::Flush(_) | HistoryCommand::Shutdown(_) => {
                out.push(env);
                segment_start = out.len();
            }
            HistoryCommand::SaveThread(new_t) => {
                let mut remove_idx = None;
                for idx in (segment_start..out.len()).rev() {
                    if !command_touches_thread(&out[idx].cmd, &new_t.id) {
                        continue;
                    }
                    if matches!(out[idx].cmd, HistoryCommand::SaveThread(_)) {
                        remove_idx = Some(idx);
                    }
                    break;
                }
                if let Some(idx) = remove_idx {
                    out.remove(idx);
                }
                out.push(env);
            }
            HistoryCommand::DeleteChat {
                duo_thread_id: Some(ref id),
                ..
            } => {
                let mut i = segment_start;
                while i < out.len() {
                    if matches!(&out[i].cmd, HistoryCommand::SaveThread(old) if old.id == *id) {
                        out.remove(i);
                    } else {
                        i += 1;
                    }
                }
                out.push(env);
            }
            HistoryCommand::SaveInputHistory { .. } => {
                let mut i = segment_start;
                while i < out.len() {
                    if matches!(out[i].cmd, HistoryCommand::SaveInputHistory { .. }) {
                        out.remove(i);
                    } else {
                        i += 1;
                    }
                }
                out.push(env);
            }
            HistoryCommand::DeleteChat {
                duo_thread_id: None,
                ..
            }
            | HistoryCommand::RenameChat { .. }
            | HistoryCommand::SetPinned { .. } => out.push(env),
        }
    }

    out
}

fn push_pending_op(pending: &mut VecDeque<(u64, ReplayOp)>, seq: u64, op: ReplayOp) {
    match &op {
        ReplayOp::SaveThread(new_t) => {
            let mut remove_idx = None;
            for idx in (0..pending.len()).rev() {
                if !pending[idx].1.touches_thread(&new_t.id) {
                    continue;
                }
                if matches!(pending[idx].1, ReplayOp::SaveThread(_)) {
                    remove_idx = Some(idx);
                }
                break;
            }
            if let Some(idx) = remove_idx {
                pending.remove(idx);
            }
            pending.push_back((seq, op));
        }
        ReplayOp::DeleteChat {
            duo_thread_id: Some(ref id),
            ..
        } => {
            pending.retain(
                |(_, existing)| !matches!(existing, ReplayOp::SaveThread(old) if old.id == *id),
            );
            pending.push_back((seq, op));
        }
        ReplayOp::SaveInputHistory { .. } => {
            pending.retain(|(_, existing)| !matches!(existing, ReplayOp::SaveInputHistory { .. }));
            pending.push_back((seq, op));
        }
        ReplayOp::DeleteChat {
            duo_thread_id: None,
            ..
        }
        | ReplayOp::RenameChat { .. }
        | ReplayOp::SetPinned { .. } => pending.push_back((seq, op)),
    }
}

fn execute_sync_command(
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
        HistoryCommand::SaveThread(mut t) => {
            if deleted_threads.contains(&t.id) {
                return errors;
            }
            let key = format!("duo:{}", t.id);
            let meta = load_chat_meta_from(&paths.meta_path);
            if let Some(custom_title) = meta.custom_titles.get(&key) {
                if !custom_title.trim().is_empty() {
                    t.title = custom_title.clone();
                }
            }
            if let Some(&pin) = pin_overrides.get(&key) {
                t.pinned = pin;
            } else if meta.pinned.contains(&key) {
                t.pinned = true;
            }
            if let Err(e) = save_thread_to_dir(&paths.threads_dir, &t) {
                errors.push(format!("Ошибка сохранения чата: {e}"));
            }
        }
        HistoryCommand::DeleteChat {
            entry_key,
            duo_thread_id,
            hide_in_meta,
        } => {
            if let Some(ref did) = duo_thread_id {
                deleted_threads.insert(did.clone());
                pin_overrides.remove(&format!("duo:{did}"));
                if let Err(e) = delete_duo_thread_in(&paths.threads_dir, did) {
                    errors.push(format!("Ошибка удаления чата: {e}"));
                }
            }
            let mut meta = load_chat_meta_from(&paths.meta_path);
            meta.pinned.remove(&entry_key);
            meta.custom_titles.remove(&entry_key);
            if hide_in_meta {
                meta.hidden.insert(entry_key);
            }
            if let Err(e) = save_chat_meta_to(&paths.meta_path, &meta) {
                errors.push(format!("Ошибка сохранения метаданных чата: {e}"));
            }
        }
        HistoryCommand::RenameChat {
            entry_key,
            duo_thread_id,
            new_title,
        } => {
            let mut meta = load_chat_meta_from(&paths.meta_path);
            meta.custom_titles.insert(entry_key, new_title.clone());
            if let Err(e) = save_chat_meta_to(&paths.meta_path, &meta) {
                errors.push(format!("Ошибка сохранения метаданных чата: {e}"));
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
            let mut meta = load_chat_meta_from(&paths.meta_path);
            if pinned {
                meta.pinned.insert(entry_key);
            } else {
                meta.pinned.remove(&entry_key);
            }
            if let Err(e) = save_chat_meta_to(&paths.meta_path, &meta) {
                errors.push(format!("Ошибка сохранения метаданных чата: {e}"));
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
        HistoryCommand::Flush(_) | HistoryCommand::Shutdown(_) => {}
    }
    errors
}

async fn run_history_worker(mut rx: mpsc::UnboundedReceiver<Envelope>, mut state: WorkerState) {
    while let Some(first) = rx.recv().await {
        let mut raw = vec![first];
        while let Ok(next) = rx.try_recv() {
            raw.push(next);
        }
        let batch = coalesce_batch(raw);
        for env in batch {
            match env.cmd {
                HistoryCommand::Flush(reply) => {
                    let _ = reply.send(state.take_result());
                }
                HistoryCommand::Shutdown(reply) => {
                    let _ = reply.send(state.take_result());
                    return;
                }
                other => {
                    let paths = state.paths.clone();
                    let mut deleted = state.deleted_threads.clone();
                    let mut pins = state.pin_overrides.clone();
                    #[cfg(test)]
                    let hook = state.hook.clone();
                    let res = tokio::task::spawn_blocking(move || {
                        let errs = execute_sync_command(
                            &paths,
                            &mut deleted,
                            &mut pins,
                            other,
                            #[cfg(test)]
                            hook.as_ref(),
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
                    if env.seq > 0 {
                        state.completed_seq.store(env.seq, Ordering::Release);
                    }
                }
            }
        }
    }
}

/// Single coordinated persistence handle guaranteeing causal order for threads, metadata, and history.
pub(crate) struct HistoryStore {
    paths: StorePaths,
    tx: Option<mpsc::UnboundedSender<Envelope>>,
    task: Option<tokio::task::JoinHandle<()>>,
    next_seq: u64,
    completed_seq: Arc<AtomicU64>,
    pending_ops: VecDeque<(u64, ReplayOp)>,
    deleted_ids: HashSet<String>,
    pin_overrides: HashMap<String, bool>,
    on_error: Option<ErrorCallback>,
    #[cfg(test)]
    hook: Option<TestHook>,
}

impl HistoryStore {
    pub(crate) fn new(
        paths: StorePaths,
        on_error: impl Fn(String) + Send + Sync + 'static,
    ) -> Self {
        Self::build(
            paths,
            Some(Arc::new(on_error)),
            true,
            #[cfg(test)]
            None,
        )
    }

    #[cfg(test)]
    pub(crate) fn new_sync(paths: StorePaths) -> Self {
        Self::build(paths, None, false, None)
    }

    #[cfg(test)]
    pub(crate) fn new_with_hook(
        paths: StorePaths,
        hook: Option<TestHook>,
        on_error: impl Fn(String) + Send + Sync + 'static,
    ) -> Self {
        Self::build(paths, Some(Arc::new(on_error)), true, hook)
    }

    fn build(
        paths: StorePaths,
        on_error: Option<ErrorCallback>,
        spawn_worker: bool,
        #[cfg(test)] hook: Option<TestHook>,
    ) -> Self {
        let completed_seq = Arc::new(AtomicU64::new(0));
        let (tx, task) = if spawn_worker {
            if let Ok(rt) = tokio::runtime::Handle::try_current() {
                let (stx, srx) = mpsc::unbounded_channel();
                let worker_state = WorkerState {
                    paths: paths.clone(),
                    deleted_threads: HashSet::new(),
                    pin_overrides: HashMap::new(),
                    pending_errors: Vec::new(),
                    completed_seq: completed_seq.clone(),
                    on_error: on_error.clone(),
                    #[cfg(test)]
                    hook: hook.clone(),
                };
                let task = rt.spawn(run_history_worker(srx, worker_state));
                (Some(stx), Some(task))
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };
        Self {
            paths,
            tx,
            task,
            next_seq: 0,
            completed_seq,
            pending_ops: VecDeque::new(),
            deleted_ids: HashSet::new(),
            pin_overrides: HashMap::new(),
            on_error,
            #[cfg(test)]
            hook,
        }
    }

    pub(crate) fn paths(&self) -> &StorePaths {
        &self.paths
    }

    pub(crate) fn flush_handle(&self) -> HistoryFlushHandle {
        HistoryFlushHandle {
            tx: self.tx.clone(),
        }
    }

    fn next_seq(&mut self) -> u64 {
        self.next_seq = self.next_seq.wrapping_add(1).max(1);
        self.next_seq
    }

    fn prune_completed(&mut self) {
        let done = self.completed_seq.load(Ordering::Acquire);
        while self
            .pending_ops
            .front()
            .is_some_and(|(seq, _)| *seq <= done)
        {
            self.pending_ops.pop_front();
        }
    }

    fn emit_error(&self, msg: &str) {
        if let Some(ref cb) = self.on_error {
            cb(msg.to_string());
        }
    }

    fn recover_pending_ops_sync(&mut self, reason: Option<&str>) -> Vec<String> {
        self.prune_completed();
        self.tx = None;
        let mut errors = Vec::new();
        if let Some(r) = reason {
            self.emit_error(r);
            errors.push(r.to_string());
        }
        while let Some((seq, op)) = self.pending_ops.pop_front() {
            let errs = execute_sync_command(
                &self.paths,
                &mut self.deleted_ids,
                &mut self.pin_overrides,
                op.to_command(),
                #[cfg(test)]
                self.hook.as_ref(),
            );
            for err in errs {
                self.emit_error(&err);
                errors.push(err);
            }
            self.completed_seq.store(seq, Ordering::Release);
        }
        errors
    }

    fn submit(&mut self, op: ReplayOp) -> Result<(), String> {
        self.prune_completed();
        match &op {
            ReplayOp::DeleteChat {
                duo_thread_id: Some(ref did),
                ..
            } => {
                self.deleted_ids.insert(did.clone());
                self.pin_overrides.remove(&format!("duo:{did}"));
            }
            ReplayOp::SetPinned {
                entry_key, pinned, ..
            } => {
                self.pin_overrides.insert(entry_key.clone(), *pinned);
            }
            _ => {}
        }
        let seq = self.next_seq();
        let cmd = op.to_command();
        push_pending_op(&mut self.pending_ops, seq, op);

        if let Some(ref tx) = self.tx {
            if tx.send(Envelope { seq, cmd }).is_err() {
                let errs = self.recover_pending_ops_sync(Some(
                    "Фоновый обработчик сохранения истории завершился неожиданно; выполнено резервное сохранение",
                ));
                return Err(errs.join("; "));
            }
            Ok(())
        } else {
            let errs = self.recover_pending_ops_sync(None);
            if errs.is_empty() {
                Ok(())
            } else {
                Err(errs.join("; "))
            }
        }
    }

    pub(crate) fn save_thread(&mut self, thread: DuoThread) -> Result<(), String> {
        self.submit(ReplayOp::SaveThread(thread))
    }

    pub(crate) fn delete_chat(
        &mut self,
        entry_key: String,
        duo_thread_id: Option<String>,
        hide_in_meta: bool,
    ) -> Result<(), String> {
        self.submit(ReplayOp::DeleteChat {
            entry_key,
            duo_thread_id,
            hide_in_meta,
        })
    }

    pub(crate) fn rename_chat(
        &mut self,
        entry_key: String,
        duo_thread_id: Option<String>,
        new_title: String,
    ) -> Result<(), String> {
        self.submit(ReplayOp::RenameChat {
            entry_key,
            duo_thread_id,
            new_title,
        })
    }

    pub(crate) fn set_pinned(
        &mut self,
        entry_key: String,
        duo_thread_id: Option<String>,
        pinned: bool,
    ) -> Result<(), String> {
        self.submit(ReplayOp::SetPinned {
            entry_key,
            duo_thread_id,
            pinned,
        })
    }

    pub(crate) fn save_input_history(
        &mut self,
        prompt: Vec<String>,
        bash: Vec<String>,
    ) -> Result<(), String> {
        self.submit(ReplayOp::SaveInputHistory { prompt, bash })
    }

    /// Read-your-own-writes load: returns pending snapshot + metadata overlays without blocking on disk flush.
    pub(crate) fn load_duo_thread(&mut self, id: &str) -> Option<DuoThread> {
        self.prune_completed();
        if self.deleted_ids.contains(id) {
            return None;
        }
        let key = format!("duo:{id}");
        let mut found_pending: Option<(u64, DuoThread)> = None;
        for (seq, op) in self.pending_ops.iter().rev() {
            if let ReplayOp::SaveThread(ref t) = op {
                if t.id == id {
                    found_pending = Some((*seq, t.clone()));
                    break;
                }
            }
        }
        let (base_seq, mut thread) = match found_pending {
            Some((seq, t)) => (seq, t),
            None => (0, load_duo_thread_from(&self.paths.threads_dir, id)?),
        };
        let meta = load_chat_meta_from(&self.paths.meta_path);
        if let Some(custom_title) = meta.custom_titles.get(&key) {
            if !custom_title.trim().is_empty() {
                thread.title = custom_title.clone();
            }
        }
        if let Some(&pin) = self.pin_overrides.get(&key) {
            thread.pinned = pin;
        } else if meta.pinned.contains(&key) {
            thread.pinned = true;
        }
        for (seq, op) in &self.pending_ops {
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

    pub(crate) fn reconcile_chat_list(&mut self, items: &mut Vec<ChatListEntry>) {
        self.prune_completed();
        items.retain(|e| {
            e.duo_thread_id
                .as_deref()
                .is_none_or(|did| !self.deleted_ids.contains(did))
        });
        for (_, op) in &self.pending_ops {
            match op {
                ReplayOp::DeleteChat { entry_key, .. } => {
                    items.retain(|e| crate::store::chat_entry_key(e) != *entry_key);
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

    #[cfg(test)]
    pub(crate) async fn flush(&mut self) -> Result<(), Vec<String>> {
        let Some(ref tx) = self.tx else {
            let errs = self.recover_pending_ops_sync(None);
            return if errs.is_empty() { Ok(()) } else { Err(errs) };
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        if tx
            .send(Envelope {
                seq: 0,
                cmd: HistoryCommand::Flush(reply_tx),
            })
            .is_err()
        {
            let errs = self.recover_pending_ops_sync(Some(
                "Фоновый обработчик сохранения истории завершился неожиданно; выполнено резервное сохранение",
            ));
            return Err(errs);
        }
        match reply_rx.await {
            Ok(res) => {
                self.prune_completed();
                res
            }
            Err(_) => {
                let errs = self.recover_pending_ops_sync(Some(
                    "Фоновый обработчик сохранения истории прервался до Flush; выполнено резервное сохранение",
                ));
                Err(errs)
            }
        }
    }

    pub(crate) async fn shutdown(&mut self) -> Result<(), Vec<String>> {
        let tx = self.tx.take();
        let task = self.task.take();
        let Some(tx) = tx else {
            let errs = self.recover_pending_ops_sync(None);
            return if errs.is_empty() { Ok(()) } else { Err(errs) };
        };

        let mut errors = Vec::new();
        let (reply_tx, reply_rx) = oneshot::channel();
        let send_ok = tx
            .send(Envelope {
                seq: 0,
                cmd: HistoryCommand::Shutdown(reply_tx),
            })
            .is_ok();
        drop(tx);

        let reply_res = if send_ok { Some(reply_rx.await) } else { None };
        let join_res = match task {
            Some(handle) => Some(handle.await),
            None => None,
        };

        let worker_failed =
            !send_ok || !matches!(reply_res, Some(Ok(_))) || matches!(join_res, Some(Err(_)));
        if let Some(Ok(Err(worker_errs))) = reply_res {
            errors.extend(worker_errs);
        }
        if worker_failed {
            let mut detail = String::from(
                "Фоновый обработчик сохранения истории завершился с ошибкой при выходе",
            );
            if let Some(Err(je)) = join_res {
                detail.push_str(&format!(": {je}"));
            }
            let recovered = self.recover_pending_ops_sync(Some(&detail));
            errors.extend(recovered);
        } else {
            self.prune_completed();
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    #[cfg(test)]
    pub(crate) async fn abort_worker_for_test(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
            let _ = task.await;
        }
    }

    #[cfg(test)]
    pub(crate) fn coalesce_for_test(ops: Vec<(u64, &str, Option<&str>)>) -> Vec<u64> {
        let envs: Vec<Envelope> = ops
            .into_iter()
            .map(|(seq, kind, id)| {
                let cmd = match kind {
                    "save" => {
                        let mut t = DuoThread::new("/tmp".into());
                        t.id = id.unwrap().to_string();
                        HistoryCommand::SaveThread(t)
                    }
                    "delete" => HistoryCommand::DeleteChat {
                        entry_key: format!("duo:{}", id.unwrap()),
                        duo_thread_id: id.map(str::to_string),
                        hide_in_meta: false,
                    },
                    "rename" => HistoryCommand::RenameChat {
                        entry_key: format!("duo:{}", id.unwrap()),
                        duo_thread_id: id.map(str::to_string),
                        new_title: "renamed".into(),
                    },
                    "pin" => HistoryCommand::SetPinned {
                        entry_key: format!("duo:{}", id.unwrap()),
                        duo_thread_id: id.map(str::to_string),
                        pinned: true,
                    },
                    "history" => HistoryCommand::SaveInputHistory {
                        prompt: vec!["p".into()],
                        bash: Vec::new(),
                    },
                    "flush" => {
                        let (tx, _rx) = oneshot::channel();
                        HistoryCommand::Flush(tx)
                    }
                    _ => unreachable!(),
                };
                Envelope { seq, cmd }
            })
            .collect();
        coalesce_batch(envs).into_iter().map(|e| e.seq).collect()
    }
}
