use std::ffi::OsStr;
use std::io::Read;
use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

pub(crate) struct BoundedOutput {
    pub(crate) status: ExitStatus,
    pub(crate) stdout: Vec<u8>,
    pub(crate) truncated: bool,
}

#[derive(Debug)]
pub(crate) enum BoundedCmdError {
    Spawn,
    TimedOut,
    Wait,
}

const READ_CHUNK_BYTES: usize = 8192;
const SYNC_POLL_INTERVAL: Duration = Duration::from_millis(10);
const SYNC_READER_JOIN_GRACE: Duration = Duration::from_millis(50);
const SYNC_KILL_WAIT_GRACE: Duration = Duration::from_millis(200);

#[cfg(unix)]
async fn kill_pgid_async(pid: u32) {
    if pid == 0 || pid > i32::MAX as u32 {
        return;
    }
    let pgid_arg = format!("-{pid}");
    for bin in ["kill", "/bin/kill", "/usr/bin/kill"] {
        let mut cmd = Command::new(bin);
        cmd.args(["-KILL", "--", &pgid_arg])
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        match tokio::time::timeout(Duration::from_millis(500), cmd.status()).await {
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => continue,
            _ => break,
        }
    }
}

#[cfg(unix)]
async fn terminate_bounded_child(child: &mut tokio::process::Child, pgid: Option<u32>) {
    if let Some(pid) = pgid {
        kill_pgid_async(pid).await;
    }
    let _ = tokio::time::timeout(Duration::from_secs(1), child.kill()).await;
}

#[cfg(not(unix))]
async fn terminate_bounded_child(child: &mut tokio::process::Child, _pgid: Option<u32>) {
    let _ = tokio::time::timeout(Duration::from_secs(1), child.kill()).await;
}

pub(crate) async fn run_command_bounded(
    bin: &OsStr,
    args: &[&str],
    cwd: Option<&Path>,
    timeout: Duration,
    max_stdout_bytes: usize,
    isolate_pgid: bool,
) -> Result<BoundedOutput, BoundedCmdError> {
    let mut std_cmd = std::process::Command::new(bin);
    std_cmd
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(dir) = cwd {
        std_cmd.current_dir(dir);
    }
    #[cfg(unix)]
    if isolate_pgid {
        use std::os::unix::process::CommandExt;
        std_cmd.process_group(0);
    }
    #[cfg(not(unix))]
    let _ = isolate_pgid;

    let mut cmd = Command::from(std_cmd);
    cmd.kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|_| BoundedCmdError::Spawn)?;
    let pgid = if isolate_pgid { child.id() } else { None };
    let mut stdout = child.stdout.take();

    let read_res = tokio::time::timeout(timeout, async {
        let mut buf = Vec::new();
        let mut chunk = [0u8; READ_CHUNK_BYTES];
        let mut truncated = false;
        if let Some(mut out) = stdout.take() {
            loop {
                match out.read(&mut chunk).await {
                    Ok(0) => break,
                    Ok(n) => {
                        let remaining = max_stdout_bytes.saturating_sub(buf.len());
                        if n > remaining {
                            buf.extend_from_slice(&chunk[..remaining]);
                            truncated = true;
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                    }
                    Err(_) => break,
                }
            }
            drop(out);
        }
        (buf, truncated)
    })
    .await;

    match read_res {
        Ok((stdout_buf, true)) => {
            terminate_bounded_child(&mut child, pgid).await;
            let status = tokio::time::timeout(Duration::from_secs(1), child.wait())
                .await
                .map_err(|_| BoundedCmdError::TimedOut)?
                .map_err(|_| BoundedCmdError::Wait)?;
            Ok(BoundedOutput {
                status,
                stdout: stdout_buf,
                truncated: true,
            })
        }
        Ok((stdout_buf, false)) => {
            let status = tokio::time::timeout(Duration::from_secs(1), child.wait())
                .await
                .map_err(|_| {
                    // Timeout waiting for exit after stdout EOF.
                    BoundedCmdError::TimedOut
                });
            match status {
                Ok(Ok(st)) => Ok(BoundedOutput {
                    status: st,
                    stdout: stdout_buf,
                    truncated: false,
                }),
                Ok(Err(_)) => Err(BoundedCmdError::Wait),
                Err(BoundedCmdError::TimedOut) => {
                    terminate_bounded_child(&mut child, pgid).await;
                    let _ = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
                    Err(BoundedCmdError::TimedOut)
                }
                Err(e) => Err(e),
            }
        }
        Err(_) => {
            drop(stdout);
            terminate_bounded_child(&mut child, pgid).await;
            let _ = tokio::time::timeout(Duration::from_secs(1), child.wait()).await;
            Err(BoundedCmdError::TimedOut)
        }
    }
}

