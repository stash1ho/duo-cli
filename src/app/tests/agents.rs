use crate::app::agents::lifecycle::{compute_effective_tps, estimate_tokens};
use crate::app::state::AppEvent;
use crate::config::BusySendMode;
use crate::types::{AgentKind, BackendEvent, ChatMessage, ChatMode, MessageRole, ToolCallUpdate};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use tokio::sync::mpsc;

use super::fixtures::make_test_app;

#[test]
fn test_compute_effective_tps_single_chunk_vs_stream() {
    // Short fast Cyrillic streamed reply (~12 tokens over 0.14s after 9.3s startup/TTFT)
    // must report real decode speed (~72.9 tok/s), NOT 12/9.3 = 1.3 tok/s!
    let tps_short_fast = compute_effective_tps(12, 12, 20, 17, 6, 0.14, 9.3).unwrap();
    assert!((tps_short_fast - (12.0 * (17.0 / 20.0) / 0.14)).abs() < 0.05);

    // Very fast short stream (30ms across 3 chunks) still measures real decode speed.
    let tps_very_fast = compute_effective_tps(16, 16, 36, 28, 3, 0.03, 24.7).unwrap();
    assert!((tps_very_fast - (16.0 * (28.0 / 36.0) / 0.03)).abs() < 0.1);

    // Tiny unstreamed 1-chunk reply still displays fallback rate instead of disappearing.
    let tps_tiny_single = compute_effective_tps(12, 12, 13, 0, 1, 0.0, 6.9).unwrap();
    assert!((tps_tiny_single - (12.0 / 6.9)).abs() < 0.01);

    // Long single-chunk flush after 14s divides by gen_turn_secs, not 0.05s.
    let tps_single = compute_effective_tps(280, 280, 950, 0, 1, 0.05, 14.0).unwrap();
    assert!((tps_single - 20.0).abs() < 0.01);

    // Smooth multi-chunk stream matching text length uses unbiased post-first-chunk active span.
    let tps_stream = compute_effective_tps(200, 200, 700, 686, 12, 4.0, 10.0).unwrap();
    assert!((tps_stream - 49.0).abs() < 0.05);

    // Multi-step turn with tool calls + short final reply must use gen_turn_secs,
    // NOT divide whole-turn tokens by the final reply's sub-second stream span.
    let tps_multi = compute_effective_tps(1833, 3200, 310, 290, 15, 0.8, 160.0).unwrap();
    assert!((tps_multi - 20.0).abs() < 0.01);

    // Buffered burst delivering 500 tokens in 0.42s (>800 tok/s) falls back to gen_turn_secs.
    let tps_burst = compute_effective_tps(500, 500, 1800, 1700, 5, 0.42, 7.0).unwrap();
    assert!((tps_burst - (500.0 / 7.0)).abs() < 0.01);

    // Cyrillic estimator produces more tokens per char than ASCII.
    assert!(estimate_tokens("Привет мир") > estimate_tokens("Hello wld!"));
}

#[test]
fn test_apply_tool_update_in_place() {
    let mut app = make_test_app();
    app.apply_tool_update(
        AgentKind::Gpt,
        ToolCallUpdate {
            call_id: "c1".to_string(),
            status: crate::types::ToolStatus::Running,
            category: crate::types::ToolCategory::Command,
            summary: "run cargo test".to_string(),
            target: Some("cargo test".to_string()),
            diff: None,
            tool_name: None,
            command: None,
            files: Vec::new(),
            output: None,
            error: None,
        },
    );
    assert_eq!(app.thread.messages.len(), 1);
    assert_eq!(
        app.thread.messages[0].tool_status,
        Some(crate::types::ToolStatus::Running)
    );

    app.apply_tool_update(
        AgentKind::Gpt,
        ToolCallUpdate {
            call_id: "c1".to_string(),
            status: crate::types::ToolStatus::Success,
            category: crate::types::ToolCategory::Command,
            summary: "run cargo test (ok)".to_string(),
            target: None,
            diff: None,
            tool_name: None,
            command: None,
            files: Vec::new(),
            output: None,
            error: None,
        },
    );
    assert_eq!(app.thread.messages.len(), 1);
    assert_eq!(app.thread.messages[0].content, "codex: run cargo test (ok)");
    assert_eq!(
        app.thread.messages[0].tool_status,
        Some(crate::types::ToolStatus::Success)
    );
    assert_eq!(
        app.thread.messages[0].tool_target.as_deref(),
        Some("cargo test")
    );
}

