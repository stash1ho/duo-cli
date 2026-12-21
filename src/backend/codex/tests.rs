use crate::backend::codex::parsing::{
    format_user_input_rpc_response, parse_codex_user_input_questions,
};
use crate::backend::codex::protocol::{codex_safety_params, fallback_input, steer_params};
use crate::backend::codex::state::CodexAppState;
use crate::types::{
    BackendEvent, QuestionAnswer, SafetyMode, SteerMessage, TaskStatus, ToolCategory, ToolStatus,
};
use serde_json::json;
use std::collections::{HashMap, VecDeque};

fn steer(prompt: &str) -> SteerMessage {
    SteerMessage {
        prompt: prompt.into(),
        images: vec![format!("{prompt}.png")],
    }
}

#[test]
fn steer_uses_active_turn_and_shared_input_format() {
    let mut msg = steer("hello");
    msg.images.extend(["  ".into(), " /tmp/photo.jpg ".into()]);
    assert_eq!(
        steer_params("thread", "active", &msg),
        json!({
            "threadId": "thread", "expectedTurnId": "active",
            "input": [
                {"type": "text", "text": "hello", "text_elements": []},
                {"type": "localImage", "path": "hello.png"},
                {"type": "localImage", "path": "/tmp/photo.jpg"}
            ]
        })
    );
}

#[test]
fn started_unlocks_steer_before_start_reply() {
    let mut state = CodexAppState::default();
    state.process_notification("turn/started", &json!({"turn": {"id": "early"}}));
    assert_eq!(state.turn_id.as_deref(), Some("early"));
    state.record_turn(&json!({}));
    assert_eq!(state.turn_id.as_deref(), Some("early"));
}

#[test]
fn reasoning_deltas_update_one_thought_per_item() {
    for method in [
        "item/reasoning/summaryTextDelta",
        "item/reasoning/textDelta",
    ] {
        let mut state = CodexAppState::default();
        for (delta, expected) in [
            ("План", "Thought (План)"),
            (" действий", "Thought (План действий)"),
        ] {
            let events =
                state.process_notification(method, &json!({"itemId": "r", "delta": delta}));
            assert!(matches!(events.as_slice(), [BackendEvent::ToolUpdate(u)]
                    if u.call_id == "r" && u.category == ToolCategory::Thought
                        && u.status == ToolStatus::Thought && u.summary == expected));
        }
        let events = state.process_notification(
            "item/completed",
            &json!({"item": {"id": "r", "type": "reasoning", "summary": []}}),
        );
        assert!(matches!(events.as_slice(), [BackendEvent::ToolUpdate(u)]
                if u.summary == "Thought (План действий)"));
        assert!(state.thoughts.is_empty() && state.accumulated.is_empty());
    }
}

#[test]
fn steer_resets_answer_and_preserves_item_deduplication() {
    let mut state = CodexAppState::default();
    state.process_notification(
        "item/agentMessage/delta",
        &json!({"itemId":"a","delta":"old"}),
    );
    assert!(matches!(
        state.steer_applied(),
        [BackendEvent::SteerApplied(_), BackendEvent::PromptSent]
    ));
    assert!(state.accumulated.is_empty());
    state.process_notification(
        "item/completed",
        &json!({"item":{"type":"agentMessage","id":"a","text":"old"}}),
    );
    state.process_notification(
        "item/agentMessage/delta",
        &json!({"itemId":"b","delta":"new"}),
    );
    assert!(
        matches!(state.finish(&json!({"turn":{"status":"completed"}})),
            BackendEvent::Done { final_text } if final_text == "new")
    );
}

#[test]
fn interrupted_or_failed_turn_never_finishes_with_partial_text() {
    let mut state = CodexAppState::default();
    state.accumulated.push_str("partial");
    for status in ["interrupted", "failed"] {
        assert!(matches!(
            state.finish(&json!({"turn":{"status":status}})),
            BackendEvent::Error(_)
        ));
    }
}

#[test]
fn fallback_preserves_pending_and_queued_messages_in_order() {
    let pending = HashMap::from([(5, steer("b")), (4, steer("a"))]);
    let msg = fallback_input(pending, VecDeque::from([steer("c")])).unwrap();
    assert_eq!(msg.prompt, "a\n\nb\n\nc");
    assert_eq!(msg.images, ["a.png", "b.png", "c.png"]);
}

#[test]
fn test_codex_safety_params_mapping() {
    assert_eq!(
        codex_safety_params(SafetyMode::Plan),
        ("untrusted", "read-only")
    );
    assert_eq!(
        codex_safety_params(SafetyMode::Safe),
        ("on-request", "workspace-write")
    );
    assert_eq!(
        codex_safety_params(SafetyMode::Auto),
        ("never", "workspace-write")
    );
}

