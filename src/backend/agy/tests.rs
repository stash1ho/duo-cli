use crate::backend::agy::protocol::{base64_encode, build_agy_acp_args};
use crate::backend::agy::state::AgyAcpState;
use crate::backend::RunOptions;
use crate::types::{BackendEvent, SafetyMode, TaskStatus, ToolCategory, ToolStatus};
use serde_json::json;

#[test]
fn test_base64_encode() {
    assert_eq!(base64_encode(b""), "");
    assert_eq!(base64_encode(b"f"), "Zg==");
    assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
}

#[test]
fn test_build_agy_acp_args_safety_and_add_dir() {
    let base = RunOptions {
        bin_path: "agy".into(),
        workspace: "/tmp".into(),
        model: "gemini-4-neon-high".into(),
        effort: "high".into(),
        safety: SafetyMode::Safe,
        session_id: None,
        prompt: "Привет".into(),
        images: vec!["/home/user/pics/shot.png".into()],
        agy_orch_planner: None,
        agy_orch_executor: None,
    };
    let safe_args = build_agy_acp_args(&base);
    assert_eq!(&safe_args[..2], &["acp", "--stdio"]);
    assert!(safe_args.contains(&"--sandbox".to_string()));
    assert!(safe_args.contains(&"--add-dir".to_string()));
    assert!(safe_args.contains(&"/home/user/pics".to_string()));

    let auto_args = build_agy_acp_args(&RunOptions {
        safety: SafetyMode::Auto,
        ..base
    });
    assert!(auto_args.contains(&"--dangerously-skip-permissions".to_string()));
    assert!(!auto_args.contains(&"--sandbox".to_string()));
}

#[test]
fn test_acp_tool_summary_dedup_and_ask_question() {
    let mut st = AgyAcpState::default();

    let p1 = json!({
        "update": {
            "sessionUpdate": "tool_call",
            "toolCallId": "c1",
            "name": "run_command",
            "args": { "CommandLine": "wc -l src/*.rs" },
            "status": "in_progress"
        }
    });
    let p2 = json!({
        "update": {
            "sessionUpdate": "tool_call_update",
            "toolCallId": "c1",
            "name": "run_command",
            "args": { "CommandLine": "wc -l src/*.rs" },
            "status": "completed"
        }
    });
    let evs1 = st.process_session_update(&p1);
    assert_eq!(evs1.len(), 1);
    assert!(matches!(
        &evs1[0],
        BackendEvent::ToolUpdate(u)
            if u.call_id == "c1"
                && u.status == ToolStatus::Running
                && u.category == ToolCategory::Command
                && u.summary == "agy $ wc -l src/*.rs"
    ));

    let evs2 = st.process_session_update(&p2);
    assert_eq!(evs2.len(), 1);
    assert!(matches!(
        &evs2[0],
        BackendEvent::ToolUpdate(u)
            if u.call_id == "c1" && u.status == ToolStatus::Success
    ));
    assert!(st.process_session_update(&p2).is_empty());

    let plan = json!({
        "update": {
            "sessionUpdate": "plan",
            "entries": [
                { "content": "Прочитать код", "status": "completed" },
                { "content": "Собрать релиз", "status": "in_progress" }
            ]
        }
    });
    let evs_plan = st.process_session_update(&plan);
    assert!(matches!(
        &evs_plan[0],
        BackendEvent::TasksUpdated(steps)
            if steps.len() == 2
                && steps[0].status == TaskStatus::Done
                && steps[1].status == TaskStatus::InProgress
    ));

    let q = json!({
        "update": {
            "sessionUpdate": "tool_call",
            "toolCallId": "c2",
            "name": "ask_question",
            "args": {
                "questions": [{
                    "question": "Какую тему?",
                    "options": ["Светлая", "Тёмная"],
                    "is_multi_select": false
                }]
            }
        }
    });
    let evs_q = st.process_session_update(&q);
    assert!(evs_q.is_empty());
    let parsed = st.pending_questions.as_ref().unwrap();
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].options.len(), 2);
    assert_eq!(parsed[0].options[0].label, "Светлая");

    let chunk = json!({
        "update": {
            "sessionUpdate": "agent_message_chunk",
            "content": { "type": "text", "text": "Готово" }
        }
    });
    let evs_c = st.process_session_update(&chunk);
    assert!(matches!(&evs_c[0], BackendEvent::TextDelta(t) if t == "Готово"));
}
#[test]
fn message_chunks_emit_only_nonempty_deltas_in_order() {
    let mut state = AgyAcpState::default();
    for chunk in ["при", "", "вет🙂"] {
        let events = state.process_session_update(&json!({"update": {
            "sessionUpdate": "agent_message_chunk", "content": {"text":chunk}
        }}));
        if chunk.is_empty() {
            assert!(events.is_empty());
        } else {
            assert!(matches!(events.as_slice(), [BackendEvent::TextDelta(s)] if s == chunk));
        }
    }
    assert_eq!(state.accumulated, "привет🙂");
}
