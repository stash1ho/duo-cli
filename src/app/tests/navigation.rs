use crate::app::state::{AppEvent, QueuedPrompt};
use crate::backend::bash::BashEvent;
use crate::config::{KeymapProfile, NewChatModePolicy};
use crate::orchestrator::OrchEvent;
use crate::types::{AgentKind, BackendEvent, ChatMessage, ChatMode, MessageRole, SafetyMode};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use tokio::sync::watch;

use super::fixtures::make_test_app;

#[test]
fn test_scroll_up_stays_anchored_on_growth_and_reattaches() {
    let mut app = make_test_app();
    app.config.smooth_scroll = false;
    app.scroll.max = 30;

    // Scroll up 6 lines -> anchored at line 24 from the top.
    app.scroll_up(6);
    assert_eq!(app.scroll.anchor_top, Some(24));
    assert!(app.is_scrolled_up());

    // Simulate streaming growth: max_scroll grows to 50, anchor stays at 24.
    app.scroll.max = 50;
    assert_eq!(app.scroll.anchor_top, Some(24));

    // Scroll down past the new bottom re-attaches auto-follow (`None`).
    app.scroll_down(30);
    assert_eq!(app.scroll.anchor_top, None);
    assert!(!app.is_scrolled_up());
}

#[test]
fn test_new_chat_applies_mode_and_safety_settings() {
    let mut app = make_test_app();
    app.config.default_mode = ChatMode::Gemini;
    app.config.default_safety_mode = SafetyMode::Safe;
    app.config.reset_safety_on_new_chat = true;
    app.config.new_chat_mode = NewChatModePolicy::Gpt;
    app.mode = ChatMode::Orch;
    app.safety = SafetyMode::Auto;

    app.new_chat();
    assert_eq!(app.mode, ChatMode::Gpt);
    assert_eq!(app.safety, SafetyMode::Safe);

    // KeepCurrent preserves current mode, and reset_safety=false preserves current safety.
    app.config.new_chat_mode = NewChatModePolicy::KeepCurrent;
    app.config.reset_safety_on_new_chat = false;
    app.mode = ChatMode::Orch;
    app.safety = SafetyMode::Plan;

    app.new_chat();
    assert_eq!(app.mode, ChatMode::Orch);
    assert_eq!(app.safety, SafetyMode::Plan);

    // UseDefault restores config.default_mode (or last_used_mode if remember_last_mode).
    app.config.new_chat_mode = NewChatModePolicy::UseDefault;
    app.config.default_mode = ChatMode::Gemini;
    app.new_chat();
    assert_eq!(app.mode, ChatMode::Gemini);
}

#[test]
fn test_sync_history_from_thread_promotes_chat_messages_to_top() {
    let mut app = make_test_app();
    app.input.global_prompt_history = vec![
        "старый глобальный запрос".to_string(),
        "первое сообщение чата".to_string(),
    ];
    app.thread.messages = vec![
        ChatMessage::basic(MessageRole::User, "первое сообщение чата"),
        ChatMessage::basic(MessageRole::Assistant(AgentKind::Gemini), "ответ"),
        ChatMessage::basic(MessageRole::User, "последнее сообщение чата"),
    ];
    app.sync_history_from_thread();

    // First Up press selects the last user message of this chat
    app.history_up();
    assert_eq!(app.input.lines, vec!["последнее сообщение чата"]);
    // Second Up press selects the earlier user message of this chat (promoted without duplicate)
    app.history_up();
    assert_eq!(app.input.lines, vec!["первое сообщение чата"]);
    // Third Up press reaches global persistent history
    app.history_up();
    assert_eq!(app.input.lines, vec!["старый глобальный запрос"]);
}

#[test]
fn test_smooth_scroll_step_eases_and_reattaches() {
    let mut app = make_test_app();
    app.config.smooth_scroll = true;
    app.scroll.max = 60;

    app.scroll_up(30);
    assert_eq!(app.scroll.anim_target, Some(30));
    let first_top = app.scroll.anchor_top.expect("should step away from bottom");
    assert!(
        first_top < 60 && first_top > 30,
        "first step {first_top} should ease toward 30"
    );

    for _ in 0..40 {
        app.step_smooth_scroll();
        if app.scroll.anim_target.is_none() {
            break;
        }
    }
    assert_eq!(app.scroll.anim_target, None);
    assert_eq!(app.scroll.anchor_top, Some(30));

    // Scroll back down to the bottom and ensure smooth reattach to None.
    app.scroll_down(30);
    for _ in 0..40 {
        app.step_smooth_scroll();
        if app.scroll.anim_target.is_none() {
            break;
        }
    }
    assert_eq!(app.scroll.anim_target, None);
    assert_eq!(app.scroll.anchor_top, None);
    assert!(!app.is_scrolled_up());
}

