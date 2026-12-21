use crate::actions::{ActionContextSnapshot, ActionId};
use crate::config::{AppConfig, ChatKindFilter, ChatScope};
use crate::theme::Theme;
use crate::types::{
    AgentKind, ChatListEntry, ChatMessage, ChatMode, DuoThread, MessageRole, OrchDirection,
    PermissionOption, QuotaInfo, SafetyMode, TaskStatus, TaskStep, ThreadKind, ToolCategory,
    ToolStatus,
};
use crate::ui::cache::MarkdownRenderCache;
use crate::ui::chat_list::ChatListState;
use crate::ui::command_palette::CommandPaletteState;
use crate::ui::diff_modal::{DiffEntry, DiffModalState};
use crate::ui::keys_modal::KeysModalState;
use crate::ui::layout::render_app;
use crate::ui::model_picker::ModelPickerState;
use crate::ui::settings_modal::{SettingsModalState, SettingsTab};
use crate::ui::theme_picker::ThemePickerState;
use crate::ui::usage_modal::UsageModalState;
use crate::ui::view::{PermissionOverlayView, UiView};
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use ratatui::Terminal;
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::process::Command;

fn color_to_hex(c: Color, fallback: &str) -> String {
    match c {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        Color::Black => "#11131a".into(),
        Color::Red | Color::LightRed => "#f87171".into(),
        Color::Green | Color::LightGreen => "#34d399".into(),
        Color::Yellow | Color::LightYellow => "#fbbf24".into(),
        Color::Blue | Color::LightBlue => "#60a5fa".into(),
        Color::Magenta | Color::LightMagenta => "#c084fc".into(),
        Color::Cyan | Color::LightCyan => "#64c2d1".into(),
        Color::Gray => "#94a3b8".into(),
        Color::DarkGray => "#64748b".into(),
        Color::White => "#e2e8f0".into(),
        _ => fallback.into(),
    }
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

/// Convert a Ratatui `TestBackend` buffer verbatim into a colored SVG matching exact cell styles.
pub fn buffer_to_svg(buf: &Buffer, theme: &Theme, title: &str) -> String {
    let cols = buf.area.width as usize;
    let rows = buf.area.height as usize;
    let cell_w = 8.4f32;
    let cell_h = 17.0f32;
    let pad_x = 16.0f32;
    let pad_top = 36.0f32;
    let pad_bot = 14.0f32;

    let svg_w = cols as f32 * cell_w + pad_x * 2.0;
    let svg_h = rows as f32 * cell_h + pad_top + pad_bot;
    let default_bg = color_to_hex(theme.c(&theme.bg), "#11131a");
    let default_fg = color_to_hex(theme.c(&theme.text), "#e2e8f0");

    let mut svg = String::with_capacity(cols * rows * 20);
    let _ = writeln!(
        svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{svg_w:.0}" height="{svg_h:.0}" viewBox="0 0 {svg_w:.0} {svg_h:.0}">"##
    );
    let _ = writeln!(
        svg,
        r##"<rect x="0" y="0" width="{svg_w:.0}" height="{svg_h:.0}" rx="10" fill="#0b0d13"/>"##
    );
    let _ = writeln!(
        svg,
        r##"<rect x="1" y="1" width="{:.0}" height="{:.0}" rx="9" fill="{default_bg}" stroke="#2e3446" stroke-width="1"/>"##,
        svg_w - 2.0,
        svg_h - 2.0
    );
    // Subtle window chrome dots + label showing dimensions.
    let _ = writeln!(
        svg,
        r##"<circle cx="20" cy="18" r="5" fill="#f87171"/>
<circle cx="36" cy="18" r="5" fill="#fbbf24"/>
<circle cx="52" cy="18" r="5" fill="#34d399"/>
<text x="{:.1}" y="22" font-family="DejaVu Sans Mono, monospace" font-size="11" fill="#7f8799" text-anchor="middle">{}</text>"##,
        svg_w / 2.0,
        xml_escape(&format!("duo — {title} ({cols}×{rows})"))
    );

    // Background rects grouped by contiguous horizontal runs for crisp rendering and small SVG size.
    for y in 0..rows {
        let mut x = 0;
        while x < cols {
            let cell = &buf[(x as u16, y as u16)];
            let bg = color_to_hex(cell.bg, &default_bg);
            if bg != default_bg {
                let start = x;
                while x < cols && color_to_hex(buf[(x as u16, y as u16)].bg, &default_bg) == bg {
                    x += 1;
                }
                let rx = pad_x + start as f32 * cell_w;
                let ry = pad_top + y as f32 * cell_h;
                let rw = (x - start) as f32 * cell_w + 0.25;
                let _ = writeln!(
                    svg,
                    r##"<rect x="{rx:.1}" y="{ry:.1}" width="{rw:.2}" height="{cell_h:.1}" fill="{bg}"/>"##
                );
            } else {
                x += 1;
            }
        }
    }

    // Render each non-space glyph at its exact terminal cell coordinate so box-drawing
    // borders and tables stay 100% razor-aligned in rsvg-convert.
    let _ = writeln!(
        svg,
        r##"<g font-family="DejaVu Sans Mono, Liberation Mono, monospace" font-size="14" xml:space="preserve">"##
    );
    for y in 0..rows {
        let baseline = pad_top + y as f32 * cell_h + 13.0;
        let mut x = 0;
        while x < cols {
            let cell = &buf[(x as u16, y as u16)];
            let sym = cell.symbol();
            if sym == " " || sym.is_empty() {
                x += 1;
                continue;
            }
            let fg = color_to_hex(cell.fg, &default_fg);
            let bold = cell.modifier.contains(Modifier::BOLD);
            let italic = cell.modifier.contains(Modifier::ITALIC);
            let underline = cell.modifier.contains(Modifier::UNDERLINED);
            let dim = cell.modifier.contains(Modifier::DIM);
            let is_box = sym.chars().next().is_some_and(|c| {
                matches!(
                    c,
                    '─' | '│'
                        | '┌'
                        | '┐'
                        | '└'
                        | '┘'
                        | '├'
                        | '┤'
                        | '┬'
                        | '┴'
                        | '┼'
                        | '╭'
                        | '╮'
                        | '╰'
                        | '╯'
                        | '█'
                        | '░'
                        | '▸'
                        | '★'
                        | '✦'
                        | '◈'
                        | '⇄'
                        | '✓'
                        | '✗'
                        | '◐'
                        | '○'
                        | '●'
                        | '⚠'
                        | '↳'
                        | '⠿'
                        | '⣿'
                        | '⣷'
                        | '⣯'
                        | '⣟'
                        | '⡿'
                        | '⢿'
                        | '⣻'
                        | '⣽'
                        | '⣾'
                        | '·'
                        | '…'
                )
            });

            if is_box {
                let tx = pad_x + x as f32 * cell_w;
                let mut attrs = format!(r##"x="{tx:.1}" y="{baseline:.1}" fill="{fg}""##);
                if bold {
                    attrs.push_str(r##" font-weight="bold""##);
                }
                if dim {
                    attrs.push_str(r##" opacity="0.65""##);
                }
                let _ = writeln!(svg, r##"<text {attrs}>{}</text>"##, xml_escape(sym));
                x += 1;
                continue;
            }

            let start = x;
            let mut text = String::new();
            while x < cols {
                let cur = &buf[(x as u16, y as u16)];
                let csym = cur.symbol();
                if csym.is_empty() || csym == " " {
                    break;
                }
                let cfg = color_to_hex(cur.fg, &default_fg);
                if cfg != fg
                    || cur.modifier.contains(Modifier::BOLD) != bold
                    || cur.modifier.contains(Modifier::ITALIC) != italic
                    || cur.modifier.contains(Modifier::UNDERLINED) != underline
                    || cur.modifier.contains(Modifier::DIM) != dim
                {
                    break;
                }
                if csym.chars().next().is_some_and(|c| {
                    ('─'..='╿').contains(&c)
                        || matches!(
                            c,
                            '╭' | '╮'
                                | '╰'
                                | '╯'
                                | '▸'
                                | '★'
                                | '✦'
                                | '◈'
                                | '⇄'
                                | '✓'
                                | '✗'
                                | '·'
                                | '…'
                        )
                }) {
                    break;
                }
                text.push_str(csym);
                x += 1;
            }

            let tx = pad_x + start as f32 * cell_w;
            let mut attrs = format!(r##"x="{tx:.1}" y="{baseline:.1}" fill="{fg}""##);
            if bold {
                attrs.push_str(r##" font-weight="bold""##);
            }
            if italic {
                attrs.push_str(r##" font-style="italic""##);
            }
            if underline {
                attrs.push_str(r##" text-decoration="underline""##);
            }
            if dim {
                attrs.push_str(r##" opacity="0.65""##);
            }
            let _ = writeln!(svg, r##"<text {attrs}>{}</text>"##, xml_escape(&text));
        }
    }
    svg.push_str("</g>\n</svg>\n");
    svg
}

fn synthetic_config() -> AppConfig {
    AppConfig {
        agy_model: "gemini-4-neon-high".into(),
        agy_effort: "high".into(),
        codex_model: "gpt-6.2-sol".into(),
        codex_effort: "high".into(),
        show_response_stats: true,
        compact_ui: false,
        ..AppConfig::default()
    }
}

fn synthetic_quota() -> QuotaInfo {
    QuotaInfo {
        codex_plan: Some("Plus".into()),
        codex_5h_used: Some(24.0),
        codex_7d_used: Some(41.0),
        agy_gemini_5h_rem: Some(82.0),
        agy_gemini_7d_rem: Some(67.0),
        agy_claude_5h_rem: Some(91.0),
        agy_claude_7d_rem: Some(74.0),
        agy_5h_tokens: 48_300,
        agy_7d_tokens: 312_000,
        agy_5h_turns: 14,
        agy_7d_turns: 86,
        agy_status: "OK".into(),
        ..Default::default()
    }
}

fn synthetic_main_thread() -> DuoThread {
    let mut t = DuoThread::new("/workspace/acme-service".into());
    t.title = "Редизайн кэша и очереди".into();
    let mut u1 = ChatMessage::basic(
        MessageRole::User,
        "Проверь обработку ошибок в `src/store/coordinator.rs` и добавь короткий diff.",
    );
    u1.timestamp = chrono::DateTime::from_timestamp(1734786000, 0).unwrap();
    let mut a1 = ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gpt),
        "Проверил координатор хранения. Нашёл два момента:\n\n1. **Повторная запись** после удаления не блокируется, если очередь не сброшена.\n2. Ошибка `Flush` проглатывалась в промежуточном вызове.\n\n```rust\npub async fn flush(&self) -> Result<(), Vec<String>> {\n    let (tx, rx) = oneshot::channel();\n    self.tx.send(HistoryCmd::Flush(tx)).map_err(|e| vec![e.to_string()])?;\n    rx.await.unwrap_or_else(|_| Err(vec![\"worker stopped\".into()]))\n}\n```\n\n| Проверка | Статус |\n| --- | --- |\n| Save → Delete → Flush | ✓ OK |\n| Ошибка диска | ✓ Передана в TUI |",
    );
    a1.model = Some("gpt-6.2-sol".into());
    a1.response_secs = Some(2.4);
    a1.tokens_per_sec = Some(46.8);
    let mut tool1 = ChatMessage::basic(
        MessageRole::Tool(AgentKind::Gpt),
        "Прочитал src/store/coordinator.rs",
    );
    tool1.tool_status = Some(ToolStatus::Success);
    tool1.tool_category = Some(ToolCategory::Explore);
    tool1.tool_target = Some("src/store/coordinator.rs".into());
    tool1.timestamp = chrono::DateTime::from_timestamp(1734786002, 0).unwrap();
    let mut tool2 = ChatMessage::basic(
        MessageRole::Tool(AgentKind::Gpt),
        "Изменил src/store/coordinator.rs",
    );
    tool2.tool_status = Some(ToolStatus::Success);
    tool2.tool_category = Some(ToolCategory::Edit);
    tool2.tool_target = Some("src/store/coordinator.rs".into());
    tool2.timestamp = chrono::DateTime::from_timestamp(1734786003, 0).unwrap();
    let mut err_msg = ChatMessage::basic(
        MessageRole::System,
        "[Gemini] Ошибка: таймаут ожидания дочернего процесса (fixture)",
    );
    err_msg.timestamp = chrono::DateTime::from_timestamp(1734786008, 0).unwrap();
    let mut bash_msg = ChatMessage {
        role: MessageRole::Bash {
            command: "cargo test --locked store::".into(),
            exit_code: Some(0),
        },
        content: "test result: ok. 28 passed; 0 failed".into(),
        timestamp: chrono::DateTime::from_timestamp(1734786012, 0).unwrap(),
        response_secs: Some(1.1),
        ..ChatMessage::basic(MessageRole::System, "")
    };
    bash_msg.id = "bash-1".into();
    t.messages = vec![u1, tool1, tool2, a1, err_msg, bash_msg];
    t
}

fn synthetic_orch_thread() -> DuoThread {
    let mut t = DuoThread::new("/workspace/acme-service".into());
    t.title = "План рефакторинга API".into();
    let u = ChatMessage::basic(
        MessageRole::User,
        "Перенеси валидацию запросов в отдельный модуль и покрой тестами.",
    );
    let step1 = ChatMessage::basic(
        MessageRole::OrchStep {
            from: AgentKind::Gemini,
            to: AgentKind::Gpt,
            phase: "План → Реализация".into(),
        },
        "",
    );
    let mut g1 = ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gemini),
        "### План (Gemini)\n1. Вынести проверки заголовков в `src/api/validate.rs`.\n2. Сохранить обратную совместимость кодов ошибок.\n3. Добавить unit-тесты на граничные длины.",
    );
    g1.model = Some("gemini-4-neon-high".into());
    g1.response_secs = Some(1.9);
    g1.tokens_per_sec = Some(62.4);
    let step2 = ChatMessage::basic(
        MessageRole::OrchStep {
            from: AgentKind::Gpt,
            to: AgentKind::Gemini,
            phase: "Реализация → Ревью".into(),
        },
        "",
    );
    let mut c1 = ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gpt),
        "Модуль `src/api/validate.rs` создан, 6 синтетических тестов пройдены без предупреждений.",
    );
    c1.model = Some("gpt-6.2-sol".into());
    c1.response_secs = Some(3.1);
    c1.tokens_per_sec = Some(44.2);
    t.messages = vec![u, step1, g1, step2, c1];
    t
}

#[allow(clippy::too_many_arguments)]
fn render_and_save(
    name: &str,
    width: u16,
    height: u16,
    view: &UiView<'_>,
    svg_dir: &Path,
    png_dir: &Path,
) {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let mut cache = MarkdownRenderCache::default();
    terminal
        .draw(|f| {
            render_app(f, view, &mut cache);
        })
        .unwrap();
    let svg = buffer_to_svg(terminal.backend().buffer(), view.theme, name);
    let svg_path = svg_dir.join(format!("{name}.svg"));
    fs::write(&svg_path, svg).unwrap();
    let png_path = png_dir.join(format!("{name}.png"));
    let status = Command::new("rsvg-convert")
        .arg("-o")
        .arg(&png_path)
        .arg(&svg_path)
        .status()
        .expect("rsvg-convert should be installed");
    assert!(status.success(), "rsvg-convert failed for {name}");
}

#[test]
#[ignore]
fn export_ux_previews() {
    let svg_dir = std::env::temp_dir().join("duo-ux-preview-svg");
    let png_dir = Path::new("docs/ux-preview");
    fs::create_dir_all(&svg_dir).unwrap();
    fs::create_dir_all(png_dir).unwrap();

    let theme = Theme::default();
    let cfg = synthetic_config();
    let mut compact_cfg = cfg.clone();
    compact_cfg.compact_ui = true;
    let quota = synthetic_quota();
    let empty_thread = DuoThread::new("/workspace/acme-service".into());
    let main_thread = synthetic_main_thread();
    let orch_thread = synthetic_orch_thread();
    let mut recent = VecDeque::new();
    recent.push_back(ActionId::OpenModels);
    recent.push_back(ActionId::OpenDiff);
    let default_tasks = vec![
        TaskStep {
            title: "Проанализировать модули хранения".into(),
            status: TaskStatus::Done,
        },
        TaskStep {
            title: "Вынести валидацию в src/api/validate.rs".into(),
            status: TaskStatus::InProgress,
        },
        TaskStep {
            title: "Прогнать регрессионные тесты".into(),
            status: TaskStatus::Pending,
        },
    ];
    let action_ctx = ActionContextSnapshot {
        is_busy: false,
        has_messages: true,
        has_assistant_reply: true,
        has_tasks: true,
        has_attachments: false,
        is_orch_mode: true,
        is_scrolled_up: false,
        bash_mode: false,
        has_queued: false,
    };
    let input_empty = vec![String::new()];
    let input_draft = vec!["Добавь тест на пустую строку заголовка".to_string()];

    let base_view = |thread: &'static DuoThread| -> UiView<'static> {
        let _ = thread;
        unreachable!()
    };
    let _ = base_view;

    let cl_default = ChatListState::default();
    let mp_default = ModelPickerState::default();
    let um_default = UsageModalState::default();
    let tp_default = ThemePickerState::default();
    let sm_default = SettingsModalState::default();
    let dm_default = DiffModalState::default();
    let km_default = KeysModalState::default();
    let cp_default = CommandPaletteState::default();
    let comp_default = crate::complete::CompletionState::default();

    let mk = |thread, config, mode, compact_ui| UiView {
        thread,
        thread_rev: None,
        mode,
        bash_mode: false,
        orch_dir: OrchDirection::GeminiToGpt,
        safety: SafetyMode::Safe,
        config,
        theme: &theme,
        quota: &quota,
        input_lines: &input_empty,
        cursor_row: 0,
        cursor_col: 0,
        busy_label: None,
        busy_elapsed_secs: None,
        live_tps: None,
        spinner_tick: 3,
        active_plan_confirm: None,
        active_permission: None,
        active_question: None,
        show_tool_details: false,
        tasks: &[],
        tasks_expanded: true,
        queued_preview: None,
        scroll_anchor_top: None,
        chat_list: &cl_default,
        model_picker: &mp_default,
        usage_modal: &um_default,
        theme_picker: &tp_default,
        settings_modal: &sm_default,
        diff_modal: &dm_default,
        keys_modal: &km_default,
        command_palette: &cp_default,
        recent_actions: &recent,
        action_ctx,
        compact_ui,
        search: None,
        project_config_active: true,
        completion: &comp_default,
        pending_images: &[],
        mouse_pos: None,
        hovered_link: None,
        feed_selection: None,
        input_mouse_selection: None,
        input_key_selection: None,
        notice: None,
    };

    // 01-welcome
    render_and_save(
        "01-welcome",
        140,
        42,
        &mk(&empty_thread, &cfg, ChatMode::Orch, false),
        &svg_dir,
        png_dir,
    );

    // 02-main-chat (140x42 + 80x24)
    let mut v2 = mk(&main_thread, &cfg, ChatMode::Gpt, false);
    v2.input_lines = &input_draft;
    v2.cursor_col = input_draft[0].chars().count();
    render_and_save("02-main-chat", 140, 42, &v2, &svg_dir, png_dir);
    render_and_save("02-main-chat-80x24", 80, 24, &v2, &svg_dir, png_dir);

    // 03-streaming
    let mut v3 = mk(&main_thread, &cfg, ChatMode::Gpt, false);
    v3.busy_label = Some("Генерация ответа");
    v3.busy_elapsed_secs = Some(4);
    v3.live_tps = Some(48.3);
    v3.queued_preview = Some((1, "После этого проверь README"));
    v3.tasks = &default_tasks;
    render_and_save("03-streaming", 140, 42, &v3, &svg_dir, png_dir);

    // 04-orchestration
    let mut v4 = mk(&orch_thread, &cfg, ChatMode::Orch, false);
    v4.tasks = &default_tasks;
    v4.safety = SafetyMode::Plan;
    render_and_save("04-orchestration", 140, 42, &v4, &svg_dir, png_dir);

    // 05-command-palette
    let mut cp = CommandPaletteState::default();
    cp.open();
    cp.selected = 1;
    let mut v5 = mk(&main_thread, &cfg, ChatMode::Orch, false);
    v5.command_palette = &cp;
    render_and_save("05-command-palette", 140, 42, &v5, &svg_dir, png_dir);

    // 06-chat-history
    let cl = ChatListState {
        open: true,
        current_workspace: "/workspace/acme-service".into(),
        scope: ChatScope::CurrentDir,
        kind_filter: ChatKindFilter::All,
        items: vec![
            ChatListEntry {
                id: "1".into(),
                title: "Редизайн кэша и очереди".into(),
                updated_at: "2026-12-21 18:40".into(),
                sort_ts: 3,
                kind: ThreadKind::Mix,
                agy_id: Some("a1".into()),
                codex_id: Some("c1".into()),
                duo_thread_id: Some("d1".into()),
                workspaces: vec!["/workspace/acme-service".into()],
                pinned: true,
            },
            ChatListEntry {
                id: "2".into(),
                title: "Проверка миграций API".into(),
                updated_at: "2026-12-21 17:15".into(),
                sort_ts: 2,
                kind: ThreadKind::Agy,
                agy_id: Some("a2".into()),
                codex_id: None,
                duo_thread_id: None,
                workspaces: vec!["/workspace/acme-service".into()],
                pinned: false,
            },
            ChatListEntry {
                id: "3".into(),
                title: "Оптимизация рендера таблиц".into(),
                updated_at: "2026-12-20 22:05".into(),
                sort_ts: 1,
                kind: ThreadKind::Gpt,
                agy_id: None,
                codex_id: Some("c3".into()),
                duo_thread_id: None,
                workspaces: vec!["/workspace/acme-service".into()],
                pinned: false,
            },
        ],
        ..Default::default()
    };
    let mut v6 = mk(&main_thread, &cfg, ChatMode::Orch, false);
    v6.chat_list = &cl;
    render_and_save("06-chat-history", 140, 42, &v6, &svg_dir, png_dir);

    // 07-model-picker
    let mut mp = ModelPickerState {
        open: true,
        agy_models: crate::store::fallback_agy_models(),
        codex_models: vec![crate::types::ModelOption {
            id: "gpt-6.2-sol".into(),
            display_name: "GPT 6.2 Sol".into(),
            efforts: vec!["low".into(), "medium".into(), "high".into()],
            default_effort: "high".into(),
        }],
        ..Default::default()
    };
    mp.sync_from_config(&cfg);
    let mut v7 = mk(&main_thread, &cfg, ChatMode::Orch, false);
    v7.model_picker = &mp;
    render_and_save("07-model-picker", 140, 42, &v7, &svg_dir, png_dir);

    // 08-settings
    let mut sm = SettingsModalState::default();
    sm.open_with(&cfg);
    sm.set_tab(SettingsTab::Interface);
    sm.selected = 8;
    let mut v8 = mk(&main_thread, &cfg, ChatMode::Orch, false);
    v8.settings_modal = &sm;
    render_and_save("08-settings", 140, 42, &v8, &svg_dir, png_dir);

    // 09-keybindings
    let mut km = KeysModalState::default();
    km.open_with(&cfg);
    km.selected = 1;
    let mut v9 = mk(&main_thread, &cfg, ChatMode::Orch, false);
    v9.keys_modal = &km;
    render_and_save("09-keybindings", 140, 42, &v9, &svg_dir, png_dir);

    // 10-diff
    let mut dm = DiffModalState::default();
    dm.open_with(vec![
        DiffEntry {
            title: "src/store/coordinator.rs".into(),
            diff: "diff --git a/src/store/coordinator.rs b/src/store/coordinator.rs\n--- a/src/store/coordinator.rs\n+++ b/src/store/coordinator.rs\n@@ -41,7 +41,10 @@ pub async fn flush(&self) -> Result<(), Vec<String>> {\n-    let _ = self.tx.send(HistoryCmd::Flush(tx));\n+    self.tx.send(HistoryCmd::Flush(tx))\n+        .map_err(|e| vec![format!(\"очередь закрыта: {e}\")])?;\n     rx.await.unwrap_or_else(|_| Err(vec![\"worker stopped\".into()]))\n }".into(),
        },
        DiffEntry {
            title: "src/ui/hints.rs".into(),
            diff: "@@ -1,3 +1,5 @@\n+pub fn render_hint_bar(f: &mut Frame, area: Rect, view: &UiView<'_>) {\n+    let items = build_context_hints(view);\n+}".into(),
        },
    ]);
    let mut v10 = mk(&main_thread, &cfg, ChatMode::Orch, false);
    v10.diff_modal = &dm;
    render_and_save("10-diff", 140, 42, &v10, &svg_dir, png_dir);

    // 11-permissions
    let perm_opts = vec![
        PermissionOption {
            id: "allow".into(),
            label: "Разрешить один раз".into(),
            is_allow: true,
        },
        PermissionOption {
            id: "deny".into(),
            label: "Отклонить действие".into(),
            is_allow: false,
        },
    ];
    let mut v11 = mk(&main_thread, &cfg, ChatMode::Gpt, false);
    v11.active_permission = Some(PermissionOverlayView {
        agent: AgentKind::Gpt,
        title: "Запуск команды",
        detail: "$ cargo test --locked store::",
        options: &perm_opts,
        selected: 0,
    });
    render_and_save("11-permissions", 140, 42, &v11, &svg_dir, png_dir);

    // 12-compact-terminal (80x24 with compact_ui=true)
    let v12 = mk(&main_thread, &compact_cfg, ChatMode::Gpt, true);
    render_and_save("12-compact-terminal", 80, 24, &v12, &svg_dir, png_dir);
}
