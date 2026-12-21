use super::fixtures::make_test_app;
use crate::actions::{effective_primary_key, find_profile_default_conflicts, ActionId};
use crate::app::state::{ActivePermissionOverlay, ActivePlanConfirmOverlay, QueuedPrompt};
use crate::config::{AppConfig, KeymapProfile};
use crate::orchestrator::PlanDecision;
use crate::types::{
    AgentKind, ChatListEntry, ChatMessage, ChatMode, MessageRole, PermissionOption,
    PermissionRequest, TaskStatus, TaskStep, ThreadKind,
};
use crate::ui::hints::build_context_hints;
use crate::ui::{render_app, MarkdownRenderCache, UiView};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::backend::TestBackend;
use ratatui::Terminal;
use tokio::sync::oneshot;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

fn alt(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::ALT)
}

fn type_str(app: &mut crate::app::state::App, text: &str) {
    for ch in text.chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
}

fn make_ui_view(app: &crate::app::state::App) -> UiView<'_> {
    UiView {
        confirmation: app.modals.confirmation,
        thread: &app.thread,
        thread_rev: Some(app.thread.rev()),
        mode: app.mode,
        bash_mode: app.input.bash_mode,
        orch_dir: app.orch_dir,
        safety: app.safety,
        config: &app.config,
        theme: &app.theme,
        quota: &app.quota,
        input_lines: &app.input.lines,
        cursor_row: app.input.cursor_row,
        cursor_col: app.input.cursor_col,
        busy_label: app.agent.busy_label.as_deref(),
        busy_elapsed_secs: None,
        live_tps: None,
        spinner_tick: app.spinner_tick,
        active_plan_confirm: None,
        active_permission: None,
        active_question: None,
        show_tool_details: app.show_tool_details,
        expanded_tool_groups: &app.expanded_tool_groups,
        tool_groups_ui_rev: app.tool_groups_ui_rev,
        focused_tool_group: app.focused_tool_group.as_deref(),
        scroll_pin_group: None,
        tasks: &app.tasks,
        tasks_expanded: app.tasks_expanded,
        queued_preview: None,
        scroll_anchor_top: app.scroll.anchor_top,
        chat_list: &app.modals.chat_list,
        model_picker: &app.modals.model_picker,
        usage_modal: &app.modals.usage_modal,
        theme_picker: &app.modals.theme_picker,
        settings_modal: &app.modals.settings_modal,
        diff_modal: &app.modals.diff_modal,
        keys_modal: &app.modals.keys_modal,
        command_palette: &app.modals.command_palette,
        recent_actions: &app.recent_actions,
        action_ctx: app.action_context_snapshot(),
        compact_ui: app.config.compact_ui,
        search: None,
        project_config_active: app.active_project_config.is_some(),
        completion: &app.input.completion,
        pending_images: &app.input.pending_images,
        mouse_pos: app.viewport.mouse_pos,
        hovered_link: None,
        feed_selection: None,
        input_mouse_selection: None,
        input_key_selection: None,
        notice: app.notice.as_deref(),
    }
}

fn make_permission_overlay(tx: oneshot::Sender<Option<String>>) -> ActivePermissionOverlay {
    ActivePermissionOverlay {
        req: PermissionRequest {
            agent: AgentKind::Gpt,
            title: "Выполнить команду".to_string(),
            detail: "$ echo test".to_string(),
            options: vec![
                PermissionOption {
                    id: "allow".to_string(),
                    label: "Allow once".to_string(),
                    is_allow: true,
                },
                PermissionOption {
                    id: "deny".to_string(),
                    label: "Deny".to_string(),
                    is_allow: false,
                },
            ],
            responder: tx,
        },
        selected: 0,
    }
}

#[test]
fn default_keybinds_zero_conflicts_across_all_profiles() {
    for profile in [
        KeymapProfile::Standard,
        KeymapProfile::Readline,
        KeymapProfile::VimLite,
    ] {
        let conflicts = find_profile_default_conflicts(profile);
        assert!(
            conflicts.is_empty(),
            "profile {profile:?} has default conflicts: {conflicts:?}"
        );
    }
}

