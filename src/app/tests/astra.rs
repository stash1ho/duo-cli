use super::fixtures::make_test_app;
use crate::{
    actions::{effective_all_keys, ActionId},
    app::state::App,
    config::{ChatKindFilter, ChatScope, DisplayMode},
    types::{AgentKind, ChatListEntry, ChatMessage, MessageRole, ThreadKind},
    ui::{components::Hit, settings_modal::SettingsTab},
};
use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{backend::TestBackend, Terminal};

fn press(app: &mut App, key: KeyCode) {
    app.handle_key(KeyEvent::from(key));
}
fn draw(app: &mut App, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    app.draw_test_frame(&mut term).unwrap();
    term.backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect()
}
fn click(app: &mut App, target: Hit, kind: MouseEventKind) {
    let a = app
        .viewport
        .hits
        .iter()
        .find(|(_, hit)| *hit == target)
        .unwrap_or_else(|| panic!("missing {target:?}"))
        .0;
    assert!(!a.is_empty());
    app.handle_term_event(Event::Mouse(MouseEvent {
        kind,
        column: a.x + a.width / 2,
        row: a.y,
        modifiers: KeyModifiers::NONE,
    }));
}
const LEFT: MouseEventKind = MouseEventKind::Down(MouseButton::Left);

#[test]
fn three_modes_reclaim_rows_preserve_editor_and_anchor() {
    let mut app = make_test_app();
    app.insert_str("Проверь каталог 界");
    for i in 0..80 {
        app.thread
            .messages
            .push(ChatMessage::basic(MessageRole::User, format!("Строка {i}")));
    }
    app.scroll.anchor_top = Some(12);
    let cursor = app.input.cursor_col;
    draw(&mut app, 100, 30);
    let h = app.viewport.feed_rect.height;
    for (mode, delta) in [
        (DisplayMode::Minimal, 1),
        (DisplayMode::Focus, 2),
        (DisplayMode::Standard, 0),
    ] {
        if mode == DisplayMode::Minimal {
            app.handle_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::ALT));
        } else {
            press(&mut app, KeyCode::F(8));
        }
        let frame = draw(&mut app, 100, 30);
        assert!(frame.contains(mode.label()));
        assert_eq!(app.config.display_mode(), mode);
        assert_eq!(app.viewport.feed_rect.height, h + delta);
        assert_eq!(app.scroll.anchor_top, Some(12));
        assert_eq!(app.input.lines, ["Проверь каталог 界"]);
        assert_eq!(app.input.cursor_col, cursor);
        assert_eq!(
            toml::from_str::<crate::config::AppConfig>(&toml::to_string(&app.base_config).unwrap())
                .unwrap()
                .display_mode(),
            mode
        );
    }
}

#[test]
fn clear_from_all_entry_points_requires_explicit_consent() {
    for source in 0..3 {
        let mut app = make_test_app();
        app.thread
            .messages
            .push(ChatMessage::basic(MessageRole::User, "Не удалять"));
        app.input.pending_images.push("external.png".into());
        match source {
            0 => app.handle_slash_command("/clear"),
            1 => {
                app.config
                    .custom_keybinds
                    .insert("clear_chat".into(), "F7".into());
                press(&mut app, KeyCode::F(7));
            }
            _ => {
                app.open_command_palette();
                app.handle_paste("/clear");
                press(&mut app, KeyCode::Enter);
            }
        }
        assert!(!app.modals.confirmation.unwrap().accept);
        app.handle_paste("y");
        assert_eq!(app.thread.messages.len(), 1);
        assert_eq!(app.input.pending_images.len(), 1);
        press(&mut app, KeyCode::Enter);
        assert!(app.modals.confirmation.is_none());
        assert_eq!(app.thread.messages.len(), 1);
        app.handle_slash_command("/clear");
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Enter);
        assert!(app.thread.messages.is_empty());
        assert!(app.input.pending_images.is_empty());
    }
}

#[test]
fn palette_keeps_disabled_action_and_selects_exact_mode() {
    let mut app = make_test_app();
    app.open_command_palette();
    app.handle_paste("/clear");
    press(&mut app, KeyCode::Enter);
    assert!(app.modals.command_palette.open);
    assert_eq!(app.modals.command_palette.query, "/clear");
    assert!(draw(&mut app, 80, 24).contains("Недоступно"));
    app.open_command_palette();
    app.handle_paste("/compact minimal");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.config.display_mode(), DisplayMode::Minimal);
    assert!(!app.modals.command_palette.open);
}