#[test]
fn test_submit_while_busy_queues_prompt_and_esc_restores_it() {
    let mut app = make_test_app();
    app.agent.busy_label = Some("Gemini думает...".to_string());
    app.insert_str("следующий вопрос");
    app.submit_input();

    assert_eq!(app.input.lines, vec![""]);
    assert_eq!(app.agent.queued_prompts.len(), 1);
    assert_eq!(app.agent.queued_prompts[0].text, "следующий вопрос");

    // Esc cancels active run and restores queued prompt back into input box.
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(app.agent.busy_label.is_none());
    assert!(app.agent.queued_prompts.is_empty());
    assert_eq!(app.input.lines, vec!["следующий вопрос"]);
}

#[test]
fn test_send_immediately_steers_active_turn_and_ignores_stale_events() {
    let mut app = make_test_app();
    app.mode = ChatMode::Gpt;
    app.agent.active_agent = Some(AgentKind::Gpt);
    app.agent.active_turn_id = 7;
    app.agent.busy_label = Some("GPT думает...".to_string());
    app.thread
        .messages
        .push(ChatMessage::basic(MessageRole::User, "Первый запрос"));
    app.thread.messages.push(ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gpt),
        "Частичный ",
    ));
    app.agent.streaming_msg_idx = Some(1);

    let (stx, mut srx) = mpsc::unbounded_channel();
    app.agent.steer_tx = Some(stx);

    // Alt+I toggles Queue -> SendImmediately
    assert_eq!(app.config.busy_send_mode, BusySendMode::Queue);
    app.handle_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::ALT));
    assert_eq!(app.config.busy_send_mode, BusySendMode::SendImmediately);

    // Submit while busy in SendImmediately mode steers active turn without queuing.
    app.insert_str("Уточнение сразу");
    app.submit_input();
    assert!(app.agent.queued_prompts.is_empty());
    let steered = srx.try_recv().expect("expected SteerMessage on steer_tx");
    assert_eq!(steered.prompt, "Уточнение сразу");
    assert_eq!(app.thread.messages.len(), 3);
    assert!(matches!(app.thread.messages[2].role, MessageRole::User));
    assert_eq!(app.thread.messages[2].content, "Уточнение сразу");
    assert_eq!(app.agent.streaming_msg_idx, None);

    // Stale events from an older turn_id are ignored cleanly.
    app.handle_app_event(AppEvent::SingleBackend(
        6,
        AgentKind::Gpt,
        BackendEvent::Error("stale cancel".into()),
    ));
    assert!(app.agent.busy_label.is_some());
    assert_eq!(app.thread.messages.len(), 3);
}

#[test]
fn test_apply_tool_update_scopes_to_current_turn_and_no_double_prefix() {
    let mut app = make_test_app();

    // Turn 1: user prompt + thought + completed assistant reply.
    app.thread
        .messages
        .push(ChatMessage::basic(MessageRole::User, "Первый вопрос"));
    app.apply_tool_update(
        AgentKind::Gemini,
        ToolCallUpdate {
            call_id: "agy-thought".into(),
            category: crate::types::ToolCategory::Thought,
            status: crate::types::ToolStatus::Thought,
            summary: "Thought for 5s (turn 1)".into(),
            target: None,
            diff: None,
            tool_name: None,
            command: None,
            files: Vec::new(),
            output: None,
            error: None,
        },
    );
    app.thread.messages.push(ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gemini),
        "Ответ 1",
    ));

    // Turn 2: new user prompt + live streaming slot + new tools.
    app.thread
        .messages
        .push(ChatMessage::basic(MessageRole::User, "Второй вопрос"));
    app.thread.messages.push(ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gemini),
        String::new(),
    ));
    app.agent.streaming_msg_idx = Some(app.thread.messages.len() - 1);

    // Thought in Turn 2 has the same call_id "agy-thought" -> must NOT overwrite Turn 1!
    app.apply_tool_update(
        AgentKind::Gemini,
        ToolCallUpdate {
            call_id: "agy-thought".into(),
            category: crate::types::ToolCategory::Thought,
            status: crate::types::ToolStatus::Thought,
            summary: "Thought for 1s (turn 2)".into(),
            target: None,
            diff: None,
            tool_name: None,
            command: None,
            files: Vec::new(),
            output: None,
            error: None,
        },
    );
    // Empty call_id search_web -> must keep single prefix and NOT collide with another empty call_id.
    app.apply_tool_update(
        AgentKind::Gemini,
        ToolCallUpdate {
            call_id: String::new(),
            category: crate::types::ToolCategory::Other,
            status: crate::types::ToolStatus::Success,
            summary: "agy: search query one".into(),
            target: Some("query one".into()),
            diff: None,
            tool_name: None,
            command: None,
            files: Vec::new(),
            output: None,
            error: None,
        },
    );
    app.apply_tool_update(
        AgentKind::Gemini,
        ToolCallUpdate {
            call_id: String::new(),
            category: crate::types::ToolCategory::Other,
            status: crate::types::ToolStatus::Success,
            summary: "agy: search query two".into(),
            target: Some("query two".into()),
            diff: None,
            tool_name: None,
            command: None,
            files: Vec::new(),
            output: None,
            error: None,
        },
    );

    assert_eq!(
        app.thread.messages[1].content,
        "agy: Thought for 5s (turn 1)"
    );
    assert_eq!(
        app.thread.messages[5].content,
        "agy: Thought for 1s (turn 2)"
    );
    assert_eq!(app.thread.messages[6].content, "agy: search query one");
    assert_eq!(app.thread.messages[7].content, "agy: search query two");
    assert!(app.thread.messages[6].tool_call_id.is_none());
}