#[test]
fn context_priority_and_capture_blocks_quit() {
    let mut app = make_test_app();

    // Open modal captures input before editor.
    app.open_command_palette();
    app.handle_key(key(KeyCode::Char('a')));
    assert_eq!(app.modals.command_palette.query, "a");
    assert_eq!(app.input.lines, vec![String::new()]);
    app.handle_key(key(KeyCode::Esc));
    assert!(!app.modals.command_palette.open);

    // Capturing mode in /keys blocks Ctrl+Q and Ctrl+C from quitting.
    app.open_keys_modal();
    app.handle_key(key(KeyCode::Enter));
    assert!(app.modals.keys_modal.is_capturing());

    app.handle_key(ctrl('q'));
    assert!(!app.should_quit, "Ctrl+Q must not quit while capturing");
    assert!(app.modals.keys_modal.capture_error.is_some());

    app.handle_key(ctrl('c'));
    assert!(!app.should_quit, "Ctrl+C must not quit while capturing");
    app.handle_key(ctrl('c'));
    assert!(
        !app.should_quit,
        "Second Ctrl+C must not quit while capturing"
    );
}

#[test]
fn ru_layout_consistency_across_chat_list_permissions_plan_confirm() {
    let mut app = make_test_app();

    // 1. chat_list: 'н' cancels delete, 'д' confirms delete.
    app.modals.chat_list.open = true;
    app.modals.chat_list.loading = false;
    app.modals.chat_list.items = vec![ChatListEntry {
        id: "chat-1".to_string(),
        title: "Synthetic chat".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
        sort_ts: 1,
        kind: ThreadKind::Agy,
        agy_id: None,
        codex_id: None,
        duo_thread_id: None,
        workspaces: vec!["/tmp".to_string()],
        pinned: false,
    }];
    app.handle_key(key(KeyCode::Delete));
    assert!(matches!(
        app.modals.confirmation.map(|c| (c.action, c.accept)),
        Some((crate::ui::Destructive::DeleteChat, false))
    ));

    app.handle_key(key(KeyCode::Char('н')));
    assert!(app.modals.confirmation.is_none());
    assert_eq!(app.modals.chat_list.items.len(), 1);

    app.handle_key(key(KeyCode::Delete));
    assert!(matches!(
        app.modals.confirmation.map(|c| c.action),
        Some(crate::ui::Destructive::DeleteChat)
    ));
    app.handle_key(key(KeyCode::Char('д')));
    assert!(app.modals.confirmation.is_none());
    assert!(app.modals.chat_list.items.is_empty());

    app.handle_key(key(KeyCode::Esc));
    assert!(!app.modals.chat_list.open);

    // 2. permissions: 'д' allows, 'н' denies.
    let (tx_allow, mut rx_allow) = oneshot::channel();
    app.modals.active_permission = Some(make_permission_overlay(tx_allow));
    app.handle_key(key(KeyCode::Char('д')));
    assert!(app.modals.active_permission.is_none());
    assert_eq!(rx_allow.try_recv().ok().flatten().as_deref(), Some("allow"));

    let (tx_deny, mut rx_deny) = oneshot::channel();
    app.modals.active_permission = Some(make_permission_overlay(tx_deny));
    app.handle_key(key(KeyCode::Char('н')));
    assert!(app.modals.active_permission.is_none());
    assert_eq!(rx_deny.try_recv().ok().flatten().as_deref(), Some("deny"));

    // 3. plan_confirm: 'д' approves, 'н' cancels.
    let (tx_plan_ok, mut rx_plan_ok) = oneshot::channel();
    app.modals.active_plan_confirm = Some(ActivePlanConfirmOverlay {
        responder: tx_plan_ok,
        selected: 0,
        typing_revision: false,
        revision_buf: String::new(),
    });
    app.handle_key(key(KeyCode::Char('д')));
    assert!(app.modals.active_plan_confirm.is_none());
    assert!(matches!(rx_plan_ok.try_recv(), Ok(PlanDecision::Approve)));
    app.agent.busy_label = None;

    let (tx_plan_no, mut rx_plan_no) = oneshot::channel();
    app.modals.active_plan_confirm = Some(ActivePlanConfirmOverlay {
        responder: tx_plan_no,
        selected: 0,
        typing_revision: false,
        revision_buf: String::new(),
    });
    app.handle_key(key(KeyCode::Char('н')));
    assert!(app.modals.active_plan_confirm.is_none());
    assert!(matches!(rx_plan_no.try_recv(), Ok(PlanDecision::Cancel)));

    // 4. RU hotkeys: Ctrl+'з' opens Command Palette, Alt+'ь' opens Model Picker.
    app.handle_key(ctrl('з'));
    assert!(app.modals.command_palette.open);
    app.handle_key(key(KeyCode::Esc));
    assert!(!app.modals.command_palette.open);

    app.handle_key(alt('ь'));
    assert!(app.modals.model_picker.open);
    app.handle_key(key(KeyCode::Esc));
    assert!(!app.modals.model_picker.open);
}

