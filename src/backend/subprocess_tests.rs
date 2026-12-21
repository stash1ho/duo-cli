//! Exercise the real child process and channel paths with a scripted stdio peer.
use super::{run_agent_turn, RunOptions};
use crate::types::{AgentKind, BackendEvent, SafetyMode, SteerMessage};
use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::{mpsc, watch};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const INIT: &str = r#"#!/bin/sh
set -eu
read_rpc() {
    IFS= read -r line
    printf '%s\n' "$line" >> requests
}
read_rpc
echo '{"id":1,"result":{}}'
"#;

async fn exchange(agent: AgentKind, script: &str, decision: &str) -> Vec<Value> {
    let dir = std::env::temp_dir().join(format!("duo-peer-{}", uuid::Uuid::new_v4()));
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let fixture = Fixture(dir);
    let peer = fixture.0.join("peer");
    fs::write(&peer, format!("{INIT}{script}")).unwrap();
    fs::set_permissions(&peer, fs::Permissions::from_mode(0o700)).unwrap();
    let image = fixture.0.join("pic.png");
    fs::write(&image, b"foo").unwrap();
    let opts = RunOptions {
        bin_path: peer.display().to_string(),
        workspace: fixture.0.display().to_string(),
        model: String::new(),
        effort: String::new(),
        safety: SafetyMode::Safe,
        session_id: Some("old".into()),
        prompt: "привет".into(),
        images: vec![image.display().to_string()],
        agy_orch_planner: None,
    };
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_cancel, cancel_rx) = watch::channel(false);
    let (_steer, steer_rx) = mpsc::unbounded_channel();
    let run = run_agent_turn(agent, opts, tx, cancel_rx, steer_rx);
    let listen = async {
        let mut events = Vec::new();
        while let Some(ev) = rx.recv().await {
            events.push(match ev {
                BackendEvent::SessionId(a, s) if a == agent && s == "new" => "session",
                BackendEvent::PromptSent => "prompt",
                BackendEvent::RequestPermission(req) => {
                    assert_eq!(req.agent, agent);
                    assert!(req.options.iter().any(|o| o.id == decision && !o.is_allow));
                    req.responder.send(Some(decision.to_owned())).unwrap();
                    "permission"
                }
                BackendEvent::TextDelta(s) if s == "ответ" => "delta",
                BackendEvent::Done { final_text } if final_text == "ответ" => "done",
                other => panic!("unexpected event {other:?}"),
            });
        }
        assert_eq!(events, ["session", "prompt", "permission", "delta", "done"]);
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(run, listen);
    })
    .await
    .unwrap();
    fs::read_to_string(fixture.0.join("requests"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[tokio::test]
async fn agy_resume_image_and_permission_roundtrip() {
    let calls=exchange(AgentKind::Gemini,r#"
read_rpc
echo '{"id":2,"result":{"sessionId":"new"}}'
read_rpc
echo '{"id":3,"result":{}}'
read_rpc
echo '{"id":42,"method":"session/request_permission","params":{"toolCall":{"name":"fixture"}}}'
read_rpc
echo '{"method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"text":"ответ"}}}}'
echo '{"id":4,"result":{}}'
"#,"deny").await;
    assert_eq!(calls[0]["method"], "initialize");
    assert_eq!(calls[1]["method"], "session/resume");
    assert_eq!(calls[1]["params"]["sessionId"], "old");
    assert_eq!(calls[2]["params"]["modeId"], "accept-edits");
    assert_eq!(calls[3]["method"], "session/prompt");
    assert_eq!(
        calls[3]["params"],
        json!({"sessionId":"new","prompt":[
        {"type":"image","mimeType":"image/png","data":"Zm9v"},{"type":"text","text":"привет"}]})
    );
    assert_eq!(
        calls[4],
        json!({"id":42,"jsonrpc":"2.0","result":{"outcome":{"outcome":"selected","optionId":"deny"}}})
    );
}

#[tokio::test]
async fn codex_resume_decline_and_ignore_wrong_turn() {
    let calls=exchange(AgentKind::Gpt,r#"
read_rpc
read_rpc
echo '{"id":2,"result":{"thread":{"id":"new"}}}'
read_rpc
echo '{"id":3,"result":{"turn":{"id":"active"}}}'
echo '{"id":42,"method":"item/commandExecution/requestApproval","params":{"command":"fixture"}}'
read_rpc
echo '{"method":"item/agentMessage/delta","params":{"threadId":"new","turnId":"stale","delta":"bad"}}'
echo '{"method":"item/agentMessage/delta","params":{"threadId":"old","turnId":"active","delta":"bad"}}'
echo '{"method":"item/agentMessage/delta","params":{"threadId":"new","turnId":"active","delta":"ответ"}}'
echo '{"method":"turn/completed","params":{"threadId":"new","turn":{"id":"active","status":"completed"}}}'
"#,"decline").await;
    assert_eq!(calls[0]["method"], "initialize");
    assert_eq!(calls[1]["method"], "initialized");
    assert_eq!(calls[2]["method"], "thread/resume");
    assert_eq!(calls[2]["params"]["threadId"], "old");
    assert_eq!(calls[2]["params"]["approvalPolicy"], "on-request");
    assert_eq!(calls[2]["params"]["sandbox"], "workspace-write");
    assert_eq!(calls[3]["method"], "turn/start");
    assert_eq!(calls[3]["params"]["threadId"], "new");
    assert!(calls[3]["params"]["input"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["type"] == "localImage" && v["path"].as_str().unwrap().ends_with("/pic.png")));
    assert_eq!(
        calls[4],
        json!({"id":42,"jsonrpc":"2.0","result":{"decision":"decline"}})
    );
}

#[tokio::test]
async fn agy_cancel_during_setup_and_dropped_cancel_sender_do_not_hang() {
    // (a) Dropping cancel_tx mid-turn must not spin or hang.
    let dir = std::env::temp_dir().join(format!("duo-peer-drop-{}", uuid::Uuid::new_v4()));
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let fixture = Fixture(dir);
    let peer = fixture.0.join("peer");
    fs::write(
        &peer,
        format!(
            "{INIT}
read_rpc
echo '{{\"id\":2,\"result\":{{\"sessionId\":\"s1\"}}}}'
read_rpc
echo '{{\"id\":3,\"result\":{{}}}}'
read_rpc
sleep 0.05
echo '{{\"method\":\"session/update\",\"params\":{{\"update\":{{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{{\"text\":\"ok\"}}}}}}}}'
echo '{{\"id\":4,\"result\":{{}}}}'
"
        ),
    )
    .unwrap();
    fs::set_permissions(&peer, fs::Permissions::from_mode(0o700)).unwrap();
    let opts = RunOptions {
        bin_path: peer.display().to_string(),
        workspace: fixture.0.display().to_string(),
        model: String::new(),
        effort: String::new(),
        safety: SafetyMode::Safe,
        session_id: None,
        prompt: "hi".into(),
        images: Vec::new(),
        agy_orch_planner: None,
    };
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (cancel_tx, cancel_rx) = watch::channel(false);
    drop(cancel_tx);
    let (_steer, steer_rx) = mpsc::unbounded_channel();
    let mut got_done = false;
    tokio::time::timeout(Duration::from_secs(3), async {
        let run = run_agent_turn(AgentKind::Gemini, opts, tx, cancel_rx, steer_rx);
        let listen = async {
            while let Some(ev) = rx.recv().await {
                if matches!(ev, BackendEvent::Done { final_text } if final_text == "ok") {
                    got_done = true;
                }
            }
        };
        tokio::join!(run, listen);
    })
    .await
    .unwrap();
    assert!(got_done);

    // (b) Cancelling during session/set_mode aborts setup without sending session/prompt.
    let dir2 = std::env::temp_dir().join(format!("duo-peer-cancel-{}", uuid::Uuid::new_v4()));
    fs::DirBuilder::new().mode(0o700).create(&dir2).unwrap();
    let fixture2 = Fixture(dir2);
    let peer2 = fixture2.0.join("peer");
    fs::write(
        &peer2,
        format!(
            "{INIT}
read_rpc
echo '{{\"id\":2,\"result\":{{\"sessionId\":\"s2\"}}}}'
read_rpc
sleep 5
"
        ),
    )
    .unwrap();
    fs::set_permissions(&peer2, fs::Permissions::from_mode(0o700)).unwrap();
    let opts2 = RunOptions {
        bin_path: peer2.display().to_string(),
        workspace: fixture2.0.display().to_string(),
        model: String::new(),
        effort: String::new(),
        safety: SafetyMode::Safe,
        session_id: None,
        prompt: "hi".into(),
        images: Vec::new(),
        agy_orch_planner: None,
    };
    let (tx2, mut rx2) = mpsc::unbounded_channel();
    let (cancel_tx2, cancel_rx2) = watch::channel(false);
    let (_steer2, steer_rx2) = mpsc::unbounded_channel();
    let mut got_cancel_err = false;
    tokio::time::timeout(Duration::from_secs(3), async {
        let run = run_agent_turn(AgentKind::Gemini, opts2, tx2, cancel_rx2, steer_rx2);
        let listen = async {
            while let Some(ev) = rx2.recv().await {
                match ev {
                    BackendEvent::SessionId(..) => {
                        tokio::time::sleep(Duration::from_millis(40)).await;
                        let _ = cancel_tx2.send(true);
                    }
                    BackendEvent::Error(msg) if msg.contains("Esc") => {
                        got_cancel_err = true;
                    }
                    _ => {}
                }
            }
        };
        tokio::join!(run, listen);
    })
    .await
    .unwrap();
    assert!(got_cancel_err);
    let logged = fs::read_to_string(fixture2.0.join("requests")).unwrap();
    assert!(
        !logged.contains("session/prompt"),
        "unexpected prompt: {logged}"
    );
}

fn make_peer_fixture(prefix: &str, script: &str) -> (Fixture, RunOptions) {
    let dir = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let fixture = Fixture(dir);
    let peer = fixture.0.join("peer");
    fs::write(&peer, format!("{INIT}{script}")).unwrap();
    fs::set_permissions(&peer, fs::Permissions::from_mode(0o700)).unwrap();
    let opts = RunOptions {
        bin_path: peer.display().to_string(),
        workspace: fixture.0.display().to_string(),
        model: String::new(),
        effort: String::new(),
        safety: SafetyMode::Safe,
        session_id: None,
        prompt: "init".into(),
        images: Vec::new(),
        agy_orch_planner: None,
    };
    (fixture, opts)
}

#[tokio::test]
async fn codex_steer_applied_and_steer_fallback_on_eof() {
    // (a) Steer applied cleanly during an active turn.
    let (fixture, opts) = make_peer_fixture(
        "duo-codex-steer-ok",
        r#"
read_rpc
read_rpc
echo '{"id":2,"result":{"thread":{"id":"t1"}}}'
read_rpc
echo '{"id":3,"result":{"turn":{"id":"turn1"}}}'
read_rpc
echo '{"id":4,"result":{}}'
echo '{"method":"item/agentMessage/delta","params":{"threadId":"t1","turnId":"turn1","delta":"steered"}}'
echo '{"method":"turn/completed","params":{"threadId":"t1","turn":{"id":"turn1","status":"completed"}}}'
"#,
    );
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_cancel_tx, cancel_rx) = watch::channel(false);
    let (steer_tx, steer_rx) = mpsc::unbounded_channel();
    let mut sent_once = false;
    let mut saw_applied = false;
    let mut saw_done = None;
    let mut events = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), async {
        let run = run_agent_turn(AgentKind::Gpt, opts, tx, cancel_rx, steer_rx);
        let listen = async {
            while let Some(ev) = rx.recv().await {
                events.push(format!("{ev:?}"));
                match ev {
                    BackendEvent::PromptSent if !sent_once => {
                        sent_once = true;
                        let _ = steer_tx.send(SteerMessage {
                            prompt: "focus".into(),
                            images: Vec::new(),
                        });
                    }
                    BackendEvent::SteerApplied(_) => saw_applied = true,
                    BackendEvent::Done { final_text } => saw_done = Some(final_text),
                    _ => {}
                }
            }
        };
        tokio::join!(run, listen);
    })
    .await
    .unwrap();
    let logged = fs::read_to_string(fixture.0.join("requests")).unwrap();
    assert!(saw_applied, "events={events:?} requests={logged}");
    assert_eq!(saw_done.as_deref(), Some("steered"));
    assert!(logged.contains("\"turn/steer\""), "requests: {logged}");

    // (b) Peer closes stdout right after receiving turn/steer -> SteerFallback.
    let (_fixture2, opts2) = make_peer_fixture(
        "duo-codex-steer-eof",
        r#"
read_rpc
read_rpc
echo '{"id":2,"result":{"thread":{"id":"t2"}}}'
read_rpc
echo '{"id":3,"result":{"turn":{"id":"turn2"}}}'
read_rpc
"#,
    );
    let (tx2, mut rx2) = mpsc::unbounded_channel();
    let (_cancel_tx2, cancel_rx2) = watch::channel(false);
    let (steer_tx2, steer_rx2) = mpsc::unbounded_channel();
    let mut fallback = None;
    tokio::time::timeout(Duration::from_secs(5), async {
        let run = run_agent_turn(AgentKind::Gpt, opts2, tx2, cancel_rx2, steer_rx2);
        let listen = async {
            while let Some(ev) = rx2.recv().await {
                match ev {
                    BackendEvent::PromptSent => {
                        let _ = steer_tx2.send(SteerMessage {
                            prompt: "fallback-text".into(),
                            images: Vec::new(),
                        });
                    }
                    BackendEvent::SteerFallback(msg) => fallback = Some(msg.prompt),
                    _ => {}
                }
            }
        };
        tokio::join!(run, listen);
    })
    .await
    .unwrap();
    assert_eq!(fallback.as_deref(), Some("fallback-text"));
}

#[tokio::test]
async fn agy_steer_settles_and_falls_back_on_eof() {
    // (a) Cancel settles first prompt, second prompt completes with steered text.
    let (fixture, opts) = make_peer_fixture(
        "duo-agy-steer-ok",
        r#"
read_rpc
echo '{"id":2,"result":{"sessionId":"s1"}}'
read_rpc
echo '{"id":3,"result":{}}'
read_rpc
read_rpc
echo '{"id":4,"result":{}}'
read_rpc
echo '{"method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"text":"agy-steered"}}}}'
echo '{"id":5,"result":{}}'
"#,
    );
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_cancel_tx, cancel_rx) = watch::channel(false);
    let (steer_tx, steer_rx) = mpsc::unbounded_channel();
    let mut sent_once = false;
    let mut saw_applied = false;
    let mut saw_done = None;
    tokio::time::timeout(Duration::from_secs(5), async {
        let run = run_agent_turn(AgentKind::Gemini, opts, tx, cancel_rx, steer_rx);
        let listen = async {
            while let Some(ev) = rx.recv().await {
                match ev {
                    BackendEvent::PromptSent if !sent_once => {
                        sent_once = true;
                        let _ = steer_tx.send(SteerMessage {
                            prompt: "agy-focus".into(),
                            images: Vec::new(),
                        });
                    }
                    BackendEvent::SteerApplied(_) => saw_applied = true,
                    BackendEvent::Done { final_text } => saw_done = Some(final_text),
                    _ => {}
                }
            }
        };
        tokio::join!(run, listen);
    })
    .await
    .unwrap();
    assert!(saw_applied);
    assert_eq!(saw_done.as_deref(), Some("agy-steered"));
    let logged = fs::read_to_string(fixture.0.join("requests")).unwrap();
    assert!(logged.contains("\"session/cancel\""), "requests: {logged}");
    assert!(logged.contains("agy-focus"), "requests: {logged}");

    // (b) Peer exits after session/cancel without settling prompt 4 -> SteerFallback.
    let (_fixture2, opts2) = make_peer_fixture(
        "duo-agy-steer-eof",
        r#"
read_rpc
echo '{"id":2,"result":{"sessionId":"s2"}}'
read_rpc
echo '{"id":3,"result":{}}'
read_rpc
read_rpc
"#,
    );
    let (tx2, mut rx2) = mpsc::unbounded_channel();
    let (_cancel_tx2, cancel_rx2) = watch::channel(false);
    let (steer_tx2, steer_rx2) = mpsc::unbounded_channel();
    let mut fallback = None;
    tokio::time::timeout(Duration::from_secs(5), async {
        let run = run_agent_turn(AgentKind::Gemini, opts2, tx2, cancel_rx2, steer_rx2);
        let listen = async {
            while let Some(ev) = rx2.recv().await {
                match ev {
                    BackendEvent::PromptSent => {
                        let _ = steer_tx2.send(SteerMessage {
                            prompt: "agy-fallback".into(),
                            images: Vec::new(),
                        });
                    }
                    BackendEvent::SteerFallback(msg) => fallback = Some(msg.prompt),
                    _ => {}
                }
            }
        };
        tokio::join!(run, listen);
    })
    .await
    .unwrap();
    assert_eq!(fallback.as_deref(), Some("agy-fallback"));
}

