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

#[test]
fn settings_and_theme_modals_handle_ru_keys_hex_and_ignore_repeat() {
    use crate::theme::ThemePreset;
    use crate::ui::theme_picker::ThemePickerTab;
    use crossterm::event::KeyEventKind;

    let mut app = make_test_app();
    app.base_config.scroll_lines_per_tick = 3;
    app.config.scroll_lines_per_tick = 3;
    app.modals.settings_modal.open_with(&app.base_config);
    app.modals.settings_modal.set_tab(SettingsTab::Interface);
    app.modals.settings_modal.selected = 3;
    // RU 'д' acts like 'l' (increment), 'р' acts like 'h' (decrement).
    app.handle_key(KeyEvent::new(KeyCode::Char('д'), KeyModifiers::NONE));
    assert_eq!(app.config.scroll_lines_per_tick, 4);
    app.handle_key(KeyEvent::new(KeyCode::Char('р'), KeyModifiers::NONE));
    assert_eq!(app.config.scroll_lines_per_tick, 3);
    // Repeat on Tab or 'r' must be ignored.
    app.handle_key(KeyEvent::new_with_kind(
        KeyCode::Tab,
        KeyModifiers::NONE,
        KeyEventKind::Repeat,
    ));
    assert_eq!(app.modals.settings_modal.active_tab, SettingsTab::Interface);
    app.base_config.scroll_lines_per_tick = 7;
    app.handle_key(KeyEvent::new_with_kind(
        KeyCode::Char('r'),
        KeyModifiers::NONE,
        KeyEventKind::Repeat,
    ));
    assert_eq!(app.base_config.scroll_lines_per_tick, 7);
    // Press 'к' (RU 'r') resets to default; Esc rolls back to original.
    app.handle_key(KeyEvent::new(KeyCode::Char('к'), KeyModifiers::NONE));
    assert_eq!(app.base_config.scroll_lines_per_tick, 3);
    app.base_config.scroll_lines_per_tick = 9;
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!(app.base_config.scroll_lines_per_tick, 3);

    // Theme picker: RU navigation, HEX valid/invalid, Repeat ignored, Esc rollback.
    app.theme = crate::theme::Theme::from_preset(ThemePreset::Midnight);
    let orig_accent = app.theme.accent.clone();
    app.modals.theme_picker.open_with(&app.theme);
    app.handle_key(KeyEvent::new_with_kind(
        KeyCode::Tab,
        KeyModifiers::NONE,
        KeyEventKind::Repeat,
    ));
    assert_eq!(app.modals.theme_picker.active_tab, ThemePickerTab::Presets);
    app.handle_key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE));
    assert_eq!(app.modals.theme_picker.active_tab, ThemePickerTab::Colors);
    // Open HEX edit via RU 'у' ('e').
    app.handle_key(KeyEvent::new(KeyCode::Char('у'), KeyModifiers::NONE));
    assert!(app.modals.theme_picker.editing_hex);
    app.modals.theme_picker.hex_buf = "bad".into();
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(
        app.notice.as_deref(),
        Some("Неверный HEX (пример: #7aa2f7)")
    );
    app.modals.theme_picker.hex_buf = "#123456".into();
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(!app.modals.theme_picker.editing_hex);
    // Esc restores original theme.
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(!app.modals.theme_picker.open);
    assert_eq!(app.theme.accent, orig_accent);
}

#[test]
fn keys_usage_and_model_modals_navigate_and_cancel() {
    use crate::config::KeymapProfile;
    use crate::ui::keys_modal::KeysTab;

    let mut app = make_test_app();
    app.open_keys_modal();
    app.handle_key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
    let scrolled = app.modals.keys_modal.scroll;
    assert!(scrolled > 0);
    app.handle_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
    assert!(app.modals.keys_modal.scroll < 100);
    app.handle_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
    assert_eq!(app.modals.keys_modal.active_tab, KeysTab::Actions);
    app.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE));
    assert_ne!(app.base_config.keymap_profile, KeymapProfile::Standard);
    app.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    assert_eq!(app.base_config.keymap_profile, KeymapProfile::Standard);
    app.handle_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(!app.modals.keys_modal.open);

    // Usage modal scroll and close.
    app.modals.usage_modal.open = true;
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(app.modals.usage_modal.scroll, 1);
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(!app.modals.usage_modal.open);

    // Model picker open, navigate, and Esc cancel.
    app.open_model_picker();
    assert!(app.modals.model_picker.open);
    app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(!app.modals.model_picker.open);
}

