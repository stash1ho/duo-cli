use crate::ui::settings_modal::SettingsTab;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::fixtures::make_test_app;

#[test]
fn test_settings_modal_cancel_and_reset() {
    let mut app = make_test_app();
    app.base_config.scroll_lines_per_tick = 3;
    app.config.scroll_lines_per_tick = 3;
    app.modals.settings_modal.open_with(&app.base_config);
    app.modals.settings_modal.set_tab(SettingsTab::Interface);
    app.modals.settings_modal.selected = 3; // scroll_lines_per_tick

    app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert_eq!(app.config.scroll_lines_per_tick, 4);

    // Esc rolls back changes
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(!app.modals.settings_modal.open);
    assert_eq!(app.config.scroll_lines_per_tick, 3);

    // 'r' resets to AppConfig::default()
    app.base_config.scroll_lines_per_tick = 7;
    app.config.scroll_lines_per_tick = 7;
    app.modals.settings_modal.open_with(&app.base_config);
    app.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
    assert_eq!(app.config.scroll_lines_per_tick, 3);
}

#[test]
fn global_shortcut_precedes_modal_and_chat_list_captures_escape() {
    let mut app = make_test_app();
    app.modals.chat_list.open = true;
    app.modals.chat_list.renaming = true;
    app.modals.model_picker.open = true;
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(!app.modals.chat_list.renaming);
    assert!(app.modals.chat_list.open && app.modals.model_picker.open);
    app.handle_key(KeyEvent::new(KeyCode::Char('й'), KeyModifiers::CONTROL));
    assert!(app.should_quit);
}

#[test]
fn diff_modal_c_copies_current_diff_entry() {
    use crate::ui::diff_modal::DiffEntry;
    let mut app = make_test_app();

    app.modals.diff_modal.open_with(Vec::new());
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
    assert_eq!(app.notice.as_deref(), Some("Нет diff для копирования"));

    app.modals.diff_modal.open_with(vec![DiffEntry {
        title: "src/main.rs".into(),
        diff: "+fn demo() {}".into(),
    }]);
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
    assert_eq!(app.notice.as_deref(), Some("Diff скопирован"));

    app.clear_notice();
    app.handle_key(KeyEvent::new(KeyCode::Char('с'), KeyModifiers::NONE));
    assert_eq!(app.notice.as_deref(), Some("Diff скопирован"));
}
