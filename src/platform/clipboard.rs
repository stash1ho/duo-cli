use crate::platform::proc::{run_command_bounded, run_command_bounded_sync};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

const CLIPBOARD_TIMEOUT: Duration = Duration::from_secs(3);
pub(crate) const CLIPBOARD_IMAGE_MAX_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const CLIPBOARD_TEXT_MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ClipboardReadResult {
    Image(Vec<u8>),
    ImageTooLarge { limit_bytes: usize },
    Text(String),
    TextTruncated { text: String, limit_bytes: usize },
    Empty,
}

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

async fn read_clipboard_with_cmds_async(
    image_cmds: &[(&Path, &[&str])],
    text_cmds: &[(&Path, &[&str])],
    max_image_bytes: usize,
    max_text_bytes: usize,
) -> ClipboardReadResult {
    for (bin, args) in image_cmds {
        if let Ok(out) = run_command_bounded(
            bin.as_os_str(),
            args,
            None,
            CLIPBOARD_TIMEOUT,
            max_image_bytes,
            false,
        )
        .await
        {
            if out.truncated {
                return ClipboardReadResult::ImageTooLarge {
                    limit_bytes: max_image_bytes,
                };
            }
            if out.status.success() && !out.stdout.is_empty() && is_valid_image_bytes(&out.stdout) {
                return ClipboardReadResult::Image(out.stdout);
            }
        }
    }

    for (bin, args) in text_cmds {
        if let Ok(out) = run_command_bounded(
            bin.as_os_str(),
            args,
            None,
            CLIPBOARD_TIMEOUT,
            max_text_bytes,
            false,
        )
        .await
        {
            if out.truncated {
                if let Some(text) = decode_utf8_prefix(out.stdout, true) {
                    return ClipboardReadResult::TextTruncated {
                        text,
                        limit_bytes: max_text_bytes,
                    };
                }
            } else if out.status.success() && !out.stdout.is_empty() {
                if let Some(text) = decode_utf8_prefix(out.stdout, false) {
                    return ClipboardReadResult::Text(text);
                }
            }
        }
    }

    ClipboardReadResult::Empty
}

fn read_clipboard_with_cmds_sync(
    image_cmds: &[(&Path, &[&str])],
    text_cmds: &[(&Path, &[&str])],
    max_image_bytes: usize,
    max_text_bytes: usize,
) -> ClipboardReadResult {
    for (bin, args) in image_cmds {
        if let Ok(out) =
            run_command_bounded_sync(bin.as_os_str(), args, CLIPBOARD_TIMEOUT, max_image_bytes)
        {
            if out.truncated {
                return ClipboardReadResult::ImageTooLarge {
                    limit_bytes: max_image_bytes,
                };
            }
            if out.status.success() && !out.stdout.is_empty() && is_valid_image_bytes(&out.stdout) {
                return ClipboardReadResult::Image(out.stdout);
            }
        }
    }

    for (bin, args) in text_cmds {
        if let Ok(out) =
            run_command_bounded_sync(bin.as_os_str(), args, CLIPBOARD_TIMEOUT, max_text_bytes)
        {
            if out.truncated {
                if let Some(text) = decode_utf8_prefix(out.stdout, true) {
                    return ClipboardReadResult::TextTruncated {
                        text,
                        limit_bytes: max_text_bytes,
                    };
                }
            } else if out.status.success() && !out.stdout.is_empty() {
                if let Some(text) = decode_utf8_prefix(out.stdout, false) {
                    return ClipboardReadResult::Text(text);
                }
            }
        }
    }

    ClipboardReadResult::Empty
}

pub(crate) async fn read_clipboard_async() -> ClipboardReadResult {
    let wl = wl_paste_binary();
    let xclip = Path::new("xclip");
    let img_wl_args: &[&str] = &["--no-newline", "--type", "image/png"];
    let img_xclip_args: &[&str] = &["-selection", "clipboard", "-t", "image/png", "-o"];
    let txt_wl_args: &[&str] = &["--no-newline"];
    let txt_xclip_args: &[&str] = &["-selection", "clipboard", "-o"];
    read_clipboard_with_cmds_async(
        &[(wl.as_path(), img_wl_args), (xclip, img_xclip_args)],
        &[(wl.as_path(), txt_wl_args), (xclip, txt_xclip_args)],
        CLIPBOARD_IMAGE_MAX_BYTES,
        CLIPBOARD_TEXT_MAX_BYTES,
    )
    .await
}