pub(crate) fn run_command_bounded_sync(
    bin: &OsStr,
    args: &[&str],
    timeout: Duration,
    max_stdout_bytes: usize,
) -> Result<BoundedOutput, BoundedCmdError> {
    let mut child = std::process::Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| BoundedCmdError::Spawn)?;

    let stdout = child.stdout.take();
    let (tx, rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel::<()>();
    let cancelled = Arc::new(AtomicBool::new(false));
    let cancelled_r = Arc::clone(&cancelled);
    let reader_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut truncated = false;
        if let Some(mut out) = stdout {
            let mut chunk = [0u8; READ_CHUNK_BYTES];
            loop {
                if cancelled_r.load(Ordering::Acquire) {
                    break;
                }
                match out.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        if cancelled_r.load(Ordering::Acquire) {
                            break;
                        }
                        let remaining = max_stdout_bytes.saturating_sub(buf.len());
                        if n > remaining {
                            buf.extend_from_slice(&chunk[..remaining]);
                            truncated = true;
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                    }
                    Err(_) => break,
                }
            }
            drop(out);
        }
        if !cancelled_r.load(Ordering::Acquire) {
            let _ = tx.send((buf, truncated));
        } else {
            drop(buf);
        }
        let _ = done_tx.send(());
    });

    let deadline = Instant::now() + timeout;
    let read_res = loop {
        match rx.try_recv() {
            Ok(v) => break Ok(v),
            Err(mpsc::TryRecvError::Disconnected) => break Ok((Vec::new(), false)),
            Err(mpsc::TryRecvError::Empty) => {
                if Instant::now() >= deadline {
                    break Err(BoundedCmdError::TimedOut);
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                match rx.recv_timeout(remaining.min(SYNC_POLL_INTERVAL)) {
                    Ok(v) => break Ok(v),
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break Ok((Vec::new(), false)),
                }
            }
        }
    };

    match read_res {
        Ok((stdout_buf, truncated)) => {
            if truncated {
                let _ = child.kill();
            }
            let wait_deadline = if truncated {
                Instant::now() + Duration::from_secs(1)
            } else {
                deadline.max(Instant::now() + Duration::from_millis(250))
            };
            let status = wait_sync_with_deadline(&mut child, wait_deadline)?;
            join_reader_bounded(reader_handle, done_rx, &cancelled);
            Ok(BoundedOutput {
                status,
                stdout: stdout_buf,
                truncated,
            })
        }
        Err(err) => {
            cancelled.store(true, Ordering::Release);
            drop(rx);
            // Only kill the child process directly owned by Duo.
            let _ = child.kill();
            let _ = wait_sync_with_deadline(&mut child, Instant::now() + SYNC_KILL_WAIT_GRACE);
            join_reader_bounded(reader_handle, done_rx, &cancelled);
            Err(err)
        }
    }
}

fn join_reader_bounded(
    handle: std::thread::JoinHandle<()>,
    done_rx: mpsc::Receiver<()>,
    cancelled: &AtomicBool,
) {
    match done_rx.recv_timeout(SYNC_READER_JOIN_GRACE) {
        Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => {
            let _ = handle.join();
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            // An unowned process still holds the pipe write end open; detach instead of hanging.
            cancelled.store(true, Ordering::Release);
            drop(done_rx);
            drop(handle);
        }
    }
}