#[test]
fn test_codex_app_server_streaming_and_rate_limits() {
    let mut st = CodexAppState::default();

    let e1 = st.process_notification(
        "item/started",
        &json!({ "item": { "id": "cmd1", "type": "commandExecution", "command": "cargo test" } }),
    );
    assert!(matches!(
        &e1[0],
        BackendEvent::ToolUpdate(u)
            if u.call_id == "cmd1"
                && u.status == ToolStatus::Running
                && u.summary == "codex $ cargo test"
    ));

    let e1_done = st.process_notification(
            "item/completed",
            &json!({ "item": { "id": "cmd1", "type": "commandExecution", "command": "cargo test", "exitCode": 1 } }),
        );
    assert!(matches!(
        &e1_done[0],
        BackendEvent::ToolUpdate(u)
            if u.call_id == "cmd1" && u.status == ToolStatus::Error
    ));

    let ep = st.process_notification(
        "turn/plan/updated",
        &json!({ "plan": [
                { "step": "Изучить код", "status": "completed" },
                { "step": "Добавить тесты", "status": "inProgress" }
            ] }),
    );
    assert!(matches!(
        &ep[0],
        BackendEvent::TasksUpdated(steps)
            if steps.len() == 2
                && steps[0].status == TaskStatus::Done
                && steps[1].status == TaskStatus::InProgress
    ));

    let e2 = st.process_notification(
        "item/agentMessage/delta",
        &json!({ "itemId": "m1", "delta": "Привет, " }),
    );
    let e3 = st.process_notification(
        "item/agentMessage/delta",
        &json!({ "itemId": "m1", "delta": "мир!" }),
    );
    assert!(matches!(&e2[0], BackendEvent::TextItemBoundary(id) if id == "m1"));
    assert!(matches!(&e2[1], BackendEvent::TextDelta(s) if s == "Привет, "));
    assert!(matches!(&e3[0], BackendEvent::TextDelta(s) if s == "мир!"));

    // Completed item matching accumulated deltas must not duplicate text.
    let e4 = st.process_notification(
        "item/completed",
        &json!({ "item": { "id": "m1", "type": "agentMessage", "text": "Привет, мир!" } }),
    );
    assert!(e4.is_empty());

    st.process_notification(
            "thread/tokenUsage/updated",
            &json!({ "tokenUsage": { "last": { "inputTokens": 100, "outputTokens": 50, "reasoningOutputTokens": 30 } } }),
        );
    assert_eq!(st.last_usage, Some((100, 50, 30)));

    let e5 = st.process_notification(
        "account/rateLimits/updated",
        &json!({
            "rateLimits": {
                "limitId": "codex",
                "primary": { "usedPercent": 12.0, "resetsAt": 1000 },
                "secondary": { "usedPercent": 45.0, "resetsAt": 2000 }
            }
        }),
    );
    assert!(matches!(
        e5[0],
        BackendEvent::RateLimits {
            codex_5h_used: Some(12.0),
            codex_7d_used: Some(45.0),
            ..
        }
    ));
}

#[test]
fn test_parse_codex_user_input_questions() {
    let params = json!({
        "questions": [{
            "id": "theme_q",
            "header": "Тема",
            "question": "Выбери тему",
            "options": [
                { "label": "Dark", "description": "Тёмная" },
                { "label": "Light", "description": "Светлая" }
            ]
        }]
    });
    let qs = parse_codex_user_input_questions(&params);
    assert_eq!(qs.len(), 1);
    assert_eq!(qs[0].id, "theme_q");
    assert_eq!(qs[0].options.len(), 2);
    assert_eq!(qs[0].options[1].description, "Светлая");
}

#[test]
fn user_input_question_response_uses_exact_answers_shape() {
    let response = format_user_input_rpc_response(Some(vec![QuestionAnswer {
        id: "theme_q".into(),
        answers: vec!["Dark".into()],
    }]));
    assert_eq!(
        response,
        json!({"answers": {"theme_q": {"answers": ["Dark"]}}})
    );
}

#[test]
fn codex_finish_allows_tools_without_final_text_and_maps_cancelled() {
    let mut st = CodexAppState::default();
    st.process_notification(
        "item/started",
        &json!({
            "item": {
                "id": "cmd-c",
                "type": "commandExecution",
                "command": "cargo check"
            }
        }),
    );
    let comp = st.process_notification(
        "item/completed",
        &json!({
            "item": {
                "id": "cmd-c",
                "type": "commandExecution",
                "command": "cargo check",
                "status": "cancelled"
            }
        }),
    );
    assert!(matches!(
        &comp[0],
        BackendEvent::ToolUpdate(u)
            if u.call_id == "cmd-c" && u.status == crate::types::ToolStatus::Cancelled
    ));
    assert!(matches!(
        st.finish(&json!({ "turn": { "status": "completed" } })),
        BackendEvent::Done { final_text } if final_text.is_empty()
    ));
}
