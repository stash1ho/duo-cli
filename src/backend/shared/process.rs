use crate::backend::shared::rpc::{write_rpc_best_effort, CANCEL_WRITE_TIMEOUT};
use serde_json::Value;
use std::collections::VecDeque;
use std::ffi::OsStr;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::sync::watch;

pub(in crate::backend) const STDERR_CAP_BYTES: usize = 16 * 1024;
pub(in crate::backend) const STDERR_HEAD_BYTES: usize = 4 * 1024;
pub(in crate::backend) const STDERR_TAIL_BYTES: usize = STDERR_CAP_BYTES - STDERR_HEAD_BYTES;
pub(in crate::backend) const GRACEFUL_EXIT_TIMEOUT: Duration = Duration::from_millis(250);
pub(in crate::backend) const CANCEL_EXIT_GRACE: Duration = Duration::from_millis(150);
pub(in crate::backend) const EOF_WAIT_TIMEOUT: Duration = Duration::from_millis(500);
pub(in crate::backend) const SIGTERM_GRACE: Duration = Duration::from_millis(150);
pub(in crate::backend) const STDERR_DRAIN_TIMEOUT: Duration = Duration::from_millis(250);

/// Fixed-memory head+tail buffer for draining child stderr without blocking the pipe.
pub(in crate::backend) struct BoundedStderrBuffer {
    head: Vec<u8>,
    tail: VecDeque<u8>,
    dropped_bytes: u64,
}

impl BoundedStderrBuffer {
    pub(in crate::backend) fn new() -> Self {
        Self {
            head: Vec::with_capacity(STDERR_HEAD_BYTES),
            tail: VecDeque::with_capacity(STDERR_TAIL_BYTES),
            dropped_bytes: 0,
        }
    }

    pub(in crate::backend) fn push_bytes(&mut self, mut data: &[u8]) {
        if self.head.len() < STDERR_HEAD_BYTES {
            let take = (STDERR_HEAD_BYTES - self.head.len()).min(data.len());
            self.head.extend_from_slice(&data[..take]);
            data = &data[take..];
        }
        if data.is_empty() {
            return;
        }
        if data.len() >= STDERR_TAIL_BYTES {
            let skipped = self.tail.len() + (data.len() - STDERR_TAIL_BYTES);
            self.dropped_bytes = self.dropped_bytes.saturating_add(skipped as u64);
            self.tail.clear();
            self.tail.extend(&data[data.len() - STDERR_TAIL_BYTES..]);
        } else {
            let overflow = (self.tail.len() + data.len()).saturating_sub(STDERR_TAIL_BYTES);
            for _ in 0..overflow {
                self.tail.pop_front();
            }
            self.dropped_bytes = self.dropped_bytes.saturating_add(overflow as u64);
            self.tail.extend(data);
        }
    }

    pub(in crate::backend) fn finish(mut self) -> String {
        let tail_slice = self.tail.make_contiguous();
        if self.dropped_bytes == 0 {
            let mut all = Vec::with_capacity(self.head.len() + tail_slice.len());
            all.extend_from_slice(&self.head);
            all.extend_from_slice(tail_slice);
            String::from_utf8_lossy(&all).into_owned()
        } else {
            format!(
                "{}\n... [stderr truncated: {} bytes omitted] ...\n{}",
                String::from_utf8_lossy(&self.head),
                self.dropped_bytes,
                String::from_utf8_lossy(tail_slice)
            )
        }
    }
}

pub(in crate::backend) fn collect_stderr(
    stderr: Option<ChildStderr>,
) -> tokio::task::JoinHandle<String> {
    tokio::spawn(async move {
        let mut buf = BoundedStderrBuffer::new();
        if let Some(mut err) = stderr {
            let mut chunk = [0u8; 4096];
            loop {
                match err.read(&mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => buf.push_bytes(&chunk[..n]),
                }
            }
        }
        buf.finish()
    })
}

pub(in crate::backend) fn configure_process_group(cmd: &mut std::process::Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(not(unix))]
    let _ = cmd;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::backend) enum SignalOutcome {
    Delivered,
    NoSuchProcess,
    Failed(String),
}

