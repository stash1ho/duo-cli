use crate::backend::shared::process::{
    configure_process_group, terminate_child_process_group, SIGTERM_GRACE,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, watch};

const MAX_BASH_LINE_BYTES: usize = 64 * 1024;
const BASH_OUTPUT_DRAIN_TIMEOUT: Duration = Duration::from_millis(250);

/// Streaming events emitted by a BASH command execution.
#[derive(Debug, Clone)]
pub enum BashEvent {
    Output(String),
    Done { exit_code: Option<i32> },
    Error(String),
}

/// Strip ANSI CSI (`\x1b[...`), OSC (`\x1b]...\x07`/ST), 2-byte ESC sequences, and `\r`.
pub fn strip_ansi(input: &str) -> String {
    if !input.contains('\x1b') && !input.contains('\r') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '\r' {
            continue;
        }
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some('(' | ')' | '*' | '+') => {
                    chars.next();
                    chars.next();
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
            continue;
        }
        out.push(ch);
    }
    out
}

/// Parse a standalone `cd` command (not combined with shell operators) and resolve the directory.
pub fn parse_plain_cd(
    command: &str,
    workspace: &str,
    prev_workspace: Option<&str>,
) -> Option<Result<String, String>> {
    let trimmed = command.trim();
    if trimmed.contains("&&")
        || trimmed.contains("||")
        || trimmed.contains(';')
        || trimmed.contains('|')
        || trimmed.contains('\n')
        || trimmed.contains('`')
        || trimmed.contains('$')
    {
        return None;
    }

    let raw_target = if trimmed == "cd" {
        ""
    } else {
        let rest = trimmed
            .strip_prefix("cd ")
            .or_else(|| trimmed.strip_prefix("cd\t"))?;
        let mut t = rest.trim();
        if let Some(after_dashdash) = t.strip_prefix("--") {
            if after_dashdash.is_empty() || after_dashdash.starts_with(char::is_whitespace) {
                t = after_dashdash.trim();
            }
        }
        t
    };

    if raw_target == "-" {
        return match prev_workspace {
            Some(prev) if Path::new(prev).is_dir() => Some(Ok(prev.to_string())),
            _ => Some(Err("cd: предыдущая папка не задана".to_string())),
        };
    }

    let unquoted = if (raw_target.starts_with('"') && raw_target.ends_with('"'))
        || (raw_target.starts_with('\'') && raw_target.ends_with('\''))
    {
        raw_target[1..raw_target.len().saturating_sub(1)].to_string()
    } else {
        raw_target.replace("\\ ", " ")
    };

    let candidate: PathBuf = if unquoted.is_empty() || unquoted == "~" {
        match dirs::home_dir() {
            Some(h) => h,
            None => return Some(Err("cd: не удалось определить домашнюю папку".to_string())),
        }
    } else if let Some(rest) = unquoted.strip_prefix("~/") {
        match dirs::home_dir() {
            Some(h) => h.join(rest),
            None => return Some(Err("cd: не удалось определить домашнюю папку".to_string())),
        }
    } else {
        let p = PathBuf::from(&unquoted);
        if p.is_absolute() {
            p
        } else {
            Path::new(workspace).join(p)
        }
    };

    if candidate.is_dir() {
        let canonical = fs::canonicalize(&candidate).unwrap_or(candidate);
        Some(Ok(canonical.to_string_lossy().to_string()))
    } else {
        Some(Err(format!("cd: папка не найдена: {raw_target}")))
    }
}

async fn pump_lossy_lines<R: AsyncRead + Unpin>(reader: R, tx: mpsc::UnboundedSender<BashEvent>) {
    let mut br = BufReader::new(reader);
    let mut buf = Vec::with_capacity(1024);
    loop {
        let available = match br.fill_buf().await {
            Ok([]) | Err(_) => {
                if !buf.is_empty() {
                    while matches!(buf.last(), Some(b'\n' | b'\r')) {
                        buf.pop();
                    }
                    let text = String::from_utf8_lossy(&buf);
                    let _ = tx.send(BashEvent::Output(strip_ansi(&text)));
                    buf.clear();
                }
                break;
            }
            Ok(bytes) => bytes,
        };

        let remaining = MAX_BASH_LINE_BYTES.saturating_sub(buf.len());
        let scan_len = available.len().min(remaining);
        if let Some(pos) = available[..scan_len].iter().position(|&b| b == b'\n') {
            buf.extend_from_slice(&available[..pos]);
            br.consume(pos + 1);
            while matches!(buf.last(), Some(b'\r')) {
                buf.pop();
            }
            let text = String::from_utf8_lossy(&buf);
            let _ = tx.send(BashEvent::Output(strip_ansi(&text)));
            buf.clear();
        } else {
            buf.extend_from_slice(&available[..scan_len]);
            br.consume(scan_len);
            if buf.len() >= MAX_BASH_LINE_BYTES {
                let text = String::from_utf8_lossy(&buf);
                let _ = tx.send(BashEvent::Output(strip_ansi(&text)));
                buf.clear();
            }
        }
    }
}

async fn drain_reader_task(
    mut task: tokio::task::JoinHandle<()>,
    cancel_rx: &mut watch::Receiver<bool>,
    deadline: tokio::time::Instant,
) {
    let mut cancel_open = true;
    loop {
        if *cancel_rx.borrow() {
            task.abort();
            let _ = task.await;
            return;
        }
        tokio::select! {
            changed = cancel_rx.changed(), if cancel_open => {
                if changed.is_err() {
                    cancel_open = false;
                    continue;
                }
                if *cancel_rx.borrow() {
                    task.abort();
                    let _ = task.await;
                    return;
                }
            }
            res = tokio::time::timeout_at(deadline, &mut task) => {
                if res.is_err() {
                    task.abort();
                    let _ = task.await;
                }
                return;
            }
        }
    }
}

