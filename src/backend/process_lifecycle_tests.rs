//! Deterministic regression tests for child process lifecycle hardening.
use super::bash::{run_bash_command, BashEvent};
use super::shared::process::{
    collect_stderr, BoundedStderrBuffer, RpcProcess, STDERR_CAP_BYTES, STDERR_HEAD_BYTES,
    STDERR_TAIL_BYTES,
};
use super::shared::rpc::{
    read_response_for_id_with_timeout, write_rpc_with_timeout, ReadResponseError, RpcWriteResult,
};
use super::{run_agent_turn, RunOptions};
use crate::types::{AgentKind, BackendEvent, SafetyMode};
use serde_json::json;
use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, watch};

struct ProcessGuard {
    dir: PathBuf,
    pids: Arc<Mutex<Vec<(u32, bool)>>>,
}

impl ProcessGuard {
    fn new(prefix: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        Self {
            dir,
            pids: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn dir(&self) -> &Path {
        &self.dir
    }

    fn register_pid(&self, pid: u32, is_pgid: bool) {
        self.pids.lock().unwrap().push((pid, is_pgid));
    }
}

impl Drop for ProcessGuard {
    fn drop(&mut self) {
        if let Ok(pids) = self.pids.lock() {
            for &(pid, is_pgid) in pids.iter() {
                if is_pgid {
                    let _ = std::process::Command::new("kill")
                        .args(["-9", &format!("-{pid}")])
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                }
                let _ = std::process::Command::new("kill")
                    .args(["-9", &pid.to_string()])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn write_file_retry(path: &Path, bytes: &[u8]) {
    for attempt in 0..5 {
        match fs::write(path, bytes) {
            Ok(()) => return,
            Err(e) if attempt < 4 && e.to_string().contains("Text file busy") => {
                std::thread::yield_now();
            }
            Err(e) => panic!("failed to write {}: {e}", path.display()),
        }
    }
}

fn make_script(dir: &Path, name: &str, content: &str) -> PathBuf {
    let path = dir.join(name);
    write_file_retry(&path, content.as_bytes());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    path
}

fn make_opts(bin: &Path, workspace: &Path) -> RunOptions {
    RunOptions {
        bin_path: bin.display().to_string(),
        workspace: workspace.display().to_string(),
        model: String::new(),
        effort: String::new(),
        safety: SafetyMode::Safe,
        session_id: None,
        prompt: "hi".into(),
        images: Vec::new(),
        agy_orch_planner: None,
    }
}

fn is_pid_dead(pid: u32) -> bool {
    let Ok(status) = fs::read_to_string(format!("/proc/{pid}/status")) else {
        return true;
    };
    status
        .lines()
        .find(|line| line.starts_with("State:"))
        .is_some_and(|line| line.contains('Z'))
}

async fn wait_pid_exited(pid: u32) {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if is_pid_dead(pid) {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("process {pid} did not exit in time"));
}

async fn wait_for_pid_file(path: &Path, guard: &ProcessGuard, is_pgid: bool) -> u32 {
    let pid = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(raw) = fs::read_to_string(path) {
                if raw.contains('\n') {
                    if let Ok(pid) = raw.trim().parse::<u32>() {
                        return pid;
                    }
                }
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for pid file {}", path.display()));
    guard.register_pid(pid, is_pgid);
    pid
}

fn read_pid_file_sync(path: &Path, guard: &ProcessGuard, is_pgid: bool) -> u32 {
    let raw = fs::read_to_string(path).unwrap();
    let pid = raw.trim().parse::<u32>().unwrap();
    guard.register_pid(pid, is_pgid);
    pid
}

#[tokio::test]
async fn rpc_graceful_shutdown_completes_and_reaps_process() {
    let guard = ProcessGuard::new("duo-plc-graceful");

    // AGY peer
    let agy_pid_file = guard.dir().join("agy.pid");
    let agy_peer = make_script(
        guard.dir(),
        "agy-peer",
        r#"#!/bin/sh
set -eu
printf '%s\n' "$$" > agy.pid.tmp && mv agy.pid.tmp agy.pid
IFS= read -r _init
echo '{"id":1,"result":{}}'
IFS= read -r _new
echo '{"id":2,"result":{"sessionId":"s1"}}'
IFS= read -r _mode
echo '{"id":3,"result":{}}'
IFS= read -r _prompt
echo '{"method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"text":"agy-ok"}}}}'
echo '{"id":4,"result":{}}'
"#,
    );
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_cancel_tx, cancel_rx) = watch::channel(false);
    let (_steer_tx, steer_rx) = mpsc::unbounded_channel();
    let mut done_text = None;
    tokio::time::timeout(Duration::from_secs(5), async {
        let run = run_agent_turn(
            AgentKind::Gemini,
            make_opts(&agy_peer, guard.dir()),
            tx,
            cancel_rx,
            steer_rx,
        );
        let listen = async {
            while let Some(ev) = rx.recv().await {
                if let BackendEvent::Done { final_text } = ev {
                    done_text = Some(final_text);
                }
            }
        };
        tokio::join!(run, listen);
    })
    .await
    .unwrap();
    assert_eq!(done_text.as_deref(), Some("agy-ok"));
    let agy_pid = read_pid_file_sync(&agy_pid_file, &guard, true);
    wait_pid_exited(agy_pid).await;

    // Codex peer
    let codex_pid_file = guard.dir().join("codex.pid");
    let codex_peer = make_script(
        guard.dir(),
        "codex-peer",
        r#"#!/bin/sh
set -eu
printf '%s\n' "$$" > codex.pid.tmp && mv codex.pid.tmp codex.pid
IFS= read -r _init
echo '{"id":1,"result":{}}'
IFS= read -r _initialized
IFS= read -r _start
echo '{"id":2,"result":{"thread":{"id":"t1"}}}'
IFS= read -r _turn
echo '{"id":3,"result":{"turn":{"id":"turn1"}}}'
echo '{"method":"item/agentMessage/delta","params":{"threadId":"t1","turnId":"turn1","delta":"codex-ok"}}'
echo '{"method":"turn/completed","params":{"threadId":"t1","turn":{"id":"turn1","status":"completed"}}}'
"#,
    );
    let (tx2, mut rx2) = mpsc::unbounded_channel();
    let (_cancel_tx2, cancel_rx2) = watch::channel(false);
    let (_steer_tx2, steer_rx2) = mpsc::unbounded_channel();
    let mut done_text2 = None;
    tokio::time::timeout(Duration::from_secs(5), async {
        let run = run_agent_turn(
            AgentKind::Gpt,
            make_opts(&codex_peer, guard.dir()),
            tx2,
            cancel_rx2,
            steer_rx2,
        );
        let listen = async {
            while let Some(ev) = rx2.recv().await {
                if let BackendEvent::Done { final_text } = ev {
                    done_text2 = Some(final_text);
                }
            }
        };
        tokio::join!(run, listen);
    })
    .await
    .unwrap();
    assert_eq!(done_text2.as_deref(), Some("codex-ok"));
    let codex_pid = read_pid_file_sync(&codex_pid_file, &guard, true);
    wait_pid_exited(codex_pid).await;
}

#[tokio::test]
async fn rpc_cancel_running_process_terminates_cleanly() {
    let guard = ProcessGuard::new("duo-plc-cancel-run");

    // AGY
    let agy_pid_file = guard.dir().join("agy.pid");
    let agy_peer = make_script(
        guard.dir(),
        "agy-peer",
        r#"#!/bin/sh
set -eu
IFS= read -r _init
echo '{"id":1,"result":{}}'
IFS= read -r _new
echo '{"id":2,"result":{"sessionId":"s1"}}'
IFS= read -r _mode
echo '{"id":3,"result":{}}'
IFS= read -r _prompt
printf '%s\n' "$$" > agy.pid.tmp && mv agy.pid.tmp agy.pid
mkfifo agy.hold
exec 3<>agy.hold
cat <&3
"#,
    );
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (cancel_tx, cancel_rx) = watch::channel(false);
    let (_steer_tx, steer_rx) = mpsc::unbounded_channel();
    let mut agy_err = None;
    let mut agy_pid = None;
    tokio::time::timeout(Duration::from_secs(5), async {
        let run = run_agent_turn(
            AgentKind::Gemini,
            make_opts(&agy_peer, guard.dir()),
            tx,
            cancel_rx,
            steer_rx,
        );
        let listen = async {
            while let Some(ev) = rx.recv().await {
                match ev {
                    BackendEvent::PromptSent => {
                        let pid = wait_for_pid_file(&agy_pid_file, &guard, true).await;
                        agy_pid = Some(pid);
                        let _ = cancel_tx.send(true);
                    }
                    BackendEvent::Error(msg) => agy_err = Some(msg),
                    _ => {}
                }
            }
        };
        tokio::join!(run, listen);
    })
    .await
    .unwrap();
    assert!(
        agy_err.as_deref().is_some_and(|m| m.contains("Esc")),
        "unexpected agy err: {agy_err:?}"
    );
    wait_pid_exited(agy_pid.unwrap()).await;

    // Codex
    let codex_pid_file = guard.dir().join("codex.pid");
    let codex_peer = make_script(
        guard.dir(),
        "codex-peer",
        r#"#!/bin/sh
set -eu
IFS= read -r _init
echo '{"id":1,"result":{}}'
IFS= read -r _initialized
IFS= read -r _start
echo '{"id":2,"result":{"thread":{"id":"t1"}}}'
IFS= read -r _turn
echo '{"id":3,"result":{"turn":{"id":"turn1"}}}'
printf '%s\n' "$$" > codex.pid.tmp && mv codex.pid.tmp codex.pid
mkfifo codex.hold
exec 3<>codex.hold
cat <&3
"#,
    );
    let (tx2, mut rx2) = mpsc::unbounded_channel();
    let (cancel_tx2, cancel_rx2) = watch::channel(false);
    let (_steer_tx2, steer_rx2) = mpsc::unbounded_channel();
    let mut codex_err = None;
    let mut codex_pid = None;
    tokio::time::timeout(Duration::from_secs(5), async {
        let run = run_agent_turn(
            AgentKind::Gpt,
            make_opts(&codex_peer, guard.dir()),
            tx2,
            cancel_rx2,
            steer_rx2,
        );
        let listen = async {
            while let Some(ev) = rx2.recv().await {
                match ev {
                    BackendEvent::PromptSent => {
                        let pid = wait_for_pid_file(&codex_pid_file, &guard, true).await;
                        codex_pid = Some(pid);
                        let _ = cancel_tx2.send(true);
                    }
                    BackendEvent::Error(msg) => codex_err = Some(msg),
                    _ => {}
                }
            }
        };
        tokio::join!(run, listen);
    })
    .await
    .unwrap();
    assert!(
        codex_err.as_deref().is_some_and(|m| m.contains("Esc")),
        "unexpected codex err: {codex_err:?}"
    );
    wait_pid_exited(codex_pid.unwrap()).await;
}

#[tokio::test]
async fn rpc_process_ignoring_sigterm_is_force_killed() {
    let guard = ProcessGuard::new("duo-plc-sigkill");
    let pid_file = guard.dir().join("peer.pid");
    let peer = make_script(
        guard.dir(),
        "peer",
        r#"#!/bin/sh
trap '' TERM
printf '%s\n' "$$" > peer.pid.tmp && mv peer.pid.tmp peer.pid
mkfifo hold
exec 3<>hold
cat <&3
"#,
    );
    let mut proc = RpcProcess::spawn(
        "test-peer",
        &peer.display().to_string(),
        &guard.dir().display().to_string(),
        std::iter::empty::<&str>(),
    )
    .unwrap();
    let pid = wait_for_pid_file(&pid_file, &guard, true).await;
    let exit = tokio::time::timeout(Duration::from_secs(3), proc.cancel_and_shutdown(None))
        .await
        .unwrap();
    if let Some(st) = exit.status {
        assert!(!st.success());
    }
    wait_pid_exited(pid).await;
}

#[tokio::test]
async fn rpc_stdout_closed_while_process_running_does_not_hang() {
    let guard = ProcessGuard::new("duo-plc-stdout-eof");

    // AGY
    let agy_pid_file = guard.dir().join("agy.pid");
    let agy_peer = make_script(
        guard.dir(),
        "agy-peer",
        r#"#!/bin/sh
set -eu
IFS= read -r _init
echo '{"id":1,"result":{}}'
IFS= read -r _new
echo '{"id":2,"result":{"sessionId":"s1"}}'
IFS= read -r _mode
echo '{"id":3,"result":{}}'
IFS= read -r _prompt
printf '%s\n' "$$" > agy.pid.tmp && mv agy.pid.tmp agy.pid
exec 1>&-
mkfifo agy.hold
exec 3<>agy.hold
cat <&3
"#,
    );
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_cancel_tx, cancel_rx) = watch::channel(false);
    let (_steer_tx, steer_rx) = mpsc::unbounded_channel();
    let mut saw_err = false;
    let mut saw_done = false;
    tokio::time::timeout(Duration::from_secs(5), async {
        let run = run_agent_turn(
            AgentKind::Gemini,
            make_opts(&agy_peer, guard.dir()),
            tx,
            cancel_rx,
            steer_rx,
        );
        let listen = async {
            while let Some(ev) = rx.recv().await {
                match ev {
                    BackendEvent::Error(_) => saw_err = true,
                    BackendEvent::Done { .. } => saw_done = true,
                    _ => {}
                }
            }
        };
        tokio::join!(run, listen);
    })
    .await
    .unwrap();
    assert!(saw_err);
    assert!(!saw_done);
    let agy_pid = read_pid_file_sync(&agy_pid_file, &guard, true);
    wait_pid_exited(agy_pid).await;

    // Codex
    let codex_pid_file = guard.dir().join("codex.pid");
    let codex_peer = make_script(
        guard.dir(),
        "codex-peer",
        r#"#!/bin/sh
set -eu
IFS= read -r _init
echo '{"id":1,"result":{}}'
IFS= read -r _initialized
IFS= read -r _start
echo '{"id":2,"result":{"thread":{"id":"t1"}}}'
IFS= read -r _turn
echo '{"id":3,"result":{"turn":{"id":"turn1"}}}'
printf '%s\n' "$$" > codex.pid.tmp && mv codex.pid.tmp codex.pid
exec 1>&-
mkfifo codex.hold
exec 3<>codex.hold
cat <&3
"#,
    );
    let (tx2, mut rx2) = mpsc::unbounded_channel();
    let (_cancel_tx2, cancel_rx2) = watch::channel(false);
    let (_steer_tx2, steer_rx2) = mpsc::unbounded_channel();
    let mut saw_err2 = false;
    let mut saw_done2 = false;
    tokio::time::timeout(Duration::from_secs(5), async {
        let run = run_agent_turn(
            AgentKind::Gpt,
            make_opts(&codex_peer, guard.dir()),
            tx2,
            cancel_rx2,
            steer_rx2,
        );
        let listen = async {
            while let Some(ev) = rx2.recv().await {
                match ev {
                    BackendEvent::Error(_) => saw_err2 = true,
                    BackendEvent::Done { .. } => saw_done2 = true,
                    _ => {}
                }
            }
        };
        tokio::join!(run, listen);
    })
    .await
    .unwrap();
    assert!(saw_err2);
    assert!(!saw_done2);
    let codex_pid = read_pid_file_sync(&codex_pid_file, &guard, true);
    wait_pid_exited(codex_pid).await;
}

#[tokio::test]
async fn stderr_collector_caps_memory_and_drains_large_output() {
    // (a) Unit test BoundedStderrBuffer
    let mut small = BoundedStderrBuffer::new();
    small.push_bytes(b"hello\nworld\n");
    let small_out = small.finish();
    assert_eq!(small_out, "hello\nworld\n");
    assert!(!small_out.contains("truncated"));

    let mut large = BoundedStderrBuffer::new();
    large.push_bytes(&vec![b'H'; STDERR_HEAD_BYTES]);
    large.push_bytes(&vec![b'M'; 500]);
    large.push_bytes(&vec![b'T'; STDERR_TAIL_BYTES]);
    let large_out = large.finish();
    assert!(large_out.len() <= STDERR_CAP_BYTES + 128);
    assert!(large_out.contains("... [stderr truncated: 500 bytes omitted] ..."));
    assert!(large_out.starts_with(&"H".repeat(32)));
    assert!(large_out.ends_with(&"T".repeat(32)));

    // Single chunk larger than STDERR_TAIL_BYTES exercises the bulk-drop branch.
    let mut single_big = BoundedStderrBuffer::new();
    let mut payload = vec![b'A'; STDERR_HEAD_BYTES];
    payload.extend(vec![b'X'; 700]);
    payload.extend(vec![b'Z'; STDERR_TAIL_BYTES]);
    single_big.push_bytes(&payload);
    let single_out = single_big.finish();
    assert!(single_out.contains("... [stderr truncated: 700 bytes omitted] ..."));
    assert!(single_out.starts_with(&"A".repeat(16)));
    assert!(single_out.ends_with(&"Z".repeat(16)));

    // (b) Real subprocess writing >512 KiB of stderr lines without deadlocking.
    let guard = ProcessGuard::new("duo-plc-stderr-cap");
    let peer = make_script(
        guard.dir(),
        "noisy-peer",
        r#"#!/bin/sh
i=0
while [ $i -lt 9000 ]; do
    printf 'LINE-%05d-xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\n' "$i" >&2
    i=$((i + 1))
done
"#,
    );
    let mut proc = RpcProcess::spawn(
        "noisy",
        &peer.display().to_string(),
        &guard.dir().display().to_string(),
        std::iter::empty::<&str>(),
    )
    .unwrap();
    let exit = tokio::time::timeout(
        Duration::from_secs(10),
        proc.finish_graceful(Duration::from_secs(9), true),
    )
    .await
    .unwrap();
    assert!(exit.status.is_some_and(|s| s.success()));
    assert!(!exit.timed_out);
    assert!(exit.stderr.len() <= STDERR_CAP_BYTES + 128);
    assert!(exit.stderr.contains("truncated"));
    assert!(exit.stderr.starts_with("LINE-00000"));
    assert!(exit
        .stderr
        .trim_end()
        .ends_with("LINE-08999-xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"));
}

#[tokio::test]
async fn stderr_collector_handles_huge_single_line_and_invalid_utf8() {
    let guard = ProcessGuard::new("duo-plc-stderr-utf8");
    let script = make_script(
        guard.dir(),
        "single-line",
        r#"#!/bin/sh
s="XXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXX"
s="$s$s$s$s"
s="$s$s$s$s"
s="$s$s$s$s"
i=0
while [ $i -lt 70 ]; do
    printf '%s' "$s" >&2
    i=$((i + 1))
done
printf '\377\376\200' >&2
"#,
    );
    let mut cmd = tokio::process::Command::new(&script);
    cmd.current_dir(guard.dir())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn().unwrap();
    let task = collect_stderr(child.stderr.take());
    let status = tokio::time::timeout(Duration::from_secs(5), child.wait())
        .await
        .unwrap()
        .unwrap();
    assert!(status.success());
    let out = tokio::time::timeout(Duration::from_secs(3), task)
        .await
        .unwrap()
        .unwrap();
    assert!(out.len() <= STDERR_CAP_BYTES + 128);
    assert!(out.contains("truncated"));
    assert!(out.contains('\u{FFFD}'));
}

#[tokio::test]
async fn rpc_blocked_stdin_is_cancellable_and_times_out() {
    let guard = ProcessGuard::new("duo-plc-stdin");
    let big_payload = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "big",
        "params": { "blob": "A".repeat(600 * 1024) }
    });

    // (a) Cancelled while stdin write is blocked.
    let pid_file_a = guard.dir().join("peer-a.pid");
    let peer_a = make_script(
        guard.dir(),
        "peer-a",
        r#"#!/bin/sh
printf '%s\n' "$$" > peer-a.pid.tmp && mv peer-a.pid.tmp peer-a.pid
mkfifo hold-a
exec 3<>hold-a
cat <&3
"#,
    );
    let mut proc_a = RpcProcess::spawn(
        "peer-a",
        &peer_a.display().to_string(),
        &guard.dir().display().to_string(),
        std::iter::empty::<&str>(),
    )
    .unwrap();
    let pid_a = wait_for_pid_file(&pid_file_a, &guard, true).await;

    let (cancel_tx_a, mut cancel_rx_a) = watch::channel(false);
    let mut stdin_a = proc_a.stdin.take().unwrap();
    let start = tokio::time::Instant::now();
    let canceller = tokio::spawn(async move {
        tokio::task::yield_now().await;
        let _ = cancel_tx_a.send(true);
    });
    let write_res_a = write_rpc_with_timeout(
        "peer-a",
        &mut stdin_a,
        &big_payload,
        &mut cancel_rx_a,
        Duration::from_secs(10),
    )
    .await;
    let elapsed = start.elapsed();
    canceller.await.unwrap();
    assert!(matches!(write_res_a, RpcWriteResult::Cancelled));
    assert!(elapsed < Duration::from_secs(2), "took {elapsed:?}");
    proc_a.stdin = Some(stdin_a);
    proc_a.cancel_and_shutdown(None).await;
    wait_pid_exited(pid_a).await;

    // (b) Timeout when cancel_rx is untouched.
    let pid_file_b = guard.dir().join("peer-b.pid");
    let peer_b = make_script(
        guard.dir(),
        "peer-b",
        r#"#!/bin/sh
printf '%s\n' "$$" > peer-b.pid.tmp && mv peer-b.pid.tmp peer-b.pid
mkfifo hold-b
exec 3<>hold-b
cat <&3
"#,
    );
    let mut proc_b = RpcProcess::spawn(
        "peer-b",
        &peer_b.display().to_string(),
        &guard.dir().display().to_string(),
        std::iter::empty::<&str>(),
    )
    .unwrap();
    let pid_b = wait_for_pid_file(&pid_file_b, &guard, true).await;

    let (_cancel_tx_b, mut cancel_rx_b) = watch::channel(false);
    let mut stdin_b = proc_b.stdin.take().unwrap();
    let write_res_b = write_rpc_with_timeout(
        "peer-b",
        &mut stdin_b,
        &big_payload,
        &mut cancel_rx_b,
        Duration::from_millis(150),
    )
    .await;
    match write_res_b {
        RpcWriteResult::Err(msg) => assert!(msg.contains("Таймаут записи"), "msg={msg}"),
        RpcWriteResult::Written => panic!("expected write timeout, got Written"),
        RpcWriteResult::Cancelled => panic!("expected write timeout, got Cancelled"),
    }
    proc_b.stdin = Some(stdin_b);
    proc_b.cancel_and_shutdown(None).await;
    wait_pid_exited(pid_b).await;
}

#[tokio::test]
async fn rpc_spawn_errors_premature_exit_and_init_timeout() {
    let guard = ProcessGuard::new("duo-plc-errors");

    // (a) Missing binary
    let missing = guard.dir().join("missing-bin");
    let res_a = RpcProcess::spawn(
        "missing",
        &missing.display().to_string(),
        &guard.dir().display().to_string(),
        std::iter::empty::<&str>(),
    );
    assert!(res_a.is_err());

    // (b) Non-executable 0o600 file
    let non_exec = guard.dir().join("non-exec");
    write_file_retry(&non_exec, b"#!/bin/sh\necho hi\n");
    fs::set_permissions(&non_exec, fs::Permissions::from_mode(0o600)).unwrap();
    let res_b = RpcProcess::spawn(
        "non-exec",
        &non_exec.display().to_string(),
        &guard.dir().display().to_string(),
        std::iter::empty::<&str>(),
    );
    assert!(res_b.is_err());

    // (c) AGY peer sends partial delta then exits 42 without final prompt response
    let agy_peer = make_script(
        guard.dir(),
        "agy-fail",
        r#"#!/bin/sh
set -eu
IFS= read -r _init
echo '{"id":1,"result":{}}'
IFS= read -r _new
echo '{"id":2,"result":{"sessionId":"s1"}}'
IFS= read -r _mode
echo '{"id":3,"result":{}}'
IFS= read -r _prompt
echo '{"method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"text":"partial"}}}}'
exit 42
"#,
    );
    let (tx_c, mut rx_c) = mpsc::unbounded_channel();
    let (_cancel_c, cancel_rx_c) = watch::channel(false);
    let (_steer_c, steer_rx_c) = mpsc::unbounded_channel();
    let mut saw_partial = false;
    let mut saw_err_c = false;
    let mut saw_done_c = false;
    tokio::time::timeout(Duration::from_secs(5), async {
        let run = run_agent_turn(
            AgentKind::Gemini,
            make_opts(&agy_peer, guard.dir()),
            tx_c,
            cancel_rx_c,
            steer_rx_c,
        );
        let listen = async {
            while let Some(ev) = rx_c.recv().await {
                match ev {
                    BackendEvent::TextDelta(t) if t == "partial" => saw_partial = true,
                    BackendEvent::Error(_) => saw_err_c = true,
                    BackendEvent::Done { .. } => saw_done_c = true,
                    _ => {}
                }
            }
        };
        tokio::join!(run, listen);
    })
    .await
    .unwrap();
    assert!(saw_partial);
    assert!(saw_err_c);
    assert!(!saw_done_c);

    // (d) Codex peer writes "codex-boom\n" to stderr then exits 7 without turn/completed
    let codex_peer = make_script(
        guard.dir(),
        "codex-fail",
        r#"#!/bin/sh
set -eu
IFS= read -r _init
echo '{"id":1,"result":{}}'
IFS= read -r _initialized
IFS= read -r _start
echo '{"id":2,"result":{"thread":{"id":"t1"}}}'
IFS= read -r _turn
echo '{"id":3,"result":{"turn":{"id":"turn1"}}}'
printf 'codex-boom\n' >&2
exit 7
"#,
    );
    let (tx_d, mut rx_d) = mpsc::unbounded_channel();
    let (_cancel_d, cancel_rx_d) = watch::channel(false);
    let (_steer_d, steer_rx_d) = mpsc::unbounded_channel();
    let mut err_d = None;
    let mut saw_done_d = false;
    tokio::time::timeout(Duration::from_secs(5), async {
        let run = run_agent_turn(
            AgentKind::Gpt,
            make_opts(&codex_peer, guard.dir()),
            tx_d,
            cancel_rx_d,
            steer_rx_d,
        );
        let listen = async {
            while let Some(ev) = rx_d.recv().await {
                match ev {
                    BackendEvent::Error(msg) => err_d = Some(msg),
                    BackendEvent::Done { .. } => saw_done_d = true,
                    _ => {}
                }
            }
        };
        tokio::join!(run, listen);
    })
    .await
    .unwrap();
    assert!(!saw_done_d);
    assert!(
        err_d.as_deref().is_some_and(|m| m.contains("codex-boom")),
        "unexpected codex error: {err_d:?}"
    );

    // (e) Init timeout
    let pid_file_e = guard.dir().join("init-hang.pid");
    let hang_peer = make_script(
        guard.dir(),
        "init-hang",
        r#"#!/bin/sh
printf '%s\n' "$$" > init-hang.pid.tmp && mv init-hang.pid.tmp init-hang.pid
mkfifo init.hold
exec 3<>init.hold
cat <&3
"#,
    );
    let mut proc_e = RpcProcess::spawn(
        "hang",
        &hang_peer.display().to_string(),
        &guard.dir().display().to_string(),
        std::iter::empty::<&str>(),
    )
    .unwrap();
    let pid_e = wait_for_pid_file(&pid_file_e, &guard, true).await;
    let (_cancel_e, mut cancel_rx_e) = watch::channel(false);
    let res_e = read_response_for_id_with_timeout(
        "hang",
        &mut proc_e,
        1,
        &mut cancel_rx_e,
        Duration::from_millis(150),
    )
    .await;
    match res_e {
        Err(ReadResponseError::Err(msg)) => {
            assert!(msg.contains("Таймаут ожидания"), "msg={msg}");
        }
        Ok(_) => panic!("expected init timeout error, got Ok"),
        Err(ReadResponseError::Cancelled) => panic!("expected init timeout error, got Cancelled"),
    }
    proc_e.cancel_and_shutdown(None).await;
    wait_pid_exited(pid_e).await;
}

#[tokio::test]
async fn rpc_cancel_during_initialize_kills_process() {
    let guard = ProcessGuard::new("duo-plc-cancel-init");

    for (agent, name) in [(AgentKind::Gemini, "agy"), (AgentKind::Gpt, "codex")] {
        let pid_name = format!("{name}.pid");
        let hold_name = format!("{name}.hold");
        let pid_file = guard.dir().join(&pid_name);
        let peer = make_script(
            guard.dir(),
            &format!("{name}-init-stall"),
            &format!(
                r#"#!/bin/sh
IFS= read -r _init
printf '%s\n' "$$" > {pid_name}.tmp && mv {pid_name}.tmp {pid_name}
mkfifo {hold_name}
exec 3<>{hold_name}
cat <&3
"#
            ),
        );
        let (tx, mut rx) = mpsc::unbounded_channel();
        let (cancel_tx, cancel_rx) = watch::channel(false);
        let (_steer_tx, steer_rx) = mpsc::unbounded_channel();

        let mut err_msg = None;
        let mut captured_pid = None;
        tokio::time::timeout(Duration::from_secs(5), async {
            let run = run_agent_turn(
                agent,
                make_opts(&peer, guard.dir()),
                tx,
                cancel_rx,
                steer_rx,
            );
            let wait_and_cancel = async {
                let pid = wait_for_pid_file(&pid_file, &guard, true).await;
                captured_pid = Some(pid);
                let _ = cancel_tx.send(true);
            };
            let listen = async {
                while let Some(ev) = rx.recv().await {
                    if let BackendEvent::Error(msg) = ev {
                        err_msg = Some(msg);
                    }
                }
            };
            tokio::join!(run, wait_and_cancel, listen);
        })
        .await
        .unwrap();

        assert!(
            err_msg.as_deref().is_some_and(|m| m.contains("Esc")),
            "{name} expected Esc error, got {err_msg:?}"
        );
        wait_pid_exited(captured_pid.unwrap()).await;
    }
}

#[tokio::test]
async fn repeated_cancel_is_idempotent() {
    let guard = ProcessGuard::new("duo-plc-repeat-cancel");

    // (a) Repeated cancel_tx.send(true) on active run_agent_turn
    let pid_file = guard.dir().join("agy.pid");
    let peer = make_script(
        guard.dir(),
        "agy-repeat",
        r#"#!/bin/sh
set -eu
IFS= read -r _init
echo '{"id":1,"result":{}}'
IFS= read -r _new
echo '{"id":2,"result":{"sessionId":"s1"}}'
IFS= read -r _mode
echo '{"id":3,"result":{}}'
IFS= read -r _prompt
printf '%s\n' "$$" > agy.pid.tmp && mv agy.pid.tmp agy.pid
mkfifo agy.hold
exec 3<>agy.hold
cat <&3
"#,
    );
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (cancel_tx, cancel_rx) = watch::channel(false);
    let (_steer_tx, steer_rx) = mpsc::unbounded_channel();
    let mut err_msg = None;
    let mut pid_a = None;
    tokio::time::timeout(Duration::from_secs(5), async {
        let run = run_agent_turn(
            AgentKind::Gemini,
            make_opts(&peer, guard.dir()),
            tx,
            cancel_rx,
            steer_rx,
        );
        let listen = async {
            while let Some(ev) = rx.recv().await {
                match ev {
                    BackendEvent::PromptSent => {
                        let pid = wait_for_pid_file(&pid_file, &guard, true).await;
                        pid_a = Some(pid);
                        let _ = cancel_tx.send(true);
                        let _ = cancel_tx.send(true);
                        let _ = cancel_tx.send(true);
                    }
                    BackendEvent::Error(msg) => err_msg = Some(msg),
                    _ => {}
                }
            }
        };
        tokio::join!(run, listen);
    })
    .await
    .unwrap();
    assert!(err_msg.as_deref().is_some_and(|m| m.contains("Esc")));
    wait_pid_exited(pid_a.unwrap()).await;

    // (b) Calling cancel_and_shutdown twice on RpcProcess
    let pid_file_b = guard.dir().join("proc.pid");
    let peer_b = make_script(
        guard.dir(),
        "proc-repeat",
        r#"#!/bin/sh
printf '%s\n' "$$" > proc.pid.tmp && mv proc.pid.tmp proc.pid
mkfifo proc.hold
exec 3<>proc.hold
cat <&3
"#,
    );
    let mut proc = RpcProcess::spawn(
        "proc-repeat",
        &peer_b.display().to_string(),
        &guard.dir().display().to_string(),
        std::iter::empty::<&str>(),
    )
    .unwrap();
    let pid_b = wait_for_pid_file(&pid_file_b, &guard, true).await;
    let _ = proc.cancel_and_shutdown(None).await;
    let _ = proc.cancel_and_shutdown(None).await;
    wait_pid_exited(pid_b).await;
}

#[tokio::test]
async fn background_reader_tasks_finish_even_with_inherited_fds() {
    let guard = ProcessGuard::new("duo-plc-inherited-fds");

    // (a) RpcProcess grandchild inherits stderr & blocks on FIFO while parent closes stdout and waits on FIFO
    // so finish_after_eof exercises both bounded stderr draining and process-group termination.
    let parent_pid_file = guard.dir().join("parent.pid");
    let gc_pid_file = guard.dir().join("gc.pid");
    let peer = make_script(
        guard.dir(),
        "fd-peer",
        r#"#!/bin/sh
printf '%s\n' "$$" > parent.pid.tmp && mv parent.pid.tmp parent.pid
mkfifo gc.hold
mkfifo parent.hold
sh -c 'exec 3<>gc.hold; cat <&3' >/dev/null &
printf '%s\n' "$!" > gc.pid.tmp && mv gc.pid.tmp gc.pid
exec 1>&-
exec 4<>parent.hold
cat <&4 >/dev/null
"#,
    );
    let mut proc = RpcProcess::spawn(
        "fd-peer",
        &peer.display().to_string(),
        &guard.dir().display().to_string(),
        std::iter::empty::<&str>(),
    )
    .unwrap();
    let parent_pid = wait_for_pid_file(&parent_pid_file, &guard, true).await;
    let gc_pid = wait_for_pid_file(&gc_pid_file, &guard, false).await;

    let line = tokio::time::timeout(Duration::from_secs(3), proc.lines.next_line())
        .await
        .unwrap()
        .unwrap();
    assert!(line.is_none());
    assert!(proc.has_running_stderr_task());

    let (_cancel_tx, mut cancel_rx) = watch::channel(false);
    tokio::time::timeout(
        Duration::from_secs(3),
        proc.finish_after_eof(&mut cancel_rx, Duration::from_millis(200)),
    )
    .await
    .unwrap();
    assert!(!proc.has_running_stderr_task());
    wait_pid_exited(parent_pid).await;
    wait_pid_exited(gc_pid).await;

    // (b) run_bash_command grandchild holds stdout open via FIFO while subshell exits 0 immediately.
    let child_pid_file = guard.dir().join("child.pid");
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_bash_cancel_tx, bash_cancel_rx) = watch::channel(false);
    let cmd = r#"mkfifo bash_gc.hold
exec 3<>bash_gc.hold
(cat <&3 & printf '%s\n' "$!" > child.pid.tmp && mv child.pid.tmp child.pid)
exit 0"#
        .to_string();
    let mut done_code = None;
    tokio::time::timeout(Duration::from_secs(2), async {
        let run = run_bash_command(
            cmd,
            guard.dir().display().to_string(),
            "/bin/sh".to_string(),
            tx,
            bash_cancel_rx,
        );
        let listen = async {
            while let Some(ev) = rx.recv().await {
                if let BashEvent::Done { exit_code } = ev {
                    done_code = Some(exit_code);
                }
            }
        };
        tokio::join!(run, listen);
    })
    .await
    .unwrap();
    assert_eq!(done_code, Some(Some(0)));
    let _child_pid = wait_for_pid_file(&child_pid_file, &guard, false).await;
}

#[tokio::test]
async fn cancel_kills_second_level_children_without_affecting_unrelated() {
    let guard = ProcessGuard::new("duo-plc-pgid-isolation");

    // (c) Start unrelated standalone process in its own process group.
    let unrel_pid_file = guard.dir().join("unrel.pid");
    let mut unrel_cmd = std::process::Command::new("sh");
    unrel_cmd
        .arg("-c")
        .arg("mkfifo unrel.hold && exec 3<>unrel.hold && printf '%s\\n' \"$$\" > unrel.pid.tmp && mv unrel.pid.tmp unrel.pid && cat <&3")
        .current_dir(guard.dir())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    let mut unrel_child = unrel_cmd.spawn().unwrap();
    let unrel_pid = wait_for_pid_file(&unrel_pid_file, &guard, true).await;
    assert!(!is_pid_dead(unrel_pid));

    // (a) RpcProcess peer spawns a second-level child blocking on FIFO; cancel kills both.
    let rpc_parent_file = guard.dir().join("rpc_parent.pid");
    let rpc_child_file = guard.dir().join("rpc_child.pid");
    let rpc_peer = make_script(
        guard.dir(),
        "rpc-tree",
        r#"#!/bin/sh
printf '%s\n' "$$" > rpc_parent.pid.tmp && mv rpc_parent.pid.tmp rpc_parent.pid
mkfifo rpc.hold
exec 3<>rpc.hold
sh -c 'exec 3<>rpc.hold; cat <&3' &
printf '%s\n' "$!" > rpc_child.pid.tmp && mv rpc_child.pid.tmp rpc_child.pid
cat <&3
"#,
    );
    let mut proc = RpcProcess::spawn(
        "rpc-tree",
        &rpc_peer.display().to_string(),
        &guard.dir().display().to_string(),
        std::iter::empty::<&str>(),
    )
    .unwrap();
    let rpc_parent_pid = wait_for_pid_file(&rpc_parent_file, &guard, true).await;
    let rpc_child_pid = wait_for_pid_file(&rpc_child_file, &guard, false).await;
    proc.cancel_and_shutdown(None).await;
    wait_pid_exited(rpc_parent_pid).await;
    wait_pid_exited(rpc_child_pid).await;
    assert!(!is_pid_dead(unrel_pid));

    // (b) run_bash_command spawns a second-level child blocking on FIFO; cancel kills both.
    let bash_parent_file = guard.dir().join("bash_parent.pid");
    let bash_child_file = guard.dir().join("bash_child.pid");
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (cancel_tx, cancel_rx) = watch::channel(false);
    let bash_cmd =
        r#"printf '%s\n' "$$" > bash_parent.pid.tmp && mv bash_parent.pid.tmp bash_parent.pid
mkfifo bash.hold
exec 3<>bash.hold
sh -c 'exec 3<>bash.hold; cat <&3' &
printf '%s\n' "$!" > bash_child.pid.tmp && mv bash_child.pid.tmp bash_child.pid
cat <&3"#
            .to_string();

    let mut bash_parent_pid = None;
    let mut bash_child_pid = None;
    let mut saw_esc = false;
    tokio::time::timeout(Duration::from_secs(5), async {
        let run = run_bash_command(
            bash_cmd,
            guard.dir().display().to_string(),
            "/bin/sh".to_string(),
            tx,
            cancel_rx,
        );
        let trigger = async {
            let p = wait_for_pid_file(&bash_parent_file, &guard, true).await;
            let c = wait_for_pid_file(&bash_child_file, &guard, false).await;
            bash_parent_pid = Some(p);
            bash_child_pid = Some(c);
            let _ = cancel_tx.send(true);
        };
        let listen = async {
            while let Some(ev) = rx.recv().await {
                if let BashEvent::Error(msg) = ev {
                    if msg.contains("Esc") {
                        saw_esc = true;
                    }
                }
            }
        };
        tokio::join!(run, trigger, listen);
    })
    .await
    .unwrap();
    assert!(saw_esc);
    wait_pid_exited(bash_parent_pid.unwrap()).await;
    wait_pid_exited(bash_child_pid.unwrap()).await;

    // Unrelated process stays alive throughout both cancels.
    assert!(!is_pid_dead(unrel_pid));
    assert!(unrel_child.try_wait().unwrap().is_none());

    let _ = unrel_child.kill();
    let _ = unrel_child.wait();
}
