use crate::store::percent_decode;
use std::path::Path;
use std::process::{Command as StdCommand, Stdio};

/// Resolve a clicked URL or `file://` link into a target suitable for `xdg-open`.
fn resolve_open_target(raw_url: &str) -> String {
    let trimmed = raw_url.trim();
    let Some(rest) = trimmed.strip_prefix("file://") else {
        return trimmed.to_string();
    };
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let decoded = percent_decode(rest);
    if !Path::new(&decoded).exists() {
        if let Some((path_only, _)) = decoded.split_once('#') {
            if Path::new(path_only).exists() {
                return path_only.to_string();
            }
        }
    }
    decoded
}

/// Open a URL or local `file://` path asynchronously without blocking or corrupting the TUI.
pub(crate) fn spawn_open_link(url: &str) {
    let target = resolve_open_target(url);
    tokio::task::spawn_blocking(move || {
        let _ = StdCommand::new("xdg-open")
            .arg(&target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    });
}
