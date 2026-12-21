use crate::app::state::{
    ActivePermissionOverlay, ActivePlanConfirmOverlay, ActiveQuestionOverlay, InputState,
    ModalState, NoticeState, ScrollState, SearchState, TurnMetrics, ViewportState,
};
use crate::app::tests::fixtures::make_test_app;
use crate::complete::CompletionState;
use crate::orchestrator::PlanDecision;
use crate::types::{AgentKind, PermissionRequest, QuestionRequest};
use crate::ui::chat_list::ChatListState;
use crate::ui::command_palette::CommandPaletteState;
use crate::ui::diff_modal::DiffModalState;
use crate::ui::keys_modal::KeysModalState;
use crate::ui::model_picker::ModelPickerState;
use crate::ui::settings_modal::SettingsModalState;
use crate::ui::theme_picker::ThemePickerState;
use crate::ui::usage_modal::UsageModalState;
use crate::ui::{ScreenCopyBlock, ScreenDotAnchor, ScreenLink};
use crossterm::event::{Event, KeyModifiers, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

fn empty_input() -> InputState {
    InputState {
        lines: vec![String::new()],
        cursor_row: 0,
        cursor_col: 0,
        prompt_history: Vec::new(),
        bash_history: Vec::new(),
        global_prompt_history: Vec::new(),
        global_bash_history: Vec::new(),
        history_idx: None,
        history_draft: None,
        completion: CompletionState::default(),
        completion_req_id: 0,
        paste_req_id: 0,
        input_epoch: 0,
        pending_images: Vec::new(),
        draft_attachments: std::collections::HashSet::new(),
        bash_mode: false,
    }
}

fn empty_modals() -> ModalState {
    ModalState {
        confirmation: None,
        active_plan_confirm: None,
        active_permission: None,
        active_question: None,
        chat_list: ChatListState::default(),
        model_picker: ModelPickerState::default(),
        usage_modal: UsageModalState::default(),
        theme_picker: ThemePickerState::default(),
        settings_modal: SettingsModalState::default(),
        diff_modal: DiffModalState::default(),
        diff_req_id: 0,
        keys_modal: KeysModalState::default(),
        command_palette: CommandPaletteState::default(),
    }
}

#[test]
fn scroll_state_smooth_easing_and_render_clamp() {
    let mut s = ScrollState {
        max: 60,
        ..ScrollState::default()
    };
    s.scroll_up(25, true);
    assert!(s.is_scrolled_up());
    assert_eq!(s.anim_target, Some(35));

    for _ in 0..50 {
        s.step_smooth();
        if s.anim_target.is_none() {
            break;
        }
    }
    assert_eq!(s.anchor_top, Some(35));
    assert_eq!(s.anim_target, None);

    // Shrinking max below anchor reattaches cleanly to bottom (`None`).
    s.sync_after_render(20, Some(Rect::new(0, 10, 10, 1)));
    assert_eq!(s.max, 20);
    assert_eq!(s.anchor_top, None);
    assert!(s.bottom_bar.is_some());
    assert!(!s.is_scrolled_up());
}

#[test]
fn search_state_open_sync_and_cycle_without_app() {
    let mut sr = SearchState::default();
    sr.open(Some("  запрос  "));
    assert!(sr.active);
    assert!(!sr.typing);
    assert_eq!(sr.query, "запрос");
    assert!(sr.pending_jump);

    sr.sync_matches(vec![10, 40, 80]);
    assert_eq!(sr.active_line(), Some(10));
    assert!(sr.advance_prev());
    assert_eq!(sr.active_line(), Some(80));
    assert!(sr.advance_next());
    assert_eq!(sr.active_line(), Some(10));
    assert_eq!(sr.jump_target(20, 100), Some(0));

    // Syncing fewer matches clamps current index safely.
    sr.current = 2;
    sr.sync_matches(vec![5]);
    assert_eq!(sr.current, 0);
    assert_eq!(sr.active_line(), Some(5));

    sr.close();
    assert!(!sr.active);
    assert!(sr.query.is_empty());
    assert!(sr.matches.is_empty());
}

#[test]
fn input_state_utf8_editing_cursor_and_history_isolated() {
    let mut inp = empty_input();
    assert!(inp.is_empty());

    inp.insert_str("привет мир\nвторая строка");
    assert!(!inp.is_empty());
    assert_eq!(inp.cursor_row, 1);
    inp.move_word_left();
    assert_eq!(inp.cursor_col, 7);
    inp.delete_word_forward();
    assert_eq!(inp.lines[1], "вторая ");
    inp.move_up();
    assert_eq!(inp.cursor_row, 0);
    inp.backspace();
    assert_eq!(inp.lines[0], "приветмир");

    InputState::push_history_entry(&mut inp.prompt_history, "старый запрос");
    InputState::push_history_entry(&mut inp.prompt_history, "новый запрос");
    inp.history_up();
    assert_eq!(inp.lines, vec!["новый запрос"]);
    inp.history_up();
    assert_eq!(inp.lines, vec!["старый запрос"]);
    inp.history_down();
    assert_eq!(inp.lines, vec!["новый запрос"]);
    inp.history_down();
    assert_eq!(inp.lines, vec!["приветмир", "вторая "]);
    assert_eq!(inp.take_text(), "приветмир\nвторая ");
    assert!(inp.is_empty());
}

#[test]
fn modal_state_flags_and_cancel_overlays() {
    let mut m = empty_modals();
    assert!(!m.any_modal_open());
    assert!(!m.any_prompt_overlay_open());
    assert!(!m.any_interactive_open());

    m.settings_modal.open = true;
    assert!(m.any_modal_open());
    assert!(m.any_interactive_open());
    m.settings_modal.open = false;

    let (plan_tx, mut plan_rx) = oneshot::channel();
    let (perm_tx, mut perm_rx) = oneshot::channel();
    let (q_tx, mut q_rx) = oneshot::channel();
    m.active_plan_confirm = Some(ActivePlanConfirmOverlay {
        responder: plan_tx,
        selected: 0,
        typing_revision: false,
        revision_buf: String::new(),
    });
    m.active_permission = Some(ActivePermissionOverlay {
        req: PermissionRequest {
            agent: AgentKind::Gpt,
            title: "cmd".into(),
            detail: "ls".into(),
            options: Vec::new(),
            responder: perm_tx,
        },
        selected: 0,
    });
    m.active_question = Some(ActiveQuestionOverlay {
        req: QuestionRequest {
            agent: AgentKind::Gpt,
            questions: Vec::new(),
            responder: Some(q_tx),
        },
        current_q: 0,
        selected_opt: 0,
        multi_selected: Vec::new(),
        collected: Vec::new(),
        typing_custom: false,
        custom_buf: String::new(),
    });
    assert!(m.any_prompt_overlay_open());

    m.cancel_overlays();
    assert!(!m.any_prompt_overlay_open());
    assert!(matches!(plan_rx.try_recv(), Ok(PlanDecision::Cancel)));
    assert_eq!(perm_rx.try_recv(), Ok(None));
    assert!(matches!(q_rx.try_recv(), Ok(None)));
}

#[test]
fn viewport_state_hover_pointer_and_hit_rects() {
    let mut vp = ViewportState::default();
    vp.apply_feed_geometry(
        vec![ScreenLink {
            y: 3,
            x_start: 2,
            x_end: 10,
            url: "https://example.org".into(),
            link_id: 1,
        }],
        vec![ScreenCopyBlock {
            y_start: 5,
            y_end: 8,
            btn_y: 5,
            btn_x_start: 10,
            btn_x_end: 22,
            text: "code".into(),
            label: "код",
        }],
        vec![ScreenDotAnchor {
            y: 2,
            x_start: 1,
            x_end: 3,
        }],
        Vec::new(),
        std::sync::Arc::from([]),
        Rect::new(1, 0, 40, 15),
        Vec::new(),
        Rect::new(1, 16, 40, 3),
        Vec::new(),
        Vec::new(),
    );

    assert!(vp.contains_feed(5, 5));
    assert!(!vp.contains_feed(0, 5));
    assert!(vp.contains_input(5, 17));
    assert!(!vp.contains_input(5, 19));

    vp.mouse_pos = Some((4, 3));
    vp.update_hover(false, None);
    assert_eq!(vp.hovered_link.as_deref(), Some("https://example.org"));
    assert!(vp.want_pointer());

    // Bottom bar occludes hover.
    vp.update_hover(false, Some(Rect::new(0, 3, 20, 1)));
    assert!(vp.hovered_link.is_none());
    assert!(!vp.want_pointer());

    // Copy button hover sets pointer.
    vp.mouse_pos = Some((12, 5));
    vp.update_hover(false, None);
    assert!(vp.hovered_copy_btn);
    assert!(vp.want_pointer());

    // Blocked (modal open) clears hover.
    vp.update_hover(true, None);
    assert!(!vp.hovered_copy_btn);
    assert!(!vp.want_pointer());
}

#[test]
fn turn_metrics_delta_and_usage_accounting() {
    let mut m = TurnMetrics::default();
    m.reset();
    assert!(m.turn_started_at.is_some());
    m.mark_prompt_sent();
    assert!(m.prompt_sent_at.is_some());

    m.record_delta("hello ");
    m.record_delta("world");
    assert_eq!(m.delta_chunks, 2);
    assert_eq!(m.stream_chars, 11);

    assert_eq!(m.record_agy_usage(100, 40, true), (100, 40));
    assert_eq!(m.record_agy_usage(150, 70, true), (50, 30));
    assert_eq!(m.record_agy_usage(120, 50, true), (0, 0));
    assert_eq!(m.record_agy_usage(20, 10, false), (20, 10));

    m.clear();
    assert!(m.turn_started_at.is_none());
    assert_eq!(m.delta_chunks, 0);
    assert_eq!(m.turn_agy_in, 0);
}

#[test]
fn notice_state_set_expire_and_clear() {
    let mut n = NoticeState::default();
    assert!(n.as_deref().is_none());
    n.set("сохранено");
    assert_eq!(n.as_deref(), Some("сохранено"));
    assert!(!n.expire_if_elapsed(Duration::from_secs(60)));

    n.at = Some(Instant::now() - Duration::from_secs(5));
    assert!(n.expire_if_elapsed(Duration::from_secs(4)));
    assert!(n.as_deref().is_none());
}

#[test]
fn mouse_move_left_margin_redraws_only_on_dot_hover_change() {
    let mut app = make_test_app();
    app.viewport.dot_anchors.push(ScreenDotAnchor {
        y: 4,
        x_start: 1,
        x_end: 3,
    });
    let move_ev = |col: u16, row: u16| {
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: col,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };

    // Non-dot cells in columns 0..=3 must not trigger redraws.
    app.needs_redraw = false;
    for (c, r) in [(0, 1), (1, 1), (2, 1), (3, 1), (0, 4), (3, 4)] {
        app.handle_term_event(move_ev(c, r));
        assert!(
            !app.needs_redraw,
            "unexpected redraw at ({c}, {r}) outside dot anchor"
        );
    }

    // Entering dot triggers exactly one redraw; staying inside same dot triggers none.
    app.handle_term_event(move_ev(1, 4));
    assert!(app.needs_redraw);
    assert_eq!(app.viewport.hovered_dot, Some(4));

    app.needs_redraw = false;
    app.handle_term_event(move_ev(2, 4));
    assert!(!app.needs_redraw);
    assert_eq!(app.viewport.hovered_dot, Some(4));

    // Leaving dot triggers one redraw.
    app.handle_term_event(move_ev(2, 5));
    assert!(app.needs_redraw);
    assert_eq!(app.viewport.hovered_dot, None);

    // When modal is open, hovering over dot does not trigger redraw.
    app.needs_redraw = false;
    app.modals.settings_modal.open = true;
    app.handle_term_event(move_ev(1, 4));
    assert!(!app.needs_redraw);
    assert_eq!(app.viewport.hovered_dot, None);
}

#[test]
fn resize_event_and_mouse_scroll_click_drag_behavior() {
    use crossterm::event::MouseButton;

    let mut app = make_test_app();
    app.needs_redraw = false;
    app.handle_term_event(Event::Resize(120, 40));
    assert!(app.needs_redraw);

    // Wheel scroll updates open diff_modal, keys_modal (clamped), and usage_modal.
    let scroll_ev = |kind| {
        Event::Mouse(MouseEvent {
            kind,
            column: 10,
            row: 10,
            modifiers: KeyModifiers::NONE,
        })
    };
    app.modals.diff_modal.open = true;
    app.modals.diff_modal.scroll = 0;
    app.handle_term_event(scroll_ev(MouseEventKind::ScrollDown));
    assert_eq!(app.modals.diff_modal.scroll, 3);
    app.handle_term_event(scroll_ev(MouseEventKind::ScrollUp));
    assert_eq!(app.modals.diff_modal.scroll, 0);
    app.modals.diff_modal.open = false;

    app.modals.keys_modal.open = true;
    app.modals
        .keys_modal
        .set_tab(crate::ui::keys_modal::KeysTab::Commands);
    app.modals.keys_modal.scroll = 999;
    app.handle_term_event(scroll_ev(MouseEventKind::ScrollDown));
    assert!(app.modals.keys_modal.scroll < 999);
    app.modals.keys_modal.open = false;

    app.modals.usage_modal.open = true;
    app.modals.usage_modal.scroll = 0;
    app.handle_term_event(scroll_ev(MouseEventKind::ScrollDown));
    assert_eq!(app.modals.usage_modal.scroll, 2);
    app.modals.usage_modal.open = false;

    // Left-click on bottom_bar jumps back to bottom.
    app.scroll.anchor_top = Some(5);
    app.scroll.max = 50;
    app.scroll.bottom_bar = Some(Rect::new(10, 20, 15, 1));
    app.handle_term_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 12,
        row: 20,
        modifiers: KeyModifiers::NONE,
    }));
    assert!(app.scroll.anchor_top.is_none());
    app.scroll.bottom_bar = None;

    // Left-click on copy button copies block text.
    app.viewport.copy_blocks.push(ScreenCopyBlock {
        y_start: 2,
        y_end: 6,
        btn_y: 2,
        btn_x_start: 20,
        btn_x_end: 32,
        text: "let x = 42;".into(),
        label: "код",
    });
    app.handle_term_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 22,
        row: 2,
        modifiers: KeyModifiers::NONE,
    }));
    assert_eq!(app.notice.as_deref(), Some("Скопирован блок (код)"));

    // Drag selection + release respects auto_copy_selection flag.
    app.viewport.feed_rect = Rect::new(1, 0, 40, 10);
    app.viewport.feed_rows = vec![crate::ui::SelectableRow {
        text: "selected sample".into(),
        ..Default::default()
    }];
    app.config.auto_copy_selection = false;
    app.handle_term_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 1,
        row: 0,
        modifiers: KeyModifiers::NONE,
    }));
    app.handle_term_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: 8,
        row: 0,
        modifiers: KeyModifiers::NONE,
    }));
    app.handle_term_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: 8,
        row: 0,
        modifiers: KeyModifiers::NONE,
    }));
    assert!(app.selection.mouse.is_some());
    assert!(!app.selection.mouse.unwrap().active);

    app.config.auto_copy_selection = true;
    app.handle_term_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 1,
        row: 0,
        modifiers: KeyModifiers::NONE,
    }));
    app.handle_term_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: 8,
        row: 0,
        modifiers: KeyModifiers::NONE,
    }));
    app.handle_term_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: 8,
        row: 0,
        modifiers: KeyModifiers::NONE,
    }));
    assert!(app.selection.mouse.is_none());
    assert_eq!(app.notice.as_deref(), Some("Выделенный текст скопирован"));
}

