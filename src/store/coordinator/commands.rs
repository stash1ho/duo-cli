use crate::types::DuoThread;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;

pub(super) type ErrorCallback = Arc<dyn Fn(String) + Send + Sync>;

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

/// Shared synchronization and error-reporting state between `HistoryStore` and its worker.
#[derive(Clone)]
pub(super) struct CoordinatorShared {
    pub(super) paths: StorePaths,
    pub(super) completed_seq: Arc<AtomicU64>,
    pub(super) io_gate: Arc<Mutex<()>>,
    pub(super) generation: Arc<AtomicU64>,
    pub(super) on_error: Option<ErrorCallback>,
    #[cfg(test)]
    pub(super) hook: Option<TestHook>,
}

impl CoordinatorShared {
    pub(super) fn emit_error(&self, msg: &str) {
        if let Some(ref cb) = self.on_error {
            cb(msg.to_string());
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FlushMode {
    Barrier,
    #[cfg_attr(not(test), allow(dead_code))]
    Acknowledge,
}

pub(super) enum HistoryCommand {
    SaveThread(DuoThread),
    DeleteChat {
        entry_key: String,
        duo_thread_id: Option<String>,
        agy_id: Option<String>,
        codex_id: Option<String>,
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
    Flush {
        reply: oneshot::Sender<Result<(), Vec<String>>>,
        mode: FlushMode,
    },
    Shutdown(oneshot::Sender<Result<(), Vec<String>>>),
}

pub(super) struct Envelope {
    pub(super) seq: u64,
    pub(super) cmd: HistoryCommand,
}

#[derive(Clone)]
pub(super) enum ReplayOp {
    SaveThread(DuoThread),
    DeleteChat {
        entry_key: String,
        duo_thread_id: Option<String>,
        agy_id: Option<String>,
        codex_id: Option<String>,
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
    pub(super) fn to_command(&self) -> HistoryCommand {
        match self {
            Self::SaveThread(t) => HistoryCommand::SaveThread(t.clone()),
            Self::DeleteChat {
                entry_key,
                duo_thread_id,
                agy_id,
                codex_id,
            } => HistoryCommand::DeleteChat {
                entry_key: entry_key.clone(),
                duo_thread_id: duo_thread_id.clone(),
                agy_id: agy_id.clone(),
                codex_id: codex_id.clone(),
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

    pub(super) fn touches_thread(&self, thread_id: &str) -> bool {
        match self {
            Self::SaveThread(t) => t.id == thread_id,
            Self::DeleteChat { duo_thread_id, .. }
            | Self::RenameChat { duo_thread_id, .. }
            | Self::SetPinned { duo_thread_id, .. } => duo_thread_id.as_deref() == Some(thread_id),
            Self::SaveInputHistory { .. } => false,
        }
    }
}

#[cfg(test)]
pub(super) fn op_label(cmd: &HistoryCommand) -> Option<String> {
    match cmd {
        HistoryCommand::SaveThread(t) => Some(format!("save:{}", t.id)),
        HistoryCommand::DeleteChat { entry_key, .. } => Some(format!("delete:{entry_key}")),
        HistoryCommand::RenameChat { entry_key, .. } => Some(format!("rename:{entry_key}")),
        HistoryCommand::SetPinned { entry_key, .. } => Some(format!("pin:{entry_key}")),
        HistoryCommand::SaveInputHistory { .. } => Some("history".to_string()),
        HistoryCommand::Flush { .. } | HistoryCommand::Shutdown(_) => None,
    }
}

pub(super) fn command_touches_thread(cmd: &HistoryCommand, thread_id: &str) -> bool {
    match cmd {
        HistoryCommand::SaveThread(t) => t.id == thread_id,
        HistoryCommand::DeleteChat { duo_thread_id, .. }
        | HistoryCommand::RenameChat { duo_thread_id, .. }
        | HistoryCommand::SetPinned { duo_thread_id, .. } => {
            duo_thread_id.as_deref() == Some(thread_id)
        }
        HistoryCommand::SaveInputHistory { .. }
        | HistoryCommand::Flush { .. }
        | HistoryCommand::Shutdown(_) => false,
    }
}