#[test]
fn history_mouse_targets_follow_filter_menu_and_scroll() {
    for (w, h) in [
        (80, 24),
        (100, 30),
        (120, 35),
        (140, 42),
        (160, 50),
        (200, 60),
    ] {
        let mut app = make_test_app();
        let s = &mut app.modals.chat_list;
        s.open = true;
        s.scope = ChatScope::AllPc;
        s.current_workspace = "/tmp".into();
        s.items = (0..60)
            .map(|i| ChatListEntry {
                title: format!("Диалог {i} 界"),
                id: format!("internal-only-{i}"),
                updated_at: "2026-01-01 09:00".into(),
                sort_ts: 100 - i,
                kind: if i % 2 == 0 {
                    ThreadKind::Agy
                } else {
                    ThreadKind::Gpt
                },
                workspaces: vec![if i < 30 { "/tmp".into() } else { "/alt".into() }],
                pinned: i == 0,
                duo_thread_id: None,
                agy_id: None,
                codex_id: None,
            })
            .collect();
        s.reindex();
        s.selected = 58;
        let frame = draw(&mut app, w, h);
        assert!(frame.contains("Диалог 58"));
        assert!(!frame.contains("internal-only"));
        click(
            &mut app,
            Hit::Chat(58),
            MouseEventKind::Down(MouseButton::Right),
        );
        assert!(draw(&mut app, w, h).contains("Переименовать"));
        click(&mut app, Hit::Menu(1), LEFT);
        assert_eq!(app.modals.chat_list.rename_buf, "Диалог 58 界");
        press(&mut app, KeyCode::Esc);
        draw(&mut app, w, h);
        click(&mut app, Hit::Filter(ChatKindFilter::ChatGpt), LEFT);
        assert_eq!(app.modals.chat_list.filtered().len(), 30);
        draw(&mut app, w, h);
        click(&mut app, Hit::Scope, LEFT);
        assert_eq!(app.modals.chat_list.filtered().len(), 15);
        draw(&mut app, w, h);
        click(&mut app, Hit::Chat(1), MouseEventKind::ScrollDown);
        assert_eq!(
            app.modals.chat_list.current_selection().unwrap().title,
            "Диалог 3 界"
        );
        press(&mut app, KeyCode::Delete);
        app.handle_paste("посторонний запрос");
        assert!(app.modals.chat_list.query.is_empty());
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.modals.chat_list.items.len(), 60);
    }
}

#[test]
fn provider_search_effort_cancel_and_mouse_commit() {
    let mut app = make_test_app();
    app.modals.model_picker.agy_models = crate::store::fallback_agy_models();
    app.modals.model_picker.codex_models = crate::store::fallback_codex_models();
    app.config.codex_model = "gpt-6.2-sol".into();
    app.base_config = app.config.clone();
    let before = app.config.clone();
    for apply in [false, true] {
        app.open_model_picker();
        draw(&mut app, 80, 24);
        click(&mut app, Hit::Provider(AgentKind::Gpt), LEFT);
        app.handle_paste("нет такой модели");
        press(&mut app, KeyCode::Enter);
        assert!(app.modals.model_picker.open);
        app.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        app.handle_paste("astra");
        assert_eq!(app.modals.model_picker.filtered(), [1]);
        draw(&mut app, 100, 30);
        click(&mut app, Hit::Effort(0), LEFT);
        draw(&mut app, 100, 30);
        click(&mut app, if apply { Hit::Apply } else { Hit::Cancel }, LEFT);
        assert!(!app.modals.model_picker.open);
        assert_eq!(app.base_config.agy_model, before.agy_model);
        if apply {
            assert_eq!(app.config.codex_effort, "low");
            assert_eq!(app.config.codex_model, "gpt-6.2-astra");
        } else {
            assert_eq!(app.config.codex_model, before.codex_model);
            assert_eq!(app.config.codex_effort, before.codex_effort);
        }
    }
    app.modals.model_picker.codex_models[1].efforts.clear();
    app.open_model_picker();
    app.modals.model_picker.switch(AgentKind::Gpt);
    assert!(!draw(&mut app, 100, 30).contains("Рассуждение"));
    assert!(!app
        .viewport
        .hits
        .iter()
        .any(|(_, h)| matches!(h, Hit::Effort(_))));
}

#[test]
fn settings_mouse_reset_cancel_and_binding_ownership() {
    let mut app = make_test_app();
    app.base_config
        .custom_keybinds
        .insert("diff".into(), "F1".into());
    app.config = app.base_config.clone();
    assert!(effective_all_keys(
        ActionId::OpenKeys,
        app.config.keymap_profile,
        &app.config.custom_keybinds
    )
    .is_empty());
    app.modals.settings_modal.open_with(&app.base_config);
    draw(&mut app, 80, 24);
    click(&mut app, Hit::Tab(SettingsTab::Interface), LEFT);
    press(&mut app, KeyCode::Right);
    assert_eq!(app.config.display_mode(), DisplayMode::Minimal);
    press(&mut app, KeyCode::Delete);
    assert_eq!(app.config.display_mode(), DisplayMode::Standard);
    press(&mut app, KeyCode::Left);
    assert_eq!(app.config.display_mode(), DisplayMode::Focus);
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.config.display_mode(), DisplayMode::Standard);
    assert_eq!(app.config.custom_keybinds.get("diff").unwrap(), "F1");
}