#[test]
fn command_palette_fuzzy_en_ru_mru_and_disabled_reason() {
    let mut app = make_test_app();

    // Wrong-layout query "vjltkb" ("модели") resolves OpenModels.
    app.handle_key(ctrl('p'));
    assert!(app.modals.command_palette.open);
    type_str(&mut app, "vjltkb");

    let ctx = app.action_context_snapshot();
    let items = app
        .modals
        .command_palette
        .filtered(&app.config, &app.recent_actions, &ctx);
    assert!(
        items.iter().any(|i| i.id == ActionId::OpenModels),
        "expected OpenModels in fuzzy results for 'vjltkb'"
    );
    assert_eq!(
        app.modals
            .command_palette
            .current_action(&app.config, &app.recent_actions, &ctx),
        Some(ActionId::OpenModels)
    );

    // Executing records OpenModels in recent_actions and opens Model Picker.
    app.handle_key(key(KeyCode::Enter));
    assert!(!app.modals.command_palette.open);
    assert!(app.modals.model_picker.open);
    assert_eq!(app.recent_actions.front(), Some(&ActionId::OpenModels));

    app.handle_key(key(KeyCode::Esc));
    assert!(!app.modals.model_picker.open);

    // Reopening with empty query promotes OpenModels to top with is_recent.
    app.open_command_palette();
    let ctx = app.action_context_snapshot();
    let reopened = app
        .modals
        .command_palette
        .filtered(&app.config, &app.recent_actions, &ctx);
    assert_eq!(reopened.first().map(|i| i.id), Some(ActionId::OpenModels));
    assert!(reopened[0].is_recent);

    // Executing ClearChat on empty chat sets "Недоступно: ..." notice without panicking.
    type_str(&mut app, "очистить чат");
    assert_eq!(
        app.modals
            .command_palette
            .current_action(&app.config, &app.recent_actions, &ctx),
        Some(ActionId::ClearChat)
    );
    app.handle_key(key(KeyCode::Enter));
    let notice = app.notice.as_deref().unwrap_or("");
    assert!(
        notice.starts_with("Недоступно: "),
        "expected disabled notice, got: {notice:?}"
    );
}

#[test]
fn keys_modal_capture_conflict_reset_and_config_persistence() {
    let mut app = make_test_app();
    app.open_keys_modal();
    assert!(app.modals.keys_modal.open);

    // Enter capture mode and test invalid keys.
    app.handle_key(key(KeyCode::Enter));
    assert!(app.modals.keys_modal.capturing);

    app.handle_key(key(KeyCode::Enter));
    assert!(app.modals.keys_modal.capture_error.is_some());
    assert!(app.modals.keys_modal.capturing);

    app.handle_key(key(KeyCode::Char('a')));
    assert!(app.modals.keys_modal.capture_error.is_some());
    assert!(app.modals.keys_modal.capturing);

    // Exit capture and move selection to OpenDiff.
    app.handle_key(key(KeyCode::Esc));
    assert!(!app.modals.keys_modal.capturing);

    for _ in 0..crate::actions::ACTIONS.len() {
        if app.modals.keys_modal.selected_action(&app.base_config) == Some(ActionId::OpenDiff) {
            break;
        }
        app.handle_key(key(KeyCode::Down));
    }
    assert_eq!(
        app.modals.keys_modal.selected_action(&app.base_config),
        Some(ActionId::OpenDiff)
    );

    // Capture conflicting Alt+M -> enters pending_conflict, Esc cancels.
    app.handle_key(key(KeyCode::Enter));
    assert!(app.modals.keys_modal.capturing);
    app.handle_key(alt('m'));
    assert!(app.modals.keys_modal.pending_conflict.is_some());
    app.handle_key(key(KeyCode::Esc));
    assert!(app.modals.keys_modal.pending_conflict.is_none());
    assert!(!app.modals.keys_modal.capturing);

    // Capture F7 -> applies & updates base_config + config.
    app.handle_key(key(KeyCode::Enter));
    app.handle_key(key(KeyCode::F(7)));
    assert!(!app.modals.keys_modal.capturing);
    assert_eq!(
        app.base_config
            .custom_keybinds
            .get(ActionId::OpenDiff.config_key())
            .map(String::as_str),
        Some("F7")
    );

    // Serialize/deserialize roundtrip preserves custom_keybinds without touching global env.
    let toml_str = toml::to_string_pretty(&app.base_config).expect("serialize AppConfig");
    let roundtrip: AppConfig = toml::from_str(&toml_str).expect("deserialize AppConfig");
    assert_eq!(
        roundtrip
            .custom_keybinds
            .get(ActionId::OpenDiff.config_key())
            .map(String::as_str),
        Some("F7")
    );

    // Verify effective_primary_key and build_context_hints reflect "F7" live.
    assert_eq!(
        effective_primary_key(
            ActionId::OpenDiff,
            app.config.keymap_profile,
            &app.config.custom_keybinds
        )
        .as_deref(),
        Some("F7")
    );
    app.handle_key(key(KeyCode::Esc));
    app.mode = ChatMode::Orch;
    let hints = build_context_hints(&make_ui_view(&app));
    assert!(
        hints.iter().any(|(k, label)| k == "F7" && *label == "diff"),
        "expected F7 diff hint in Orch hints, got: {hints:?}"
    );

    // Reopen /keys, navigate to OpenDiff, Delete resets single binding.
    app.open_keys_modal();
    for _ in 0..crate::actions::ACTIONS.len() {
        if app.modals.keys_modal.selected_action(&app.base_config) == Some(ActionId::OpenDiff) {
            break;
        }
        app.handle_key(key(KeyCode::Down));
    }
    app.handle_key(key(KeyCode::Delete));
    assert!(!app
        .base_config
        .custom_keybinds
        .contains_key(ActionId::OpenDiff.config_key()));

    // Bind F7 again, then press 'r' to clear all overrides.
    app.handle_key(key(KeyCode::Enter));
    app.handle_key(key(KeyCode::F(7)));
    assert!(!app.base_config.custom_keybinds.is_empty());
    app.handle_key(key(KeyCode::Char('r')));
    assert!(!app.base_config.custom_keybinds.is_empty());
    app.handle_key(key(KeyCode::Enter));
    assert!(!app.base_config.custom_keybinds.is_empty());
    app.handle_key(key(KeyCode::Char('r')));
    app.handle_key(key(KeyCode::Char('д')));
    assert!(app.base_config.custom_keybinds.is_empty());
}