#[test]
fn test_keymap_profile_ctrl_f_search_vs_readline() {
    let mut app = make_test_app();
    app.config.keymap_profile = KeymapProfile::Standard;
    app.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
    assert!(app.search.active);
    assert!(app.search.typing);

    app.close_search();
    app.config.keymap_profile = KeymapProfile::Readline;
    app.insert_str("abc");
    app.input.cursor_col = 0;
    app.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
    assert!(!app.search.active);
    assert_eq!(app.input.cursor_col, 1);

    // Ctrl+/ opens search in Readline profile
    app.handle_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::CONTROL));
    assert!(app.search.active);
    app.close_search();

    // '?' opens keys modal when input is empty
    app.input.lines = vec![String::new()];
    app.input.cursor_col = 0;
    app.handle_key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
    assert!(app.modals.keys_modal.open);
    app.modals.keys_modal.open = false;

    // Custom keybind overrides action shortcut
    app.config
        .custom_keybinds
        .insert("diff".into(), "F6".into());
    app.handle_key(KeyEvent::new(KeyCode::F(6), KeyModifiers::NONE));
    assert!(app.modals.diff_modal.open);
}

#[test]
fn test_fork_and_search_navigation() {
    let mut app = make_test_app();
    let orig_id = app.thread.id.clone();
    app.thread.agy_session_id = Some("agy-123".into());
    app.thread
        .messages
        .push(ChatMessage::basic(MessageRole::User, "hello world"));
    app.thread.messages.push(ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gemini),
        "reply one",
    ));

    app.handle_slash_command("/fork My Branch");
    assert_ne!(app.thread.id, orig_id);
    assert_eq!(app.thread.title, "My Branch");
    assert!(app.thread.agy_session_id.is_none());
    // Original 2 messages + system fork notice
    assert_eq!(app.thread.messages.len(), 3);

    // Search navigation (n / N)
    app.scroll.max = 100;
    app.viewport.feed_rect = Rect::new(0, 0, 80, 20);
    app.search.active = true;
    app.search.typing = false;
    app.search.query = "hello".into();
    app.search.matches = vec![15, 70];
    app.search.current = 0;

    app.handle_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
    assert_eq!(app.search.current, 1);
    assert_eq!(app.scroll.anchor_top, Some(60));

    app.handle_key(KeyEvent::new(KeyCode::Char('N'), KeyModifiers::SHIFT));
    assert_eq!(app.search.current, 0);
    assert_eq!(app.scroll.anchor_top, Some(5));
}

#[test]
fn new_chat_cancels_turn_and_discards_late_events_and_queue() {
    let mut app = make_test_app();
    let old = app.thread.id.clone();
    let (tx, rx) = watch::channel(false);
    app.agent.cancel_tx = Some(tx);
    app.agent.active_turn_id = 17;
    app.agent.busy_label = Some("busy".into());
    app.agent.queued_prompts.push_back(QueuedPrompt {
        text: "later".into(),
        images: vec![],
        bash: false,
    });
    app.input.pending_images.push("pending.png".into());
    app.search.active = true;
    app.scroll.anchor_top = Some(2);
    app.new_chat();
    assert_ne!(app.thread.id, old);
    assert!(*rx.borrow());
    assert!(app.agent.queued_prompts.is_empty() && app.input.pending_images.is_empty());
    assert!(!app.search.active);
    assert_eq!(app.scroll.anchor_top, None);
    app.handle_app_event(AppEvent::SingleBackend(
        17,
        AgentKind::Gpt,
        BackendEvent::SessionId(AgentKind::Gpt, "old".into()),
    ));
    app.handle_app_event(AppEvent::Orch(17, OrchEvent::Aborted("old".into())));
    app.handle_app_event(AppEvent::Bash(17, BashEvent::Output("old".into())));
    assert!(app.thread.codex_session_id.is_none());
    assert!(app.thread.messages.is_empty());
}

#[test]
fn stale_bash_cd_result_is_ignored_after_cancel_or_new_chat() {
    let mut app = make_test_app();
    let orig_ws = app.thread.workspace.clone();
    app.agent.active_turn_id = 42;
    app.agent.busy_label = Some("active turn".into());

    app.handle_app_event(AppEvent::BashCdResult {
        turn_id: 41,
        command: "cd /".into(),
        result: Some(Ok("/".into())),
    });

    assert_eq!(app.agent.busy_label.as_deref(), Some("active turn"));
    assert_eq!(app.thread.workspace, orig_ws);
    assert!(app.thread.messages.is_empty());
}

#[test]
fn search_tab_exits_typing_mode_and_jumps() {
    let mut app = make_test_app();
    app.viewport.feed_rect = Rect::new(0, 0, 80, 20);
    app.scroll.max = 100;
    app.open_search(None);
    assert!(app.search.active);
    assert!(app.search.typing);

    app.handle_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
    app.search.matches = vec![60];
    app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));

    assert!(app.search.active);
    assert!(!app.search.typing);
    assert_eq!(app.search.query, "hi");
    assert_eq!(app.scroll.anchor_top, Some(50));

    // When matches are not populated yet, Tab arms pending_jump for next draw.
    app.search.typing = true;
    app.search.matches.clear();
    app.search.pending_jump = false;
    app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert!(!app.search.typing);
    assert!(app.search.pending_jump);
}