fn wait_sync_with_deadline(
    child: &mut std::process::Child,
    deadline: Instant,
) -> Result<ExitStatus, BoundedCmdError> {
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return Ok(st),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(BoundedCmdError::TimedOut);
                }
                std::thread::sleep(SYNC_POLL_INTERVAL);
            }
            Err(_) => return Err(BoundedCmdError::Wait),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::DirBuilderExt;
    use std::path::PathBuf;

    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct PidFileGuard(Option<PathBuf>);
    impl PidFileGuard {
        fn new(path: PathBuf) -> Self {
            Self(Some(path))
        }

        fn disarm(&mut self) {
            self.0 = None;
        }
    }

    impl Drop for PidFileGuard {
        fn drop(&mut self) {
            let Some(path) = self.0.take() else {
                return;
            };
            let Ok(raw) = fs::read_to_string(&path) else {
                return;
            };
            let Ok(pid) = raw.trim().parse::<u32>() else {
                return;
            };
            if pid == 0 || pid > i32::MAX as u32 {
                return;
            }
            let pid_arg = pid.to_string();
            let pgid_arg = format!("-{pid}");
            for bin in ["kill", "/bin/kill", "/usr/bin/kill"] {
                let _ = std::process::Command::new(bin)
                    .args(["-KILL", "--", &pgid_arg])
                    .env("LC_ALL", "C")
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                match std::process::Command::new(bin)
                    .args(["-KILL", "--", &pid_arg])
                    .env("LC_ALL", "C")
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                {
                    Ok(_) => break,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(_) => break,
                }
            }
        }
    }

    fn is_pid_alive(pid: u32) -> bool {
        if pid == 0 || pid > i32::MAX as u32 {
            return false;
        }
        if let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) {
            if let Some(rparen) = stat.rfind(')') {
                if let Some(state) = stat[rparen + 1..].trim_start().chars().next() {
                    if matches!(state, 'Z' | 'X') {
                        return false;
                    }
                }
            }
        }
        let pid_arg = pid.to_string();
        for bin in ["kill", "/bin/kill", "/usr/bin/kill"] {
            match std::process::Command::new(bin)
                .args(["-0", "--", &pid_arg])
                .env("LC_ALL", "C")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
            {
                Ok(st) => return st.success(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return false,
            }
        }
        false
    }

    async fn wait_pid_dead(pid: u32, timeout: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if !is_pid_alive(pid) {
                return true;
            }
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    }

    #[tokio::test]
    async fn bounded_command_enforces_timeout_and_kills_process_group() {
        let dir = std::env::temp_dir().join(format!("duo-proc-timeout-{}", uuid::Uuid::new_v4()));
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let fixture = Fixture(dir);
        let gc_pid_path = fixture.0.join("gc.pid");
        let mut guard = PidFileGuard::new(gc_pid_path.clone());
        let gc_str = gc_pid_path.display().to_string();
        let script = r#"
sh -c 'trap "" TERM; printf "%s\n" "$$" > "$1" && mv "$1" "$2"; exec sleep 60' sh "$1.tmp" "$1" </dev/null >/dev/null 2>&1 &
while [ ! -s "$1" ]; do :; done
exec sleep 60
"#;

        let res = run_command_bounded(
            OsStr::new("/bin/sh"),
            &["-c", script, "sh", &gc_str],
            Some(&fixture.0),
            Duration::from_millis(500),
            64 * 1024,
            true,
        )
        .await;
        assert!(matches!(res, Err(BoundedCmdError::TimedOut)));

        let gc_pid: u32 = fs::read_to_string(&gc_pid_path)
            .expect("grandchild pid file should exist before timeout")
            .trim()
            .parse()
            .expect("valid pid");
        assert!(
            wait_pid_dead(gc_pid, Duration::from_secs(3)).await,
            "grandchild {gc_pid} survived bounded command timeout"
        );
        guard.disarm();
    }

    #[tokio::test]
    async fn bounded_command_enforces_stdout_cap_and_sets_truncated() {
        let res = run_command_bounded(
            OsStr::new("/bin/sh"),
            &["-c", "head -c 524288 /dev/zero | tr '\\0' 'a'"],
            None,
            Duration::from_secs(5),
            8192,
            true,
        )
        .await;
        let out = res.expect("bounded stdout command should succeed");
        assert!(out.truncated);
        assert_eq!(out.stdout.len(), 8192);
        assert!(out.stdout.iter().all(|&b| b == b'a'));
    }

    #[test]
    fn bounded_command_sync_enforces_timeout_and_cap() {
        let timeout_res = run_command_bounded_sync(
            OsStr::new("/bin/sh"),
            &["-c", "exec sleep 60"],
            Duration::from_millis(150),
            4096,
        );
        assert!(matches!(timeout_res, Err(BoundedCmdError::TimedOut)));

        let cap_res = run_command_bounded_sync(
            OsStr::new("/bin/sh"),
            &["-c", "head -c 65536 /dev/zero | tr '\\0' 'b'"],
            Duration::from_secs(5),
            4096,
        )
        .expect("bounded sync stdout command should succeed");
        assert!(cap_res.truncated);
        assert_eq!(cap_res.stdout.len(), 4096);
        assert!(cap_res.stdout.iter().all(|&b| b == b'b'));
    }

    #[test]
    fn bounded_command_sync_does_not_hang_when_external_process_holds_stdout() {
        let dir =
            std::env::temp_dir().join(format!("duo-proc-sync-holder-{}", uuid::Uuid::new_v4()));
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let fixture = Fixture(dir);
        let holder_pid_path = fixture.0.join("holder.pid");
        let _guard = PidFileGuard::new(holder_pid_path.clone());
        let holder_str = holder_pid_path.display().to_string();
        let script = r#"
sleep 60 &
printf '%s\n' "$!" > "$1.tmp" && mv "$1.tmp" "$1"
while [ ! -s "$1" ]; do :; done
exec sleep 60
"#;

        let started = Instant::now();
        let res = run_command_bounded_sync(
            OsStr::new("/bin/sh"),
            &["-c", script, "sh", &holder_str],
            Duration::from_millis(150),
            4096,
        );
        let elapsed = started.elapsed();

        assert!(matches!(res, Err(BoundedCmdError::TimedOut)));
        assert!(
            elapsed < Duration::from_millis(1500),
            "run_command_bounded_sync hung for {elapsed:?}"
        );

        let deadline = Instant::now() + Duration::from_millis(500);
        let raw_pid = loop {
            if let Ok(s) = fs::read_to_string(&holder_pid_path) {
                if !s.trim().is_empty() {
                    break s;
                }
            }
            assert!(
                Instant::now() < deadline,
                "holder.pid was not written before deadline"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        let holder_pid: u32 = raw_pid.trim().parse().expect("valid holder pid");
        assert!(
            is_pid_alive(holder_pid),
            "unowned background process {holder_pid} should still be alive"
        );
    }
}