#[test]
fn safe_esc_and_ctrl_c_preserve_draft_and_require_double_ctrl_c() {
    // (a) Non-empty draft is NOT cleared by Esc or single Ctrl+C.
    let mut app = make_test_app();
    app.input.lines = vec!["важный черновик".to_string()];
    app.input.cursor_col = app.input.lines[0].chars().count();

    app.handle_key(key(KeyCode::Esc));
    assert_eq!(app.input.lines, vec!["важный черновик".to_string()]);
    assert!(!app.should_quit);

    app.handle_key(ctrl('c'));
    assert_eq!(app.input.lines, vec!["важный черновик".to_string()]);
    assert!(!app.should_quit);
    assert!(app.ctrl_c_armed_at.is_some());

    // Any non-Ctrl+C key disarms the quit confirmation window.
    app.handle_key(key(KeyCode::Esc));
    assert!(app.ctrl_c_armed_at.is_none());

    // (b) Single Ctrl+C while busy stops generation instead of quitting.
    app.agent.busy_label = Some("Генерация...".to_string());
    app.handle_key(ctrl('c'));
    assert!(!app.should_quit);
    assert!(!app.agent.is_busy());
    assert!(app.ctrl_c_armed_at.is_none());

    // (c) Single Ctrl+C with open modal/overlay closes/cancels instead of quitting.
    app.open_command_palette();
    app.handle_key(ctrl('c'));
    assert!(!app.modals.command_palette.open);
    assert!(!app.should_quit);

    let (tx_perm, _rx_perm) = oneshot::channel();
    app.modals.active_permission = Some(make_permission_overlay(tx_perm));
    app.handle_key(ctrl('c'));
    assert!(app.modals.active_permission.is_none());
    assert!(!app.should_quit);

    // (d) Single Ctrl+C with empty input arms quit; second Ctrl+C sets should_quit.
    app.input.lines = vec![String::new()];
    app.input.cursor_col = 0;
    app.ctrl_c_armed_at = None;
    app.handle_key(ctrl('c'));
    assert!(!app.should_quit);
    assert!(app.ctrl_c_armed_at.is_some());
    app.handle_key(ctrl('c'));
    assert!(app.should_quit);

    // (e) F10 and Ctrl+Q quit immediately when not capturing.
    let mut app_f10 = make_test_app();
    app_f10.handle_key(key(KeyCode::F(10)));
    assert!(app_f10.should_quit);

    let mut app_ctrl_q = make_test_app();
    app_ctrl_q.handle_key(ctrl('q'));
    assert!(app_ctrl_q.should_quit);
}