/// Execute `command` via configured shell (default `bash -lc`) in its own process group, supporting non-UTF8 output and `Esc` cancel.
pub async fn run_bash_command(
    command: String,
    workspace: String,
    shell: String,
    tx: mpsc::UnboundedSender<BashEvent>,
    mut cancel_rx: watch::Receiver<bool>,
) {
    if *cancel_rx.borrow() {
        let _ = tx.send(BashEvent::Error(
            "Остановлено пользователем (Esc)".to_string(),
        ));
        return;
    }

    let resolved_shell = {
        let s = shell.trim();
        if s.is_empty() || s == "$SHELL" {
            std::env::var("SHELL").unwrap_or_else(|_| "bash".to_string())
        } else {
            s.to_string()
        }
    };
    let shell_base = Path::new(&resolved_shell)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("bash");
    let exec_flag = if shell_base == "sh" || shell_base == "dash" {
        "-c"
    } else {
        "-lc"
    };

    let mut std_cmd = std::process::Command::new(&resolved_shell);
    std_cmd
        .arg(exec_flag)
        .arg(&command)
        .current_dir(&workspace)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    configure_process_group(&mut std_cmd);

    let mut cmd = Command::from(std_cmd);
    cmd.kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(BashEvent::Error(format!("Не удалось запустить bash: {e}")));
            return;
        }
    };
    let pgid = child.id();

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let out_tx = tx.clone();
    let stdout_task = tokio::spawn(async move {
        if let Some(out) = stdout {
            pump_lossy_lines(out, out_tx).await;
        }
    });

    let err_tx = tx.clone();
    let stderr_task = tokio::spawn(async move {
        if let Some(err) = stderr {
            pump_lossy_lines(err, err_tx).await;
        }
    });

    let mut cancel_open = true;
    let mut reaped = false;
    let status = loop {
        tokio::select! {
            changed = cancel_rx.changed(), if cancel_open => {
                if changed.is_err() {
                    cancel_open = false;
                    continue;
                }
                if *cancel_rx.borrow() {
                    terminate_child_process_group(&mut child, pgid, &mut reaped, SIGTERM_GRACE).await;
                    stdout_task.abort();
                    stderr_task.abort();
                    let _ = stdout_task.await;
                    let _ = stderr_task.await;
                    let _ = tx.send(BashEvent::Error("Остановлено пользователем (Esc)".to_string()));
                    return;
                }
            }
            res = child.wait() => break res,
        }
    };

    // Bound output draining so a background child inheriting stdout/stderr FDs cannot hang forever.
    let drain_deadline = tokio::time::Instant::now() + BASH_OUTPUT_DRAIN_TIMEOUT;
    drain_reader_task(stdout_task, &mut cancel_rx, drain_deadline).await;
    drain_reader_task(stderr_task, &mut cancel_rx, drain_deadline).await;

    match status {
        Ok(st) => {
            let _ = tx.send(BashEvent::Done {
                exit_code: st.code(),
            });
        }
        Err(e) => {
            let _ = tx.send(BashEvent::Error(format!("Ошибка ожидания bash: {e}")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_strip_ansi_and_two_byte_esc() {
        let raw = "\x1b[32mOK\x1b[0m и \x1b]0;title\x07\x1b(Bтекст\r";
        assert_eq!(strip_ansi(raw), "OK и текст");
    }

    #[test]
    fn test_parse_plain_cd_variants() {
        let tmp = std::env::temp_dir().join(format!("duo_cd_test_{}", uuid::Uuid::new_v4()));
        let sub = tmp.join("sub dir");
        let _ = fs::create_dir_all(&sub);

        let res = parse_plain_cd("cd -- sub\\ dir", &tmp.to_string_lossy(), None);
        assert!(matches!(res, Some(Ok(ref p)) if p.ends_with("sub dir")));

        let prev = parse_plain_cd("cd -", &sub.to_string_lossy(), Some(&tmp.to_string_lossy()));
        assert!(matches!(prev, Some(Ok(ref p)) if p == &tmp.to_string_lossy().to_string()));

        let compound = parse_plain_cd("cd /tmp && ls", &tmp.to_string_lossy(), None);
        assert!(compound.is_none());

        let missing = parse_plain_cd("cd no_such_folder_xyz", &tmp.to_string_lossy(), None);
        assert!(matches!(missing, Some(Err(_))));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn test_run_bash_command_echo_and_lossy_utf8() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let (_cancel_tx, cancel_rx) = watch::channel(false);

        run_bash_command(
            "printf 'hello_duo\\n'; printf '\\xffbad\\n'; printf 'after_bad\\n'".to_string(),
            "/tmp".to_string(),
            "bash".to_string(),
            tx,
            cancel_rx,
        )
        .await;

        let mut lines = Vec::new();
        let mut exit = None;
        while let Some(ev) = rx.recv().await {
            match ev {
                BashEvent::Output(l) => lines.push(l),
                BashEvent::Done { exit_code } => exit = exit_code,
                BashEvent::Error(e) => panic!("unexpected error: {e}"),
            }
        }
        assert_eq!(lines[0], "hello_duo");
        assert!(lines.iter().any(|l| l.contains("bad")));
        assert!(lines.iter().any(|l| l == "after_bad"));
        assert_eq!(exit, Some(0));
    }
}
