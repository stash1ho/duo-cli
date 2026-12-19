use crate::types::percent_decode;
use std::path::Path;
use std::process::{Command as StdCommand, Stdio};

/// Decode a local `file://` URI and strip a `#...` fragment when the bare path exists on disk.
/// Returns `Some((path, fragment_stripped))`, or `None` for non-`file://` URLs.
fn resolve_file_uri_path(raw_uri: &str) -> Option<(String, bool)> {
    let rest = raw_uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let decoded = percent_decode(rest);
    if !Path::new(&decoded).exists() {
        if let Some((path_only, _)) = decoded.split_once('#') {
            if Path::new(path_only).exists() {
                return Some((path_only.to_string(), true));
            }
        }
    }
    Some((decoded, false))
}

/// Resolve a clicked URL or `file://` link into a target suitable for `xdg-open`.
fn resolve_open_target(raw_url: &str) -> String {
    let trimmed = raw_url.trim();
    match resolve_file_uri_path(trimmed) {
        Some((path, _)) => path,
        None => trimmed.to_string(),
    }
}

/// Open a URL or local `file://` path asynchronously without blocking or corrupting the TUI.
pub(crate) fn spawn_open_link(url: &str) {
    let url = url.to_string();
    tokio::task::spawn_blocking(move || {
        let target = resolve_open_target(&url);
        let _ = StdCommand::new("xdg-open")
            .arg(&target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    });
}
