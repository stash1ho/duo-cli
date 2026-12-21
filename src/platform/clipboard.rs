use crate::platform::proc::{run_command_bounded, run_command_bounded_sync};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

const CLIPBOARD_TIMEOUT: Duration = Duration::from_secs(3);
const CLIPBOARD_IMAGE_MAX_BYTES: usize = 16 * 1024 * 1024;
const CLIPBOARD_TEXT_MAX_BYTES: usize = 2 * 1024 * 1024;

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
    let res = tokio::time::timeout(CLIPBOARD_TIMEOUT, async {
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

fn decode_utf8_prefix(bytes: Vec<u8>, truncated: bool) -> Option<String> {
    if !truncated {
        return String::from_utf8(bytes).ok().filter(|s| !s.is_empty());
    }
    match String::from_utf8(bytes) {
        Ok(s) if !s.is_empty() => Some(s),
        Ok(_) => None,
        Err(e) => {
            let valid = e.utf8_error().valid_up_to();
            if valid == 0 {
                return None;
            }
            let mut b = e.into_bytes();
            b.truncate(valid);
            String::from_utf8(b).ok().filter(|s| !s.is_empty())
        }
    }
}

fn is_valid_image_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG") || bytes.len() > 32
}

async fn run_clipboard_cmd_async(
    bin: &Path,
    args: &[&str],
    max_bytes: usize,
) -> Option<(Vec<u8>, bool)> {
    let out = run_command_bounded(
        bin.as_os_str(),
        args,
        None,
        CLIPBOARD_TIMEOUT,
        max_bytes,
        false,
    )
    .await
    .ok()?;
    if (out.status.success() || out.truncated) && !out.stdout.is_empty() {
        Some((out.stdout, out.truncated))
    } else {
        None
    }
}

fn run_clipboard_cmd_sync(bin: &Path, args: &[&str], max_bytes: usize) -> Option<(Vec<u8>, bool)> {
    let out = run_command_bounded_sync(bin.as_os_str(), args, CLIPBOARD_TIMEOUT, max_bytes).ok()?;
    if (out.status.success() || out.truncated) && !out.stdout.is_empty() {
        Some((out.stdout, out.truncated))
    } else {
        None
    }
}

pub(crate) async fn read_clipboard_image_async() -> Option<Vec<u8>> {
    let wl = wl_paste_binary();
    if let Some((bytes, truncated)) = run_clipboard_cmd_async(
        &wl,
        &["--no-newline", "--type", "image/png"],
        CLIPBOARD_IMAGE_MAX_BYTES,
    )
    .await
    {
        if !truncated && is_valid_image_bytes(&bytes) {
            return Some(bytes);
        }
    }
    if let Some((bytes, truncated)) = run_clipboard_cmd_async(
        Path::new("xclip"),
        &["-selection", "clipboard", "-t", "image/png", "-o"],
        CLIPBOARD_IMAGE_MAX_BYTES,
    )
    .await
    {
        if !truncated && is_valid_image_bytes(&bytes) {
            return Some(bytes);
        }
    }
    None
}

pub(crate) async fn read_clipboard_text_async() -> Option<String> {
    let wl = wl_paste_binary();
    if let Some((bytes, truncated)) =
        run_clipboard_cmd_async(&wl, &["--no-newline"], CLIPBOARD_TEXT_MAX_BYTES).await
    {
        if let Some(s) = decode_utf8_prefix(bytes, truncated) {
            return Some(s);
        }
    }
    if let Some((bytes, truncated)) = run_clipboard_cmd_async(
        Path::new("xclip"),
        &["-selection", "clipboard", "-o"],
        CLIPBOARD_TEXT_MAX_BYTES,
    )
    .await
    {
        if let Some(s) = decode_utf8_prefix(bytes, truncated) {
            return Some(s);
        }
    }
    None
}

pub(crate) fn read_clipboard_image() -> Option<Vec<u8>> {
    let wl = wl_paste_binary();
    if let Some((bytes, truncated)) = run_clipboard_cmd_sync(
        &wl,
        &["--no-newline", "--type", "image/png"],
        CLIPBOARD_IMAGE_MAX_BYTES,
    ) {
        if !truncated && is_valid_image_bytes(&bytes) {
            return Some(bytes);
        }
    }
    if let Some((bytes, truncated)) = run_clipboard_cmd_sync(
        Path::new("xclip"),
        &["-selection", "clipboard", "-t", "image/png", "-o"],
        CLIPBOARD_IMAGE_MAX_BYTES,
    ) {
        if !truncated && is_valid_image_bytes(&bytes) {
            return Some(bytes);
        }
    }
    None
}

pub(crate) fn read_clipboard_text() -> Option<String> {
    let wl = wl_paste_binary();
    if let Some((bytes, truncated)) =
        run_clipboard_cmd_sync(&wl, &["--no-newline"], CLIPBOARD_TEXT_MAX_BYTES)
    {
        if let Some(s) = decode_utf8_prefix(bytes, truncated) {
            return Some(s);
        }
    }
    if let Some((bytes, truncated)) = run_clipboard_cmd_sync(
        Path::new("xclip"),
        &["-selection", "clipboard", "-o"],
        CLIPBOARD_TEXT_MAX_BYTES,
    ) {
        if let Some(s) = decode_utf8_prefix(bytes, truncated) {
            return Some(s);
        }
    }
    None
}
