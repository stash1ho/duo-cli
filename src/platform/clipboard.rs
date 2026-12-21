use std::path::{Path, PathBuf};
use std::process::{Command as StdCommand, Stdio};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
fn local_or_system_binary(name: &str) -> PathBuf {
    if let Some(home) = dirs::home_dir() {
        let local = home.join(".local/bin").join(name);
        if local.is_file() {
            return local;
        }
    }
    PathBuf::from(name)
}

fn wl_paste_binary() -> PathBuf {
    local_or_system_binary("wl-paste")
}

async fn pipe_clipboard_cmd(bin: &Path, args: &[&str], data: &[u8]) -> bool {
    // Keep default process group so clipboard-holder child (e.g. xclip) can persist ownership.
    let Ok(mut child) = tokio::process::Command::new(bin)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
    else {
        return false;
    };
    let res = tokio::time::timeout(Duration::from_secs(3), async {
        if let Some(mut stdin) = child.stdin.take() {
            if stdin.write_all(data).await.is_err() || stdin.flush().await.is_err() {
                return false;
            }
            drop(stdin);
        }
        child.wait().await.map(|s| s.success()).unwrap_or(false)
    })
    .await;
    match res {
        Ok(ok) => {
            if !ok {
                let _ = child.kill().await;
            }
            ok
        }
        Err(_) => {
            let _ = child.kill().await;
            false
        }
    }
}

pub(crate) async fn write_clipboard_text(text: &str) {
    let data = text.as_bytes().to_vec();
    let wl_copy = local_or_system_binary("wl-copy");
    if pipe_clipboard_cmd(&wl_copy, &[], &data).await {
        return;
    }
    let _ = pipe_clipboard_cmd(
        Path::new("xclip"),
        &["-selection", "clipboard", "-in"],
        &data,
    )
    .await;
}

fn run_clipboard_cmd(bin: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let out = StdCommand::new(bin).args(args).output().ok()?;
    if out.status.success() && !out.stdout.is_empty() {
        Some(out.stdout)
    } else {
        None
    }
}

pub(crate) fn read_clipboard_image() -> Option<Vec<u8>> {
    let wl = wl_paste_binary();
    if let Some(bytes) = run_clipboard_cmd(&wl, &["--no-newline", "--type", "image/png"]) {
        if bytes.starts_with(b"\x89PNG") || bytes.len() > 32 {
            return Some(bytes);
        }
    }
    if let Some(bytes) = run_clipboard_cmd(
        Path::new("xclip"),
        &["-selection", "clipboard", "-t", "image/png", "-o"],
    ) {
        if bytes.starts_with(b"\x89PNG") || bytes.len() > 32 {
            return Some(bytes);
        }
    }
    None
}

pub(crate) fn read_clipboard_text() -> Option<String> {
    let wl = wl_paste_binary();
    if let Some(bytes) = run_clipboard_cmd(&wl, &["--no-newline"]) {
        if let Ok(s) = String::from_utf8(bytes) {
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    if let Some(bytes) = run_clipboard_cmd(Path::new("xclip"), &["-selection", "clipboard", "-o"]) {
        if let Ok(s) = String::from_utf8(bytes) {
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    None
}