#[tokio::test]
async fn permission_wait_cancel_sends_cancel_rpc_and_aborts() {
    let (fixture, opts) = make_peer_fixture(
        "duo-perm-cancel",
        r#"
read_rpc
read_rpc
echo '{"id":2,"result":{"thread":{"id":"t1"}}}'
read_rpc
echo '{"id":3,"result":{"turn":{"id":"turn1"}}}'
echo '{"id":42,"method":"item/commandExecution/requestApproval","params":{"command":"fixture"}}'
read_rpc
"#,
    );
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (cancel_tx, cancel_rx) = watch::channel(false);
    let (_steer_tx, steer_rx) = mpsc::unbounded_channel();
    let mut cancel_err = false;
    let mut held_req = None;
    tokio::time::timeout(Duration::from_secs(5), async {
        let run = run_agent_turn(AgentKind::Gpt, opts, tx, cancel_rx, steer_rx);
        let listen = async {
            while let Some(ev) = rx.recv().await {
                match ev {
                    BackendEvent::RequestPermission(req) => {
                        // Keep the responder alive like the real UI overlay does until Esc cancels.
                        held_req = Some(req);
                        let _ = cancel_tx.send(true);
                    }
                    BackendEvent::Error(msg) if msg.contains("Esc") => {
                        cancel_err = true;
                    }
                    _ => {}
                }
            }
        };
        tokio::join!(run, listen);
    })
    .await
    .unwrap();
    drop(held_req);
    assert!(cancel_err);
    let logged = fs::read_to_string(fixture.0.join("requests")).unwrap();
    assert!(
        logged.contains("\"decision\":\"cancel\""),
        "expected cancel RPC in requests: {logged}"
    );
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
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
            match std::process::Command::new(bin)
                .args(["-KILL", "--", &pid_arg])
                .env("LC_ALL", "C")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
            {
                Ok(_) => break,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => break,
            }
        }
    }
}

