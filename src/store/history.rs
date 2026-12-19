use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct InputHistory {
    pub prompt: Vec<String>,
    pub bash: Vec<String>,
}

fn history_path() -> PathBuf {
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

pub(super) fn load_input_history_from(path: &Path) -> InputHistory {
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

pub(crate) fn load_input_history() -> InputHistory {
    load_input_history_from(&history_path())
}

pub(super) fn save_input_history_to(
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
    let body = serde_json::to_string(&payload).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, body)?;
    fs::rename(&tmp, path)
}

pub(crate) fn save_input_history(prompt: &[String], bash: &[String]) {
    let _ = save_input_history_to(&history_path(), prompt, bash);
}
