use crate::app::state::AppEvent;
use crate::app::tests::fixtures::make_test_app_with_history;
use crate::store::{HistoryStore, StorePaths};
use crate::types::{AgentKind, BackendEvent};
use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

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

fn try_read_pid(path: &Path) -> Option<u32> {
    let raw = fs::read_to_string(path).ok()?;
    if !raw.contains('\n') {
        return None;
    }
    raw.trim().parse::<u32>().ok()
}

#[tokio::test]
async fn app_exit_on_ctrl_q_with_active_agent_kills_process_and_persists() {
    let guard = ProcessGuard::new("duo-app-ctrl-q");
    let ws = guard.dir().join("ws");
    let store_dir = guard.dir().join("store");
    fs::DirBuilder::new().mode(0o700).create(&ws).unwrap();
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&store_dir)
        .unwrap();

    let peer = make_script(
        guard.dir(),
        "agy-peer",
        r#"#!/bin/sh
set -eu
printf '%s\n' "$$" > peer.pid.tmp && mv peer.pid.tmp peer.pid
IFS= read -r _init
echo '{"id":1,"result":{}}'
IFS= read -r _new
echo '{"id":2,"result":{"sessionId":"s1"}}'
IFS= read -r _mode
echo '{"id":3,"result":{}}'
IFS= read -r _prompt
mkfifo hold
exec 3<>hold
cat <&3
"#,
    );

    let paths = StorePaths::in_dir(&store_dir);
    let history = HistoryStore::new(paths.clone(), |_| {});
    let (mut app, mut rx) = make_test_app_with_history(history);
    app.thread.workspace = ws.display().to_string();
    app.config.agy_bin = peer.display().to_string();
    app.config.agy_model.clear();
    app.config.agy_effort.clear();
    app.config.persist_input_history = false;

    app.start_single_agent(AgentKind::Gemini, "hi".into(), Vec::new());

    let peer_pid_file = ws.join("peer.pid");
    let peer_pid = tokio::time::timeout(Duration::from_secs(5), async {
        let mut saw_prompt_sent = false;
        let mut captured_pid = None;
        loop {
            while let Ok(ev) = rx.try_recv() {
                if matches!(
                    ev,
                    AppEvent::SingleBackend(_, AgentKind::Gemini, BackendEvent::PromptSent)
                ) {
                    saw_prompt_sent = true;
                }
                app.handle_app_event(ev);
            }
            if captured_pid.is_none() {
                captured_pid = try_read_pid(&peer_pid_file);
            }
            if saw_prompt_sent {
                if let Some(pid) = captured_pid {
                    return pid;
                }
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("timed out waiting for PromptSent and peer.pid");
    guard.register_pid(peer_pid, true);

    let mut stream = futures::stream::iter([Ok(Event::Key(KeyEvent::new(
        KeyCode::Char('q'),
        KeyModifiers::CONTROL,
    )))]);
    tokio::time::timeout(
        Duration::from_secs(5),
        app.run_loop(rx, &mut stream, |_| Ok(())),
    )
    .await
    .expect("run_loop timed out on Ctrl+Q")
    .expect("run_loop should return Ok(()) on Ctrl+Q");

    assert!(
        is_pid_dead(peer_pid),
        "peer pid {peer_pid} should already be dead upon run_loop return"
    );
    assert!(
        paths
            .threads_dir
            .join(format!("{}.json", app.thread.id))
            .exists(),
        "thread file should be persisted on disk"
    );
}

#[tokio::test]
async fn app_exit_on_draw_error_with_active_bash_kills_process_group_and_persists() {
    let guard = ProcessGuard::new("duo-app-draw-bash");
    let ws = guard.dir().join("ws");
    let store_dir = guard.dir().join("store");
    fs::DirBuilder::new().mode(0o700).create(&ws).unwrap();
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&store_dir)
        .unwrap();

    let paths = StorePaths::in_dir(&store_dir);
    let history = HistoryStore::new(paths.clone(), |_| {});
    let (mut app, mut rx) = make_test_app_with_history(history);
    app.thread.workspace = ws.display().to_string();
    app.config.bash_shell = "/bin/sh".to_string();
    app.config.persist_input_history = false;

    let cmd = r#"printf '%s\n' "$$" > shell.pid.tmp && mv shell.pid.tmp shell.pid
mkfifo hold
exec 3<>hold
sh -c 'exec 3<>hold; cat <&3' &
printf '%s\n' "$!" > child.pid.tmp && mv child.pid.tmp child.pid
cat <&3"#
        .to_string();
    app.launch_bash_process(cmd);

    let shell_pid_file = ws.join("shell.pid");
    let child_pid_file = ws.join("child.pid");
    let (shell_pid, child_pid) = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            while let Ok(ev) = rx.try_recv() {
                app.handle_app_event(ev);
            }
            if let (Some(sp), Some(cp)) =
                (try_read_pid(&shell_pid_file), try_read_pid(&child_pid_file))
            {
                return (sp, cp);
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("timed out waiting for shell.pid and child.pid");
    guard.register_pid(shell_pid, true);
    guard.register_pid(child_pid, false);

    app.needs_redraw = true;
    let mut pending = futures::stream::pending();
    let err = tokio::time::timeout(
        Duration::from_secs(5),
        app.run_loop(rx, &mut pending, |_| {
            Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "draw boom",
            ))
        }),
    )
    .await
    .expect("run_loop timed out on draw error")
    .expect_err("expected draw error");

    assert!(err.to_string().contains("draw boom"), "err={err}");
    assert!(
        is_pid_dead(shell_pid),
        "shell pid {shell_pid} should be dead upon run_loop return"
    );
    wait_pid_exited(child_pid).await;
    assert!(
        paths
            .threads_dir
            .join(format!("{}.json", app.thread.id))
            .exists(),
        "thread file should be persisted on disk"
    );
}

#[tokio::test]
async fn app_repeated_cancel_active_is_idempotent() {
    let guard = ProcessGuard::new("duo-app-repeat-cancel");
    let ws = guard.dir().join("ws");
    let store_dir = guard.dir().join("store");
    fs::DirBuilder::new().mode(0o700).create(&ws).unwrap();
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&store_dir)
        .unwrap();

    let paths = StorePaths::in_dir(&store_dir);
    let history = HistoryStore::new(paths, |_| {});
    let (mut app, mut rx) = make_test_app_with_history(history);
    app.thread.workspace = ws.display().to_string();
    app.config.bash_shell = "/bin/sh".to_string();
    app.config.persist_input_history = false;

    let cmd = r#"printf '%s\n' "$$" > shell.pid.tmp && mv shell.pid.tmp shell.pid
mkfifo hold
exec 3<>hold
cat <&3"#
        .to_string();
    app.launch_bash_process(cmd);

    let shell_pid_file = ws.join("shell.pid");
    let shell_pid = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            while let Ok(ev) = rx.try_recv() {
                app.handle_app_event(ev);
            }
            if let Some(sp) = try_read_pid(&shell_pid_file) {
                return sp;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("timed out waiting for shell.pid");
    guard.register_pid(shell_pid, true);

    app.cancel_active();
    app.cancel_active();

    assert!(app.agent.busy_label.is_none());
    assert!(app.agent.active_agent.is_none());
    assert!(app.agent.cancel_tx.is_none());
    assert!(app.agent.streaming_msg_idx.is_none());

    app.shutdown_active_tasks().await;
    wait_pid_exited(shell_pid).await;
    app.shutdown_persistence().await.unwrap();
}