#[test]
fn tracked_thread_bumps_rev_and_feed_cache_tracks_toggles() {
    use crate::types::{ChatMessage, MessageRole};
    use ratatui::{backend::TestBackend, Terminal};

    let mut app = make_test_app();
    let r0 = app.thread.rev();
    let _ = app.thread.title.len();
    assert_eq!(app.thread.rev(), r0, "reads must not bump revision");

    app.thread.messages.push(ChatMessage::basic(
        MessageRole::Tool(AgentKind::Gemini),
        "agy: read file.rs",
    ));
    let r1 = app.thread.rev();
    assert!(r1 > r0, "messages.push must bump revision");

    app.thread.title = "Updated title".into();
    let r2 = app.thread.rev();
    assert!(r2 > r1, "field mutation must bump revision");

    let mut assistant = ChatMessage::basic(MessageRole::Assistant(AgentKind::Gemini), "hello");
    assistant.response_secs = Some(2.5);
    assistant.tokens_per_sec = Some(40.0);
    app.thread.messages.push(assistant);
    app.thread.replace(app.thread.clone());
    assert!(app.thread.rev() > r2, "replace must bump revision");

    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    let screen_text = |term: &Terminal<TestBackend>| -> String {
        term.backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect()
    };

    app.draw_test_frame(&mut terminal).unwrap();
    let before_mut = screen_text(&terminal);
    assert!(before_mut.contains("hello"));

    // Mutate message in place -> TrackedThread bumps rev -> frame reflects change.
    app.thread.messages[1].content = "world_updated".into();
    app.draw_test_frame(&mut terminal).unwrap();
    let after_mut = screen_text(&terminal);
    assert!(after_mut.contains("world_updated"));

    // Toggle show_tool_details with unchanged thread_rev -> cache invalidates cleanly.
    let rev_before_toggle = app.thread.rev();
    app.show_tool_details = false;
    app.draw_test_frame(&mut terminal).unwrap();
    let collapsed = screen_text(&terminal);
    app.show_tool_details = true;
    app.draw_test_frame(&mut terminal).unwrap();
    let expanded = screen_text(&terminal);
    assert_eq!(app.thread.rev(), rev_before_toggle);
    assert_ne!(collapsed, expanded, "show_tool_details toggle must redraw");

    // Toggle show_response_stats with unchanged thread_rev -> cache invalidates cleanly.
    app.config.show_response_stats = false;
    app.draw_test_frame(&mut terminal).unwrap();
    let no_stats = screen_text(&terminal);
    app.config.show_response_stats = true;
    app.draw_test_frame(&mut terminal).unwrap();
    let with_stats = screen_text(&terminal);
    assert_eq!(app.thread.rev(), rev_before_toggle);
    assert_ne!(
        no_stats, with_stats,
        "show_response_stats toggle must redraw"
    );
}