pub(in crate::backend) async fn signal_process_group_with_bins(
    bins: &[&str],
    pid: u32,
    signal: &str,
) -> SignalOutcome {
    #[cfg(unix)]
    {
        if pid == 0 || pid > i32::MAX as u32 {
            return SignalOutcome::Failed(format!("invalid pgid {pid}"));
        }
        let sig_arg = format!("-{signal}");
        let pgid_arg = format!("-{pid}");
        for bin in bins {
            let mut cmd = Command::new(bin);
            cmd.args([&sig_arg, "--", &pgid_arg])
                .env("LC_ALL", "C")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            match tokio::time::timeout(Duration::from_millis(500), cmd.output()).await {
                Ok(Ok(out)) if out.status.success() => return SignalOutcome::Delivered,
                Ok(Ok(out)) => {
                    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    let lower = stderr.to_ascii_lowercase();
                    if lower.contains("no such process") || lower.contains("esrch") {
                        return SignalOutcome::NoSuchProcess;
                    }
                    return SignalOutcome::Failed(format!(
                        "{bin} exited {:?}: {stderr}",
                        out.status.code()
                    ));
                }
                Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Ok(Err(e)) => return SignalOutcome::Failed(format!("spawn {bin}: {e}")),
                Err(_) => return SignalOutcome::Failed(format!("{bin} timed out")),
            }
        }
        SignalOutcome::Failed("kill binary not found".into())
    }
    #[cfg(not(unix))]
    {
        let _ = (bins, pid, signal);
        SignalOutcome::NoSuchProcess
    }
}

pub(in crate::backend) async fn signal_process_group(pid: u32, signal: &str) -> SignalOutcome {
    signal_process_group_with_bins(&["kill", "/bin/kill", "/usr/bin/kill"], pid, signal).await
}

pub(in crate::backend) async fn terminate_child_process_group(
    child: &mut Child,
    pgid: Option<u32>,
    reaped: &mut bool,
    term_grace: Duration,
) -> Option<ExitStatus> {
    if *reaped {
        return None;
    }
    #[cfg(unix)]
    if let Some(pid) = pgid {
        // Keep the group leader unreaped until both SIGTERM and SIGKILL have been
        // delivered to `-pgid` so the kernel reserves the PID/PGID against reuse.
        match signal_process_group(pid, "TERM").await {
            SignalOutcome::Delivered => {
                tokio::time::sleep(term_grace).await;
                if matches!(
                    signal_process_group(pid, "KILL").await,
                    SignalOutcome::Failed(_)
                ) {
                    let _ = tokio::time::timeout(Duration::from_secs(1), child.kill()).await;
                }
            }
            SignalOutcome::NoSuchProcess => {}
            SignalOutcome::Failed(_) => {
                let _ = tokio::time::timeout(Duration::from_secs(1), child.kill()).await;
            }
        }
        if let Ok(Ok(st)) = tokio::time::timeout(Duration::from_secs(1), child.wait()).await {
            *reaped = true;
            return Some(st);
        }
        let _ = tokio::time::timeout(Duration::from_secs(1), child.kill()).await;
        return if let Ok(Some(st)) = child.try_wait() {
            *reaped = true;
            Some(st)
        } else {
            None
        };
    }

    #[cfg(not(unix))]
    let _ = pgid;
    if let Ok(Ok(st)) = tokio::time::timeout(term_grace, child.wait()).await {
        *reaped = true;
        return Some(st);
    }
    let _ = tokio::time::timeout(Duration::from_secs(1), child.kill()).await;
    if let Ok(Some(st)) = child.try_wait() {
        *reaped = true;
        Some(st)
    } else {
        None
    }
}

pub(in crate::backend) struct RpcExit {
    pub(in crate::backend) status: Option<ExitStatus>,
    pub(in crate::backend) stderr: String,
    pub(in crate::backend) timed_out: bool,
}

pub(in crate::backend) struct RpcProcess {
    pub(in crate::backend) child: Child,
    pgid: Option<u32>,
    reaped: bool,
    pub(in crate::backend) stdin: Option<ChildStdin>,
    pub(in crate::backend) lines: tokio::io::Lines<BufReader<ChildStdout>>,
    stderr_task: Option<tokio::task::JoinHandle<String>>,
}

impl RpcProcess {
    pub(in crate::backend) fn spawn<I, S>(
        server: &str,
        bin_path: &str,
        workspace: &str,
        args: I,
    ) -> Result<Self, String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let mut std_cmd = std::process::Command::new(bin_path);
        std_cmd
            .current_dir(workspace)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        configure_process_group(&mut std_cmd);

        let mut cmd = Command::from(std_cmd);
        cmd.kill_on_drop(true);