#[tokio::test]
async fn failed_turn_preserves_last_synced_idx_for_handoff() {
    let mut app = make_test_app();
    app.config.agy_bin = "/usr/bin/false".into();
    app.thread
        .messages
        .push(ChatMessage::basic(MessageRole::User, "first"));
    app.thread.messages.push(ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gpt),
        "gpt reply",
    ));
    assert_eq!(app.thread.last_synced_agy_idx, 0);

    app.mode = ChatMode::Gemini;
    app.insert_str("continue");
    app.submit_input();
    let turn_id = app.agent.active_turn_id;
    assert_eq!(app.thread.last_synced_agy_idx, 0);

    // Failed turn must not mark unsynced GPT context as already delivered to Gemini.
    app.handle_app_event(AppEvent::SingleBackend(
        turn_id,
        AgentKind::Gemini,
        BackendEvent::Error("boom".into()),
    ));
    assert_eq!(app.thread.last_synced_agy_idx, 0);
    let (retry_prompt, _) =
        crate::backend::build_prompt_with_handoff(&app.thread, AgentKind::Gemini, "retry");
    assert!(retry_prompt.contains("<handoff_context>"));
    assert!(retry_prompt.contains("gpt reply"));

    // Successful turn advances last_synced_agy_idx.
    app.insert_str("retry");
    app.submit_input();
    let turn_id2 = app.agent.active_turn_id;
    app.handle_app_event(AppEvent::SingleBackend(
        turn_id2,
        AgentKind::Gemini,
        BackendEvent::Done {
            final_text: "ok".into(),
        },
    ));
    assert_eq!(app.thread.last_synced_agy_idx, app.thread.messages.len());
}

#[test]
fn quotas_loaded_preserves_live_session_and_newer_rate_limits() {
    use crate::quota::{CodexDiskQuota, DiskQuotaSnapshot};
    let mut app = make_test_app();
    app.agent.active_turn_id = 3;
    app.quota.agy_session_in = 1234;
    app.quota.agy_session_out = 567;
    app.quota.agy_status = "LIMIT".into();
    app.quota.agy_gemini_5h_rem = Some(55.0);

    app.handle_app_event(AppEvent::SingleBackend(
        3,
        AgentKind::Gpt,
        BackendEvent::RateLimits {
            codex_5h_used: Some(42.0),
            codex_5h_reset: Some(9_999_999_999),
            codex_7d_used: Some(15.0),
            codex_7d_reset: Some(9_999_999_999),
        },
    ));
    assert_eq!(app.quota.codex_5h_used, Some(42.0));
    assert!(app.quota.updated_at.is_some());

    app.handle_app_event(AppEvent::QuotasLoaded(Box::new(DiskQuotaSnapshot {
        codex: Some(CodexDiskQuota {
            codex_5h_used: Some(10.0),
            codex_5h_reset: Some(9_999_999_999),
            codex_7d_used: Some(5.0),
            codex_7d_reset: Some(9_999_999_999),
            codex_plan: Some("plus".into()),
            updated_at: Some("2020-01-01T00:00:00Z".into()),
        }),
        agy_5h_tokens: 9000,
        agy_5h_turns: 4,
        ..DiskQuotaSnapshot::default()
    })));

    assert_eq!(app.quota.agy_session_in, 1234);
    assert_eq!(app.quota.agy_session_out, 567);
    assert_eq!(app.quota.agy_status, "LIMIT");
    assert_eq!(app.quota.agy_gemini_5h_rem, Some(55.0));
    assert_eq!(app.quota.codex_5h_used, Some(42.0));
    assert_eq!(app.quota.codex_plan.as_deref(), Some("plus"));
    assert_eq!(app.quota.agy_5h_tokens, 9000);
    assert_eq!(app.quota.agy_5h_turns, 4);
}

