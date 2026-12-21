use crate::store::write_file_atomic;
use crate::types::ChatListEntry;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ChatMetaStore {
    pub pinned: HashSet<String>,
    pub custom_titles: HashMap<String, String>,
    pub hidden: HashSet<String>,
}

#[derive(Debug)]
pub(crate) enum ChatMetaLoadError {
    PermissionDenied {
        path: PathBuf,
        source: io::Error,
    },
    Io {
        path: PathBuf,
        source: io::Error,
    },
    Corrupt {
        path: PathBuf,
        source: serde_json::Error,
    },
}

impl fmt::Display for ChatMetaLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PermissionDenied { path, source } => {
                write!(
                    f,
                    "Нет прав доступа к файлу метаданных чатов ({}): {source}",
                    path.display()
                )
            }
            Self::Io { path, source } => {
                write!(
                    f,
                    "Ошибка чтения файла метаданных чатов ({}): {source}",
                    path.display()
                )
            }
            Self::Corrupt { path, source } => {
                write!(
                    f,
                    "Файл метаданных чатов повреждён ({}): {source}",
                    path.display()
                )
            }
        }
    }
}

impl std::error::Error for ChatMetaLoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::PermissionDenied { source, .. } | Self::Io { source, .. } => Some(source),
            Self::Corrupt { source, .. } => Some(source),
        }
    }
}

pub(super) fn load_chat_meta_from(path: &Path) -> Result<ChatMetaStore, ChatMetaLoadError> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(ChatMetaStore::default()),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            return Err(ChatMetaLoadError::PermissionDenied {
                path: path.to_path_buf(),
                source: e,
            });
        }
        Err(e) => {
            return Err(ChatMetaLoadError::Io {
                path: path.to_path_buf(),
                source: e,
            });
        }
    };
    serde_json::from_str::<ChatMetaStore>(&raw).map_err(|source| ChatMetaLoadError::Corrupt {
        path: path.to_path_buf(),
        source,
    })
}

pub(super) fn save_chat_meta_to(path: &Path, meta: &ChatMetaStore) -> std::io::Result<()> {
    let body = serde_json::to_string_pretty(meta).map_err(std::io::Error::other)?;
    write_file_atomic(path, body.as_bytes())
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