fn make_temp_dir(prefix: &str) -> Fixture {
    let dir = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    Fixture(dir)
}

fn write_exec_script(path: &std::path::Path, body: &str) {
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

fn read_pid_file(path: &std::path::Path) -> u32 {
    fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
        .trim()
        .parse::<u32>()
        .expect("valid pid")
}

fn single_quote(path: &std::path::Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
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
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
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
async fn signal_process_group_uses_double_dash_and_reports_outcomes() {
    use super::shared::process::{signal_process_group_with_bins, SignalOutcome};

    let fixture = make_temp_dir("duo-signal-pgid");
    let argv_file = fixture.0.join("argv.txt");
    let ok_bin = fixture.0.join("kill_ok");
    write_exec_script(
        &ok_bin,
        &format!(
            "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > {}\n",
            single_quote(&argv_file)
        ),
    );
    let ok_str = ok_bin.display().to_string();
    let outcome = signal_process_group_with_bins(&[&ok_str], 12345, "TERM").await;
    assert_eq!(outcome, SignalOutcome::Delivered);
    let recorded: Vec<String> = fs::read_to_string(&argv_file)
        .unwrap()
        .lines()
        .map(ToOwned::to_owned)
        .collect();
    assert_eq!(recorded, vec!["-TERM", "--", "-12345"]);

    let zero_outcome = signal_process_group_with_bins(&[&ok_str], 0, "TERM").await;
    assert!(matches!(zero_outcome, SignalOutcome::Failed(_)));

    let esrch_bin = fixture.0.join("kill_esrch");
    write_exec_script(
        &esrch_bin,
        "#!/bin/sh\nprintf '%s\\n' 'kill: (12345) - No such process' >&2\nexit 1\n",
    );
    let esrch_str = esrch_bin.display().to_string();
    assert_eq!(
        signal_process_group_with_bins(&[&esrch_str], 12345, "TERM").await,
        SignalOutcome::NoSuchProcess
    );

    let eperm_bin = fixture.0.join("kill_eperm");
    write_exec_script(
        &eperm_bin,
        "#!/bin/sh\nprintf '%s\\n' 'Operation not permitted' >&2\nexit 1\n",
    );
    let eperm_str = eperm_bin.display().to_string();
    assert!(matches!(
        signal_process_group_with_bins(&[&eperm_str], 12345, "TERM").await,
        SignalOutcome::Failed(_)
    ));
}

#[tokio::test]
async fn terminate_group_kills_sigterm_ignoring_grandchild_when_leader_exits_on_sigterm() {
    use super::shared::process::RpcProcess;

    let fixture = make_temp_dir("duo-rpc-term-gc");
    let gc_pid_path = fixture.0.join("gc.pid");
    let mut guard = PidFileGuard::new(gc_pid_path.clone());
    let script = r#"
sh -c 'trap "" TERM; printf "%s\n" "$$" > "$1" && mv "$1" "$2"; exec sleep 60' sh "$1.tmp" "$1" </dev/null >/dev/null 2>&1 &
while [ ! -s "$1" ]; do :; done
printf 'READY\n'
exec sleep 60
"#;
    let gc_str = gc_pid_path.display().to_string();
    let ws_str = fixture.0.display().to_string();
    let mut proc = RpcProcess::spawn("test", "/bin/sh", &ws_str, ["-c", script, "sh", &gc_str])
        .expect("spawn RpcProcess");
    let leader_pid = proc.child.id().expect("leader pid");

    let ready = tokio::time::timeout(Duration::from_secs(5), proc.lines.next_line())
        .await
        .expect("ready timeout")
        .expect("stdout read");
    assert_eq!(ready.as_deref(), Some("READY"));

    let gc_pid = read_pid_file(&gc_pid_path);
    assert_ne!(gc_pid, leader_pid);
    assert!(
        is_pid_alive(gc_pid),
        "grandchild {gc_pid} should be alive before shutdown"
    );

    proc.cancel_and_shutdown(None).await;
    assert!(
        wait_pid_dead(gc_pid, Duration::from_secs(3)).await,
        "grandchild {gc_pid} survived cancel_and_shutdown"
    );
    guard.disarm();
}

#[tokio::test]
async fn cancel_rpc_early_leader_exit_still_terminates_surviving_grandchild() {
    use super::shared::process::RpcProcess;

    let fixture = make_temp_dir("duo-rpc-early-exit-gc");
    let gc_pid_path = fixture.0.join("gc.pid");
    let mut guard = PidFileGuard::new(gc_pid_path.clone());
    let script = r#"
sh -c 'trap "" TERM; printf "%s\n" "$$" > "$1" && mv "$1" "$2"; exec sleep 60' sh "$1.tmp" "$1" </dev/null >/dev/null 2>&1 &
while [ ! -s "$1" ]; do :; done
printf 'READY\n'
IFS= read -r _cancel || true
exit 0
"#;
    let gc_str = gc_pid_path.display().to_string();
    let ws_str = fixture.0.display().to_string();
    let mut proc = RpcProcess::spawn("test", "/bin/sh", &ws_str, ["-c", script, "sh", &gc_str])
        .expect("spawn RpcProcess");

    let ready = tokio::time::timeout(Duration::from_secs(5), proc.lines.next_line())
        .await
        .expect("ready timeout")
        .expect("stdout read");
    assert_eq!(ready.as_deref(), Some("READY"));

    let gc_pid = read_pid_file(&gc_pid_path);
    assert!(
        is_pid_alive(gc_pid),
        "grandchild {gc_pid} should be alive before cancel"
    );

    proc.cancel_and_shutdown(Some(&json!({"method": "cancel"})))
        .await;
    assert!(
        wait_pid_dead(gc_pid, Duration::from_secs(3)).await,
        "grandchild {gc_pid} survived early leader exit"
    );
    guard.disarm();
}

#[tokio::test]
async fn bash_cancel_kills_sigterm_ignoring_grandchild() {
    use super::bash::{run_bash_command, BashEvent};

    let fixture = make_temp_dir("duo-bash-cancel-gc");
    let gc_pid_path = fixture.0.join("gc.pid");
    let mut guard = PidFileGuard::new(gc_pid_path.clone());
    let gc_tmp_q = single_quote(&fixture.0.join("gc.pid.tmp"));
    let gc_q = single_quote(&gc_pid_path);
    let command = format!(
        "sh -c 'trap \"\" TERM; printf \"%s\\n\" \"$$\" > \"$1\" && mv \"$1\" \"$2\"; exec sleep 60' sh {gc_tmp_q} {gc_q} </dev/null >/dev/null 2>&1 &\n\
         while [ ! -s {gc_q} ]; do :; done\n\
         echo READY\n\
         exec sleep 60"
    );

    let (tx, mut rx) = mpsc::unbounded_channel();
    let (cancel_tx, cancel_rx) = watch::channel(false);
    let mut gc_pid = None;
    let mut saw_error = false;

    tokio::time::timeout(Duration::from_secs(5), async {
        let run = run_bash_command(
            command,
            fixture.0.display().to_string(),
            "/bin/sh".to_string(),
            tx,
            cancel_rx,
        );
        let listen = async {
            while let Some(ev) = rx.recv().await {
                match ev {
                    BashEvent::Output(line) if line.trim() == "READY" => {
                        let pid = read_pid_file(&gc_pid_path);
                        assert!(
                            is_pid_alive(pid),
                            "grandchild {pid} should be alive before cancel"
                        );
                        gc_pid = Some(pid);
                        let _ = cancel_tx.send(true);
                    }
                    BashEvent::Error(_) => saw_error = true,
                    _ => {}
                }
            }
        };
        tokio::join!(run, listen);
    })
    .await
    .unwrap();

    assert!(saw_error, "expected BashEvent::Error after cancel");
    let pid = gc_pid.expect("READY event and grandchild pid");
    assert!(
        wait_pid_dead(pid, Duration::from_secs(3)).await,
        "grandchild {pid} survived bash cancel"
    );
    guard.disarm();
}

#[tokio::test]
async fn bash_normal_exit_preserves_intentional_background_process() {
    use super::bash::{run_bash_command, BashEvent};

    let fixture = make_temp_dir("duo-bash-bg-keep");
    let bg_pid_path = fixture.0.join("bg.pid");
    let guard = PidFileGuard::new(bg_pid_path.clone());
    let bg_tmp_q = single_quote(&fixture.0.join("bg.pid.tmp"));
    let bg_q = single_quote(&bg_pid_path);
    let command = format!(
        "(sleep 60 </dev/null >/dev/null 2>&1 & printf '%s\\n' \"$!\" > {bg_tmp_q} && mv {bg_tmp_q} {bg_q}; while [ ! -s {bg_q} ]; do :; done; echo READY)"
    );

    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_cancel_tx, cancel_rx) = watch::channel(false);
    let mut saw_ready = false;
    let mut exit_code = None;

    tokio::time::timeout(Duration::from_secs(5), async {
        let run = run_bash_command(
            command,
            fixture.0.display().to_string(),
            "/bin/sh".to_string(),
            tx,
            cancel_rx,
        );
        let listen = async {
            while let Some(ev) = rx.recv().await {
                match ev {
                    BashEvent::Output(line) if line.trim() == "READY" => saw_ready = true,
                    BashEvent::Done { exit_code: code } => exit_code = Some(code),
                    BashEvent::Error(e) => panic!("unexpected bash error: {e}"),
                    BashEvent::Output(_) => {}
                }
            }
        };
        tokio::join!(run, listen);
    })
    .await
    .unwrap();

    assert!(saw_ready, "expected READY output");
    assert_eq!(exit_code, Some(Some(0)));
    let bg_pid = read_pid_file(&bg_pid_path);
    assert!(
        is_pid_alive(bg_pid),
        "intentional background process {bg_pid} should remain alive after normal bash exit"
    );
    drop(guard);
}

#[tokio::test]
async fn agy_safety_modes_pass_expected_flags_and_set_mode_and_respect_cancel() {
    for (safety, expected_flag, expected_mode_id) in [
        (SafetyMode::Plan, None, "plan"),
        (SafetyMode::Safe, Some("--sandbox"), "accept-edits"),
        (
            SafetyMode::Auto,
            Some("--dangerously-skip-permissions"),
            "auto",
        ),
    ] {
        let fixture = make_temp_dir("duo-agy-safety");
        let peer = fixture.0.join("peer");
        let script = r#"#!/bin/sh
set -eu
printf '%s\n' "$@" > argv
read_rpc() {
    IFS= read -r line
    printf '%s\n' "$line" >> requests
}
read_rpc
echo '{"id":1,"result":{}}'
read_rpc
echo '{"id":2,"result":{"sessionId":"s1"}}'
read_rpc
echo '{"id":3,"result":{}}'
read_rpc
echo '{"id":42,"method":"session/request_permission","params":{"toolCall":{"name":"fixture"}}}'
read_rpc
echo '{"method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"text":"ok"}}}}'
echo '{"id":4,"result":{}}'
"#;
        fs::write(&peer, script).unwrap();
        fs::set_permissions(&peer, fs::Permissions::from_mode(0o700)).unwrap();

        let opts = RunOptions {
            bin_path: peer.display().to_string(),
            workspace: fixture.0.display().to_string(),
            model: String::new(),
            effort: String::new(),
            safety,
            session_id: None,
            prompt: "hi".into(),
            images: Vec::new(),
            agy_orch_planner: None,
        };
        let (tx, mut rx) = mpsc::unbounded_channel();
        let (_cancel, cancel_rx) = watch::channel(false);
        let (_steer, steer_rx) = mpsc::unbounded_channel();
        let mut saw_perm = false;
        let mut saw_done = false;
        tokio::time::timeout(Duration::from_secs(5), async {
            let run = run_agent_turn(AgentKind::Gemini, opts, tx, cancel_rx, steer_rx);
            let listen = async {
                while let Some(ev) = rx.recv().await {
                    match ev {
                        BackendEvent::RequestPermission(req) => {
                            saw_perm = true;
                            req.responder.send(None).unwrap();
                        }
                        BackendEvent::Done { final_text } if final_text == "ok" => {
                            saw_done = true;
                        }
                        _ => {}
                    }
                }
            };
            tokio::join!(run, listen);
        })
        .await
        .unwrap();

        assert!(
            saw_perm && saw_done,
            "missing permission or done for {safety:?}"
        );
        let argv: Vec<String> = fs::read_to_string(fixture.0.join("argv"))
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        assert_eq!(&argv[..2], ["acp", "--stdio"]);
        match expected_flag {
            Some(flag) => assert!(argv.iter().any(|a| a == flag), "argv: {argv:?}"),
            None => {
                assert!(!argv.iter().any(|a| a == "--sandbox"));
                assert!(!argv.iter().any(|a| a == "--dangerously-skip-permissions"));
            }
        }

        let calls: Vec<Value> = fs::read_to_string(fixture.0.join("requests"))
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(calls[2]["method"], "session/set_mode");
        assert_eq!(calls[2]["params"]["modeId"], expected_mode_id);
        assert_eq!(
            calls[4],
            json!({"id":42,"jsonrpc":"2.0","result":{"outcome":{"outcome":"cancelled"}}})
        );
    }
}

#[tokio::test]
async fn codex_safety_modes_send_expected_policy_and_sandbox_and_respect_refusal() {
    for (safety, expected_policy, expected_sandbox) in [
        (SafetyMode::Plan, "untrusted", "read-only"),
        (SafetyMode::Safe, "on-request", "workspace-write"),
        (SafetyMode::Auto, "never", "workspace-write"),
    ] {
        let (fixture, mut opts) = make_peer_fixture(
            "duo-codex-safety",
            r#"
read_rpc
read_rpc
echo '{"id":2,"result":{"thread":{"id":"t1"}}}'
read_rpc
echo '{"id":3,"result":{"turn":{"id":"turn1"}}}'
echo '{"id":42,"method":"item/commandExecution/requestApproval","params":{"command":"fixture"}}'
read_rpc
echo '{"method":"item/agentMessage/delta","params":{"threadId":"t1","turnId":"turn1","delta":"ok"}}'
echo '{"method":"turn/completed","params":{"threadId":"t1","turn":{"id":"turn1","status":"completed"}}}'
"#,
        );
        opts.safety = safety;

        let (tx, mut rx) = mpsc::unbounded_channel();
        let (_cancel, cancel_rx) = watch::channel(false);
        let (_steer, steer_rx) = mpsc::unbounded_channel();
        let mut saw_perm = false;
        let mut saw_done = false;
        tokio::time::timeout(Duration::from_secs(5), async {
            let run = run_agent_turn(AgentKind::Gpt, opts, tx, cancel_rx, steer_rx);
            let listen = async {
                while let Some(ev) = rx.recv().await {
                    match ev {
                        BackendEvent::RequestPermission(req) => {
                            saw_perm = true;
                            req.responder.send(None).unwrap();
                        }
                        BackendEvent::Done { final_text } if final_text == "ok" => {
                            saw_done = true;
                        }
                        _ => {}
                    }
                }
            };
            tokio::join!(run, listen);
        })
        .await
        .unwrap();

        assert!(
            saw_perm && saw_done,
            "missing permission or done for {safety:?}"
        );
        let calls: Vec<Value> = fs::read_to_string(fixture.0.join("requests"))
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(calls[2]["method"], "thread/start");
        assert_eq!(calls[2]["params"]["approvalPolicy"], expected_policy);
        assert_eq!(calls[2]["params"]["sandbox"], expected_sandbox);
        assert_eq!(
            calls[4],
            json!({"id":42,"jsonrpc":"2.0","result":{"decision":"decline"}})
        );
    }
}