#[tokio::test]
async fn queue_fifo_bash_and_alt_up_pop_behavior() {
    use crate::app::state::{ActivePlanConfirmOverlay, QueuedPrompt};
    use tokio::sync::oneshot;

    let mut app = make_test_app();
    app.agent.queued_prompts.push_back(QueuedPrompt {
        text: "echo first".into(),
        images: Vec::new(),
        bash: true,
    });
    app.agent.queued_prompts.push_back(QueuedPrompt {
        text: "second".into(),
        images: Vec::new(),
        bash: false,
    });
    app.agent.queued_prompts.push_back(QueuedPrompt {
        text: "third".into(),
        images: vec!["/tmp/img.png".into()],
        bash: false,
    });

    // Non-empty input refuses Alt+Up pop.
    app.insert_str("draft");
    assert!(!app.pop_queued_to_input());
    assert_eq!(app.agent.queued_prompts.len(), 3);

    // Empty input pops LIFO restoring attached images.
    app.input.lines = vec![String::new()];
    app.input.cursor_row = 0;
    app.input.cursor_col = 0;
    assert!(app.pop_queued_to_input());
    assert_eq!(app.input.lines, vec!["third"]);
    assert_eq!(app.input.pending_images, vec!["/tmp/img.png"]);
    assert_eq!(app.agent.queued_prompts.len(), 2);

    // Busy state and open prompt overlays block FIFO dispatch.
    app.agent.busy_label = Some("busy".into());
    app.maybe_dispatch_queued_prompt();
    assert_eq!(app.agent.queued_prompts.len(), 2);

    app.agent.busy_label = None;
    let (ptx, _prx) = oneshot::channel();
    app.modals.active_plan_confirm = Some(ActivePlanConfirmOverlay {
        responder: ptx,
        selected: 0,
        typing_revision: false,
        revision_buf: String::new(),
    });
    app.maybe_dispatch_queued_prompt();
    assert_eq!(app.agent.queued_prompts.len(), 2);

    // Once idle with no overlay, front bash item is popped FIFO and started.
    app.modals.active_plan_confirm = None;
    app.maybe_dispatch_queued_prompt();
    assert_eq!(app.agent.queued_prompts.len(), 1);
    assert_eq!(app.agent.queued_prompts[0].text, "second");
}

#[tokio::test]
async fn run_loop_batches_queued_text_deltas_into_minimal_redraws() {
    use crate::app::tests::fixtures::make_test_app_with_history;
    use crate::store::{HistoryStore, StorePaths};
    let dir = std::env::temp_dir().join(format!("duo-batch-test-{}", uuid::Uuid::new_v4()));
    let (mut app, rx) =
        make_test_app_with_history(HistoryStore::new_sync(StorePaths::in_dir(&dir)));
    let turn_id = app.agent.next_turn_id();
    app.agent.active_agent = Some(AgentKind::Gemini);
    app.agent.busy_label = Some("Streaming".into());
    app.thread.messages.push(ChatMessage {
        id: "stream-msg".into(),
        role: MessageRole::Assistant(AgentKind::Gemini),
        content: String::new(),
        ..ChatMessage::basic(MessageRole::Assistant(AgentKind::Gemini), "")
    });
    app.agent.streaming_msg_idx = Some(0);
    app.needs_redraw = false;

    let expected: String = (0..50).map(|i| format!("c{i:02} ")).collect();
    for i in 0..50 {
        app.tx
            .send(AppEvent::SingleBackend(
                turn_id,
                AgentKind::Gemini,
                BackendEvent::TextDelta(format!("c{i:02} ")),
            ))
            .unwrap();
    }

    let mut events = futures::stream::pending::<std::io::Result<crossterm::event::Event>>();
    let mut draws = 0usize;
    app.run_loop(rx, &mut events, |a| {
        draws += 1;
        if a.thread.messages[0].content.len() >= expected.len() {
            a.should_quit = true;
        }
        Ok(())
    })
    .await
    .unwrap();

    assert!(draws <= 2, "expected batched redraws <= 2, got {draws}");
    assert_eq!(app.thread.messages[0].content, expected);
}