pub(crate) fn read_clipboard_sync() -> ClipboardReadResult {
    let wl = wl_paste_binary();
    let xclip = Path::new("xclip");
    let img_wl_args: &[&str] = &["--no-newline", "--type", "image/png"];
    let img_xclip_args: &[&str] = &["-selection", "clipboard", "-t", "image/png", "-o"];
    let txt_wl_args: &[&str] = &["--no-newline"];
    let txt_xclip_args: &[&str] = &["-selection", "clipboard", "-o"];
    read_clipboard_with_cmds_sync(
        &[(wl.as_path(), img_wl_args), (xclip, img_xclip_args)],
        &[(wl.as_path(), txt_wl_args), (xclip, txt_xclip_args)],
        CLIPBOARD_IMAGE_MAX_BYTES,
        CLIPBOARD_TEXT_MAX_BYTES,
    )
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn make_fixture(prefix: &str) -> (Fixture, PathBuf, PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let emit = dir.join("emit.sh");
        fs::write(&emit, "#!/bin/sh\nexec cat \"$1\"\n").unwrap();
        fs::set_permissions(&emit, fs::Permissions::from_mode(0o700)).unwrap();

        let fail = dir.join("fail.sh");
        fs::write(&fail, "#!/bin/sh\nexit 1\n").unwrap();
        fs::set_permissions(&fail, fs::Permissions::from_mode(0o700)).unwrap();

        let empty = dir.join("empty.sh");
        fs::write(&empty, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&empty, fs::Permissions::from_mode(0o700)).unwrap();

        (Fixture(dir), emit, fail, empty)
    }

    #[tokio::test]
    async fn clipboard_text_boundaries_exact_limit_and_utf8_truncation() {
        let (fixture, emit, fail, _empty) = make_fixture("duo-clip-text");
        let limit = 16usize;

        let p_under = fixture.0.join("under.txt");
        let s_under = "a".repeat(limit - 1);
        fs::write(&p_under, s_under.as_bytes()).unwrap();

        let p_exact = fixture.0.join("exact.txt");
        let s_exact = "b".repeat(limit);
        fs::write(&p_exact, s_exact.as_bytes()).unwrap();

        let p_over = fixture.0.join("over.txt");
        let s_over = "c".repeat(limit + 1);
        fs::write(&p_over, s_over.as_bytes()).unwrap();

        let p_utf8 = fixture.0.join("utf8.txt");
        // "Привет" is 12 bytes, "😀" is 4 bytes (bytes 12..16), then "мир" pushes past limit 15/16.
        // At limit = 15, "😀" (4 bytes) straddles byte 15, so valid UTF-8 prefix must be "Привет".
        let s_utf8 = "Привет😀мир";
        fs::write(&p_utf8, s_utf8.as_bytes()).unwrap();

        let no_img: &[&str] = &[];
        let img_cmds = [(fail.as_path(), no_img)];

        for (payload, txt_limit, expected) in [
            (
                p_under.to_string_lossy().to_string(),
                limit,
                ClipboardReadResult::Text(s_under.clone()),
            ),
            (
                p_exact.to_string_lossy().to_string(),
                limit,
                ClipboardReadResult::Text(s_exact.clone()),
            ),
            (
                p_over.to_string_lossy().to_string(),
                limit,
                ClipboardReadResult::TextTruncated {
                    text: "c".repeat(limit),
                    limit_bytes: limit,
                },
            ),
            (
                p_utf8.to_string_lossy().to_string(),
                15usize,
                ClipboardReadResult::TextTruncated {
                    text: "Привет".to_string(),
                    limit_bytes: 15,
                },
            ),
        ] {
            let args = [payload.as_str()];
            let txt_cmds = [(emit.as_path(), &args[..])];
            let sync_res = read_clipboard_with_cmds_sync(&img_cmds, &txt_cmds, 64, txt_limit);
            assert_eq!(sync_res, expected);
            let async_res =
                read_clipboard_with_cmds_async(&img_cmds, &txt_cmds, 64, txt_limit).await;
            assert_eq!(async_res, expected);
        }
    }

    #[tokio::test]
    async fn clipboard_image_too_large_is_distinct_from_empty() {
        let (fixture, emit, fail, empty) = make_fixture("duo-clip-img");
        let max_img = 16usize;

        let mut exact_png = b"\x89PNG\r\n\x1a\n".to_vec();
        exact_png.resize(max_img, 0xAA);
        let p_exact = fixture.0.join("exact.png");
        fs::write(&p_exact, &exact_png).unwrap();

        let mut over_png = b"\x89PNG\r\n\x1a\n".to_vec();
        over_png.resize(max_img + 1, 0xBB);
        let p_over = fixture.0.join("over.png");
        fs::write(&p_over, &over_png).unwrap();

        let p_fallback_txt = fixture.0.join("fallback.txt");
        fs::write(&p_fallback_txt, b"must-not-fall-through").unwrap();
        let txt_arg = p_fallback_txt.to_string_lossy().to_string();
        let txt_args = [txt_arg.as_str()];
        let txt_cmds = [(emit.as_path(), &txt_args[..])];

        // Over-limit PNG returns ImageTooLarge and does NOT fall through to text command.
        let over_arg = p_over.to_string_lossy().to_string();
        let over_args = [over_arg.as_str()];
        let over_imgs = [(emit.as_path(), &over_args[..])];
        assert_eq!(
            read_clipboard_with_cmds_sync(&over_imgs, &txt_cmds, max_img, 64),
            ClipboardReadResult::ImageTooLarge {
                limit_bytes: max_img
            }
        );
        assert_eq!(
            read_clipboard_with_cmds_async(&over_imgs, &txt_cmds, max_img, 64).await,
            ClipboardReadResult::ImageTooLarge {
                limit_bytes: max_img
            }
        );

        // Exact-limit valid PNG returns Image.
        let exact_arg = p_exact.to_string_lossy().to_string();
        let exact_args = [exact_arg.as_str()];
        let exact_imgs = [(emit.as_path(), &exact_args[..])];
        assert_eq!(
            read_clipboard_with_cmds_sync(&exact_imgs, &txt_cmds, max_img, 64),
            ClipboardReadResult::Image(exact_png.clone())
        );
        assert_eq!(
            read_clipboard_with_cmds_async(&exact_imgs, &txt_cmds, max_img, 64).await,
            ClipboardReadResult::Image(exact_png)
        );

        // Failing and empty commands return Empty.
        let no_args: &[&str] = &[];
        let fail_empty_cmds = [(fail.as_path(), no_args), (empty.as_path(), no_args)];
        assert_eq!(
            read_clipboard_with_cmds_sync(&fail_empty_cmds, &fail_empty_cmds, max_img, 64),
            ClipboardReadResult::Empty
        );
        assert_eq!(
            read_clipboard_with_cmds_async(&fail_empty_cmds, &fail_empty_cmds, max_img, 64).await,
            ClipboardReadResult::Empty
        );
    }
}