        let mut child = {
            let mut attempt = 0u8;
            loop {
                match cmd.spawn() {
                    Ok(c) => break c,
                    Err(e) if attempt < 4 && e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                        attempt += 1;
                        std::thread::yield_now();
                    }
                    Err(e) => return Err(format!("Не удалось запустить {bin_path}: {e}")),
                }
            }
        };
        let pgid = child.id();
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| format!("Не удалось открыть stdin {server}"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| format!("Не удалось открыть stdout {server}"))?;
        let stderr_task = collect_stderr(child.stderr.take());
        let lines = BufReader::new(stdout).lines();

        Ok(Self {
            child,
            pgid,
            reaped: false,
            stdin: Some(stdin),
            lines,
            stderr_task: Some(stderr_task),
        })
    }

    pub(in crate::backend) fn close_stdin(&mut self) {
        self.stdin.take();
    }

    async fn finish_stderr(&mut self, drain: bool) -> String {
        let Some(mut task) = self.stderr_task.take() else {
            return String::new();
        };
        if drain {
            match tokio::time::timeout(STDERR_DRAIN_TIMEOUT, &mut task).await {
                Ok(Ok(s)) => s,
                Ok(Err(_)) => String::new(),
                Err(_) => {
                    task.abort();
                    let _ = task.await;
                    String::new()
                }
            }
        } else {
            task.abort();
            let _ = task.await;
            String::new()
        }
    }

    pub(in crate::backend) async fn finish_graceful(
        &mut self,
        grace: Duration,
        drain_stderr: bool,
    ) -> RpcExit {
        self.close_stdin();
        let (status, timed_out) = if self.reaped {
            (None, false)
        } else {
            match tokio::time::timeout(grace, self.child.wait()).await {
                Ok(Ok(st)) => {
                    self.reaped = true;
                    (Some(st), false)
                }
                _ => (
                    terminate_child_process_group(
                        &mut self.child,
                        self.pgid,
                        &mut self.reaped,
                        SIGTERM_GRACE,
                    )
                    .await,
                    true,
                ),
            }
        };
        let stderr = self.finish_stderr(drain_stderr).await;
        RpcExit {
            status,
            stderr,
            timed_out,
        }
    }

    pub(in crate::backend) async fn finish_after_eof(
        &mut self,
        cancel_rx: &mut watch::Receiver<bool>,
        grace: Duration,
    ) -> RpcExit {
        self.close_stdin();
        let deadline = tokio::time::Instant::now() + grace;
        let mut cancel_open = true;
        let mut exited: Option<ExitStatus> = None;
        let mut timed_out = false;

        if !self.reaped {
            loop {
                if *cancel_rx.borrow() {
                    break;
                }
                tokio::select! {
                    changed = cancel_rx.changed(), if cancel_open => {
                        if changed.is_err() {
                            cancel_open = false;
                            continue;
                        }
                        if *cancel_rx.borrow() {
                            break;
                        }
                    }
                    res = tokio::time::timeout_at(deadline, self.child.wait()) => {
                        match res {
                            Ok(Ok(st)) => {
                                self.reaped = true;
                                exited = Some(st);
                            }
                            Ok(Err(_)) => {}
                            Err(_) => timed_out = true,
                        }
                        break;
                    }
                }
            }
        }

        let status = if exited.is_some() || self.reaped {
            exited
        } else {
            terminate_child_process_group(
                &mut self.child,
                self.pgid,
                &mut self.reaped,
                SIGTERM_GRACE,
            )
            .await
        };
        let stderr = self.finish_stderr(true).await;
        RpcExit {
            status,
            stderr,
            timed_out,
        }
    }

    pub(in crate::backend) async fn cancel_and_shutdown(
        &mut self,
        cancel_rpc: Option<&Value>,
    ) -> RpcExit {
        if let Some(payload) = cancel_rpc {
            if let Some(ref mut stdin) = self.stdin {
                write_rpc_best_effort(stdin, payload, CANCEL_WRITE_TIMEOUT).await;
            }
        }
        self.close_stdin();
        let status = if self.reaped {
            None
        } else {
            if cancel_rpc.is_some() {
                // Wait briefly for stdout EOF without reaping `self.child` so its PGID
                // stays reserved until the process group is fully terminated.
                let _ = tokio::time::timeout(CANCEL_EXIT_GRACE, async {
                    while let Ok(Some(_)) = self.lines.next_line().await {}
                })
                .await;
            }
            terminate_child_process_group(
                &mut self.child,
                self.pgid,
                &mut self.reaped,
                SIGTERM_GRACE,
            )
            .await
        };
        let stderr = self.finish_stderr(false).await;
        RpcExit {
            status,
            stderr,
            timed_out: false,
        }
    }

    pub(in crate::backend) async fn shutdown_on_error(&mut self, drain_stderr: bool) -> RpcExit {
        self.close_stdin();
        let status = terminate_child_process_group(
            &mut self.child,
            self.pgid,
            &mut self.reaped,
            SIGTERM_GRACE,
        )
        .await;
        let stderr = self.finish_stderr(drain_stderr).await;
        RpcExit {
            status,
            stderr,
            timed_out: false,
        }
    }

    #[cfg(test)]
    pub(in crate::backend) fn has_running_stderr_task(&self) -> bool {
        self.stderr_task.is_some()
    }
}

impl Drop for RpcProcess {
    fn drop(&mut self) {
        if let Some(task) = self.stderr_task.take() {
            task.abort();
        }
        if !self.reaped {
            let _ = self.child.start_kill();
        }
    }
}