#[test]
fn permission_and_plan_confirm_overlays_send_expected_decisions() {
    use crate::app::state::{ActivePermissionOverlay, ActivePlanConfirmOverlay};
    use crate::orchestrator::PlanDecision;
    use crate::types::{AgentKind, PermissionOption, PermissionRequest};
    use tokio::sync::oneshot;

    let mut app = make_test_app();
    let mk_perm = || {
        let (tx, rx) = oneshot::channel();
        let req = PermissionRequest {
            agent: AgentKind::Gpt,
            title: "Run".into(),
            detail: "cmd".into(),
            options: vec![
                PermissionOption {
                    id: "allow".into(),
                    label: "Allow".into(),
                    is_allow: true,
                },
                PermissionOption {
                    id: "deny".into(),
                    label: "Deny".into(),
                    is_allow: false,
                },
            ],
            responder: tx,
        };
        (ActivePermissionOverlay { req, selected: 0 }, rx)
    };

    let (p1, mut rx1) = mk_perm();
    app.modals.active_permission = Some(p1);
    app.handle_key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
    assert_eq!(rx1.try_recv().ok().flatten().as_deref(), Some("allow"));

    let (p2, mut rx2) = mk_perm();
    app.modals.active_permission = Some(p2);
    app.handle_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
    assert_eq!(rx2.try_recv().ok().flatten().as_deref(), Some("deny"));

    let (p3, mut rx3) = mk_perm();
    app.modals.active_permission = Some(p3);
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!(rx3.try_recv(), Ok(None));

    // Plan confirm: Approve ('1'), Revise ('2' + text + Enter), Cancel (Esc).
    let (ptx1, mut prx1) = oneshot::channel();
    app.modals.active_plan_confirm = Some(ActivePlanConfirmOverlay {
        responder: ptx1,
        selected: 0,
        typing_revision: false,
        revision_buf: String::new(),
    });
    app.handle_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
    assert!(matches!(prx1.try_recv(), Ok(PlanDecision::Approve)));

    let (ptx2, mut prx2) = oneshot::channel();
    app.modals.active_plan_confirm = Some(ActivePlanConfirmOverlay {
        responder: ptx2,
        selected: 0,
        typing_revision: false,
        revision_buf: String::new(),
    });
    app.handle_key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(prx2.try_recv(), Ok(PlanDecision::Revise(s)) if s == "x"));

    let (ptx3, mut prx3) = oneshot::channel();
    app.modals.active_plan_confirm = Some(ActivePlanConfirmOverlay {
        responder: ptx3,
        selected: 0,
        typing_revision: false,
        revision_buf: String::new(),
    });
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(matches!(prx3.try_recv(), Ok(PlanDecision::Cancel)));
}

#[test]
fn permission_overlay_handles_allow_deny_esc_digits_and_ignores_release() {
    use crate::app::state::ActivePermissionOverlay;
    use crate::types::{AgentKind, PermissionOption, PermissionRequest, SafetyMode};
    use crossterm::event::KeyEventKind;
    use tokio::sync::oneshot::{self, error::TryRecvError};

    let mut app = make_test_app();
    let mk_perm = || {
        let (tx, rx) = oneshot::channel();
        let req = PermissionRequest {
            agent: AgentKind::Gpt,
            title: "Run".into(),
            detail: "cmd".into(),
            options: vec![
                PermissionOption {
                    id: "allow".into(),
                    label: "Allow".into(),
                    is_allow: true,
                },
                PermissionOption {
                    id: "deny".into(),
                    label: "Deny".into(),
                    is_allow: false,
                },
            ],
            responder: tx,
        };
        (ActivePermissionOverlay { req, selected: 0 }, rx)
    };

    // Release events are ignored and keep overlay open.
    let (p_rel, mut rx_rel) = mk_perm();
    app.modals.active_permission = Some(p_rel);
    for code in [
        KeyCode::Char('y'),
        KeyCode::Char('1'),
        KeyCode::Esc,
        KeyCode::Enter,
    ] {
        app.handle_key(KeyEvent::new_with_kind(
            code,
            KeyModifiers::NONE,
            KeyEventKind::Release,
        ));
    }
    assert!(app.modals.active_permission.is_some());
    assert!(matches!(rx_rel.try_recv(), Err(TryRecvError::Empty)));

    // Esc -> None.
    app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(app.modals.active_permission.is_none());
    assert_eq!(rx_rel.try_recv(), Ok(None));

    // 'n' and RU 'н' -> deny.
    for ch in ['n', 'н'] {
        let (p, mut rx) = mk_perm();
        app.modals.active_permission = Some(p);
        app.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        assert_eq!(rx.try_recv().ok().flatten().as_deref(), Some("deny"));
    }

    // 'y' and RU 'д' -> allow.
    for ch in ['y', 'д'] {
        let (p, mut rx) = mk_perm();
        app.modals.active_permission = Some(p);
        app.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        assert_eq!(rx.try_recv().ok().flatten().as_deref(), Some("allow"));
    }

    // '2' -> 2nd option.
    let (p_dig, mut rx_dig) = mk_perm();
    app.modals.active_permission = Some(p_dig);
    app.handle_key(KeyEvent::new(KeyCode::Char('0'), KeyModifiers::NONE));
    assert!(app.modals.active_permission.is_some());
    assert!(rx_dig.try_recv().is_err());
    app.handle_key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE));
    assert_eq!(rx_dig.try_recv().ok().flatten().as_deref(), Some("deny"));

    // /mode plan, /mode safe, /mode auto and Ctrl+S cycling.
    app.handle_slash_command("/mode plan");
    assert_eq!(app.safety, SafetyMode::Plan);
    app.handle_slash_command("/mode safe");
    assert_eq!(app.safety, SafetyMode::Safe);
    app.handle_slash_command("/mode auto");
    assert_eq!(app.safety, SafetyMode::Auto);

    app.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    assert_eq!(app.safety, SafetyMode::Plan);
    app.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    assert_eq!(app.safety, SafetyMode::Safe);
    app.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    assert_eq!(app.safety, SafetyMode::Auto);
}
