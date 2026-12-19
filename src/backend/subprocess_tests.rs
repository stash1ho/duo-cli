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