#[test]
fn responsiveness_matrix_all_sizes_and_modals_no_panic() {
    let sizes = [
        (40, 12),
        (80, 24),
        (100, 30),
        (120, 35),
        (140, 42),
        (160, 50),
        (200, 60),
    ];

    type Scenario = (&'static str, fn(&mut crate::app::state::App));
    let scenarios: &[Scenario] = &[
        ("welcome", |_app| {}),
        ("main_chat", |app| {
            app.thread.messages.push(ChatMessage::basic(
                MessageRole::User,
                "Привет! Покажи структуру.",
            ));
            app.thread.messages.push(ChatMessage::basic(
                MessageRole::Assistant(AgentKind::Gemini),
                "Вот краткий ответ с `кодом`.",
            ));
        }),
        ("streaming_tasks_queue", |app| {
            app.thread
                .messages
                .push(ChatMessage::basic(MessageRole::User, "Сделай рефакторинг"));
            app.agent.busy_label = Some("Gemini отвечает...".to_string());
            app.tasks = vec![
                TaskStep {
                    title: "Проанализировать модули".to_string(),
                    status: TaskStatus::Done,
                },
                TaskStep {
                    title: "Обновить тесты".to_string(),
                    status: TaskStatus::InProgress,
                },
            ];
            app.agent.queued_prompts.push_back(QueuedPrompt {
                text: "Следующий шаг".to_string(),
                images: Vec::new(),
                bash: false,
            });
        }),
        ("orchestration", |app| {
            app.mode = ChatMode::Orch;
            app.thread.messages.push(ChatMessage::basic(
                MessageRole::OrchStep {
                    from: AgentKind::Gemini,
                    to: AgentKind::Gpt,
                    phase: "План".to_string(),
                },
                "Шаг оркестрации",
            ));
        }),
        ("compact_mode", |app| {
            app.config.compact_ui = true;
            app.thread
                .messages
                .push(ChatMessage::basic(MessageRole::User, "Компактный режим"));
        }),
        ("command_palette", |app| {
            app.open_command_palette();
        }),
        ("chat_list", |app| {
            app.modals.chat_list.open = true;
            app.modals.chat_list.loading = false;
            app.modals.chat_list.items = vec![ChatListEntry {
                id: "c1".to_string(),
                title: "Диалог 1".to_string(),
                updated_at: "2026-01-01T00:00:00Z".to_string(),
                sort_ts: 1,
                kind: ThreadKind::Mix,
                agy_id: None,
                codex_id: None,
                duo_thread_id: None,
                workspaces: vec!["/tmp".to_string()],
                pinned: true,
            }];
        }),
        ("model_picker", |app| {
            app.modals.model_picker.open = true;
        }),
        ("settings", |app| {
            app.modals.settings_modal.open = true;
        }),
        ("keys_modal", |app| {
            app.open_keys_modal();
        }),
        ("diff_modal", |app| {
            app.modals.diff_modal.open = true;
        }),
        ("usage_modal", |app| {
            app.modals.usage_modal.open = true;
        }),
        ("theme_picker", |app| {
            app.modals.theme_picker.open = true;
        }),
        ("permission_overlay", |app| {
            let (tx, _rx) = oneshot::channel();
            app.modals.active_permission = Some(make_permission_overlay(tx));
        }),
    ];

    for (name, setup) in scenarios {
        for &(w, h) in &sizes {
            let mut app = make_test_app();
            setup(&mut app);

            let mut terminal =
                Terminal::new(TestBackend::new(w, h)).expect("create TestBackend terminal");
            app.draw_test_frame(&mut terminal)
                .unwrap_or_else(|e| panic!("draw_test_frame failed for {name} @ {w}x{h}: {e}"));

            let buf = terminal.backend().buffer();
            assert_eq!(buf.area.width, w);
            assert_eq!(buf.area.height, h);
            assert!(
                buf.content().iter().any(|c| !c.symbol().trim().is_empty()),
                "expected non-empty rendered cells for {name} @ {w}x{h}"
            );

            // Also verify direct render_app call succeeds with a fresh MarkdownRenderCache.
            let mut cache = MarkdownRenderCache::default();
            let view = make_ui_view(&app);
            terminal
                .draw(|f| {
                    let _ = render_app(f, &view, &mut cache);
                })
                .unwrap_or_else(|e| panic!("render_app failed for {name} @ {w}x{h}: {e}"));
        }
    }
}

#[test]
fn compact_ui_config_backward_compat() {
    let cfg: AppConfig = toml::from_str("theme = \"midnight\"\n").expect("valid old config");
    assert!(!cfg.compact_ui);
}
