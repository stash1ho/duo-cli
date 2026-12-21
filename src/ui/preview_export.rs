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
                ('─'..='╿').contains(&c)
                    || matches!(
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
                            | '▾'
                            | '⊘'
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
                if x > start
                    && csym.chars().next().is_some_and(|c| {
                        ('─'..='╿').contains(&c)
                            || matches!(
                                c,
                                '╭' | '╮'
                                    | '╰'
                                    | '╯'
                                    | '▸'
                                    | '▾'
                                    | '⊘'
                                    | '★'
                                    | '✦'
                                    | '◈'
                                    | '⇄'
                                    | '✓'
                                    | '✗'
                                    | '·'
                                    | '…'
                            )
                    })
                {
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
    t.messages = vec![u1, tool1, tool2, a1, bash_msg];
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
    let png_dir = Path::new("docs/ux-preview-astra");
    fs::create_dir_all(&svg_dir).unwrap();
    fs::create_dir_all(png_dir).unwrap();

    scenarios(|name, view| {
        let (w, h) = match &name[..2] {
            "22" => (80, 24),
            "23" => (200, 60),
            _ => (140, 42),
        };
        render_and_save(name, w, h, view, &svg_dir, png_dir);
        if matches!(&name[..2], "07" | "10" | "11" | "12" | "13") {
            for (w, h) in [(80, 24), (100, 30)] {
                render_and_save(&format!("{name}-{w}x{h}"), w, h, view, &svg_dir, png_dir);
            }
        }
    });
}
#[test]
fn astra_frame_matrix() {
    scenarios(|name, view| {
        for (w, h) in [
            (1, 1),
            (24, 8),
            (40, 12),
            (80, 24),
            (100, 30),
            (120, 35),
            (140, 42),
            (160, 50),
            (200, 60),
        ] {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            let mut cache = MarkdownRenderCache::default();
            terminal
                .draw(|f| {
                    let result = render_app(f, view, &mut cache);
                    if let Some((x, y)) = result.cursor_pos {
                        assert!(x < w && y < h, "{name} {w} {h} {x} {y}");
                    }
                    for (area, hit) in &result.hits {
                        assert!(
                            area.right() <= w && area.bottom() <= h,
                            "{name} {w} {h} {hit:?}"
                        );
                    }
                })
                .unwrap();
            if w >= 80 && view.any_modal_open() {
                let cells = &terminal.backend().buffer().content;
                let count = |symbol: &str| cells.iter().filter(|c| c.symbol() == symbol).count();
                assert!(count("╭") > 0, "{name} {w}x{h}");
                assert_eq!(count("╭"), count("╯"), "{name} {w}x{h}");
            }
        }
    });
}
fn scenarios(mut show: impl FnMut(&str, &UiView<'_>)) {
    let theme = Theme::default();
    let cfg = synthetic_config();
    let mut compact_cfg = cfg.clone();
    compact_cfg.set_display_mode(crate::config::DisplayMode::Focus);
    let mut minimal_cfg = cfg.clone();
    minimal_cfg.set_display_mode(crate::config::DisplayMode::Minimal);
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

    let cl_default = ChatListState::default();
    let mp_default = ModelPickerState::default();
    let um_default = UsageModalState::default();
    let tp_default = ThemePickerState::default();
    let sm_default = SettingsModalState::default();
    let dm_default = DiffModalState::default();
    let km_default = KeysModalState::default();
    let cp_default = CommandPaletteState::default();
    let comp_default = crate::complete::CompletionState::default();

    let empty_tg = std::collections::HashMap::new();
    let mk = |thread, config, mode, compact_ui| UiView {
        confirmation: None,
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
        expanded_tool_groups: &empty_tg,
        tool_groups_ui_rev: 0,
        focused_tool_group: None,
        scroll_pin_group: None,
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

    show(
        "01-welcome",
        &mk(&empty_thread, &cfg, ChatMode::Orch, false),
    );
    let chat = || mk(&main_thread, &cfg, ChatMode::Gpt, false);
    let mut v = chat();
    v.input_lines = &input_draft;
    v.cursor_col = input_draft[0].chars().count();
    show("02-chat-standard", &v);
    v.config = &minimal_cfg;
    show("03-chat-minimal", &v);
    v.config = &compact_cfg;
    v.compact_ui = true;
    show("04-chat-focus", &v);
    show("22-compact-80x24", &v);
    let mut v = chat();
    v.busy_label = Some("Подготовка ответа");
    v.busy_elapsed_secs = Some(4);
    v.live_tps = Some(48.3);
    v.queued_preview = Some((1, "После этого проверь README"));
    v.tasks = &default_tasks;
    show("05-streaming", &v);
    let mut v = mk(&orch_thread, &cfg, ChatMode::Orch, false);
    v.tasks = &default_tasks;
    v.safety = SafetyMode::Plan;
    show("06-orchestration", &v);
    let now = chrono::Local::now();
    let mut cl = ChatListState {
        open: true,
        scope: ChatScope::AllPc,
        kind_filter: ChatKindFilter::All,
        current_workspace: main_thread.workspace.clone(),
        selected: 2,
        ..Default::default()
    };
    for (i, (days, title, kind, ws)) in [
        (2, "Релиз клиента для Linux", ThreadKind::Mix, "desktop"),
        (4, "Архитектура хранения", ThreadKind::Gpt, "acme-service"),
        (
            0,
            "Редизайн кэша и очереди",
            ThreadKind::Gpt,
            "acme-service",
        ),
        (0, "Нагрузочные тесты API", ThreadKind::Mix, "acme-service"),
        (0, "Ошибки синхронизации", ThreadKind::Agy, "desktop"),
        (1, "Миграции PostgreSQL", ThreadKind::Gpt, "acme-service"),
        (1, "Тесты для разбора флагов", ThreadKind::Agy, "cli"),
        (3, "Профилирование рендера", ThreadKind::Mix, "desktop"),
        (5, "Проверка кэша сборки", ThreadKind::Agy, "cli"),
        (8, "Настройка CI", ThreadKind::Mix, "infra"),
        (12, "Локализация подсказок", ThreadKind::Gpt, "desktop"),
        (18, "Заметки к релизу", ThreadKind::Agy, "cli"),
    ]
    .into_iter()
    .enumerate()
    {
        let dt = now - chrono::Duration::days(days) - chrono::Duration::minutes((i % 5) as i64 * 4);
        cl.items.push(ChatListEntry {
            id: format!("chat-{i}"),
            title: title.into(),
            updated_at: dt.format("%Y-%m-%d %H:%M").to_string(),
            sort_ts: dt.timestamp(),
            kind,
            agy_id: None,
            codex_id: None,
            duo_thread_id: Some(if i == 2 {
                main_thread.id.clone()
            } else {
                format!("duo-{i}")
            }),
            workspaces: vec![format!("/workspace/{ws}")],
            pinned: i < 2,
        });
    }
    let history = |name: &str, cl: &ChatListState, show: &mut dyn FnMut(&str, &UiView<'_>)| {
        let mut v = chat();
        v.chat_list = cl;
        show(name, &v);
    };
    history("07-chat-history", &cl, &mut show);
    history("23-wide-200x60", &cl, &mut show);
    cl.query = "кэша".into();
    cl.selected = 0;
    history("08-chat-history-search", &cl, &mut show);
    cl.query.clear();
    cl.selected = 3;
    cl.menu = Some(1);
    history("09-chat-history-actions", &cl, &mut show);
    let mut mp = ModelPickerState {
        open: true,
        agy_models: crate::store::fallback_agy_models(),
        codex_models: crate::store::fallback_codex_models(),
        ..Default::default()
    };
    mp.sync_from_config(&cfg);
    mp.select(1);
    let mut v = mk(&main_thread, &cfg, ChatMode::Orch, false);
    v.model_picker = &mp;
    show("10-model-picker-gemini", &v);
    mp.switch(AgentKind::Gpt);
    mp.select(1);
    let mut v = mk(&main_thread, &cfg, ChatMode::Orch, false);
    v.model_picker = &mp;
    show("11-model-picker-gpt", &v);
    let mut sm = SettingsModalState::default();
    sm.open_with(&cfg);
    let mut v = chat();
    v.settings_modal = &sm;
    show("12-settings", &v);
    sm.set_tab(SettingsTab::Interface);
    let mut v = chat();
    v.settings_modal = &sm;
    show("13-settings-interface", &v);
    let mut cp = CommandPaletteState::default();
    cp.open();
    cp.selected = 1;
    let mut v = chat();
    v.command_palette = &cp;
    show("14-command-palette", &v);
    let mut km = KeysModalState::default();
    km.open_with(&cfg);
    km.selected = 1;
    let mut v = chat();
    v.keys_modal = &km;
    show("15-keybindings", &v);
    km.capturing = true;
    let mut v = chat();
    v.keys_modal = &km;
    show("16-keybinding-capture", &v);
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

    let mut v = chat();
    v.diff_modal = &dm;
    show("17-diff", &v);
    let um = UsageModalState {
        open: true,
        scroll: 0,
    };
    let mut v = chat();
    v.usage_modal = &um;
    show("18-usage", &v);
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

    let mut v = chat();
    v.active_permission = Some(PermissionOverlayView {
        agent: AgentKind::Gpt,
        title: "Запуск команды",
        detail: "$ cargo test --locked store::",
        options: &perm_opts,
        selected: 0,
    });
    show("19-permissions", &v);
    let mut tp = ThemePickerState::default();
    tp.open_with(&theme);
    let mut v = chat();
    v.theme_picker = &tp;
    show("20-theme-picker", &v);
    let mut v = chat();
    v.confirmation = Some(crate::ui::Confirmation::clear());
    show("21-clear-confirmation", &v);

    let light = Theme::from_preset(crate::theme::ThemePreset::Daylight);
    let mut v = chat();
    v.theme = &light;
    v.settings_modal = &sm;
    show("24-daylight", &v);
    let mut v = mk(&orch_thread, &cfg, ChatMode::Orch, false);
    v.active_plan_confirm = Some(crate::ui::PlanConfirmOverlayView {
        selected: 1,
        typing_revision: false,
        revision_buf: "",
    });
    show("25-plan", &v);
    let question = crate::types::QuestionItem {
        id: "tests".into(),
        header: "Покрытие тестами".into(),
        prompt: "Какие проверки запустить после правок?".into(),
        options: ["Только модуль хранения", "Все тесты проекта"]
            .into_iter()
            .map(|s| crate::types::QuestionOption {
                label: s.into(),
                description: String::new(),
            })
            .collect(),
        multi_select: false,
    };
    let mut v = chat();
    v.active_question = Some(crate::ui::QuestionOverlayView {
        agent: AgentKind::Gpt,
        question: &question,
        index: 0,
        total: 1,
        selected_opt: 1,
        multi_selected: &[],
        typing_custom: false,
        custom_buf: "",
    });
    show("26-question", &v);
    let comp = crate::complete::CompletionState {
        active: true,
        query: "comp".into(),
        items: crate::complete::complete_commands("comp", &[]),
        ..Default::default()
    };
    let cmd = vec!["/comp".to_owned()];
    let mut v = chat();
    v.completion = &comp;
    v.input_lines = &cmd;
    v.cursor_col = 5;
    show("27-completion", &v);
    let mut v = chat();
    v.search = Some(crate::ui::ChatSearchView {
        query: "очередь",
        typing: true,
        current: 0,
        total: 1,
        active_line: None,
    });
    show("28-search", &v);
    let mut alerts = synthetic_main_thread();
    alerts.messages.push(ChatMessage::basic(
        MessageRole::System,
        "Ошибка записи файла. Проверьте доступ к папке проекта.",
    ));
    let mut v = mk(&alerts, &compact_cfg, ChatMode::Gpt, true);
    v.notice = Some("Не удалось сохранить файл");
    show("29-error", &v);
}

#[allow(clippy::too_many_arguments)]
fn timeline_tool(
    id: &str,
    agent: AgentKind,
    cat: ToolCategory,
    status: ToolStatus,
    summary: &str,
    tool_name: &str,
    command: Option<&str>,
    files: &[&str],
    output: Option<&str>,
    error: Option<&str>,
    diff: Option<&str>,
) -> ChatMessage {
    let mut m = ChatMessage::basic(MessageRole::Tool(agent), summary);
    m.id = id.to_string();
    m.tool_call_id = Some(id.to_string());
    m.tool_category = Some(cat);
    m.tool_status = Some(status);
    m.tool_name = Some(tool_name.to_string());
    m.tool_command = command.map(str::to_string);
    m.tool_files = files.iter().map(|s| (*s).to_string()).collect();
    m.tool_output = output.map(str::to_string);
    m.tool_error = error.map(str::to_string);
    m.tool_diff = diff.map(str::to_string);
    m
}

fn synthetic_timeline_thread(response_secs: f32) -> DuoThread {
    let mut t = DuoThread::new("/workspace/duo-cli".into());
    t.id = "timeline-preview".into();
    t.title = "Хронология инструментов и таймеры".into();
    let u = ChatMessage::basic(
        MessageRole::User,
        "Найди причину сбоя в обработчике клавиатуры, исправь и прогони проверки.",
    );
    let mut a1 = ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gpt),
        "Сначала изучу структуру обработчиков и найду место перехвата клавиш.",
    );
    a1.id = "tl-a1".into();
    a1.model = Some("gpt-6.2-sol".into());
    let g1 = vec![
        timeline_tool(
            "g1-1",
            AgentKind::Gpt,
            ToolCategory::Explore,
            ToolStatus::Success,
            "codex: read src/app/events/keyboard.rs",
            "read_file",
            None,
            &["keyboard.rs"],
            Some("Showing lines 1-354 of 354"),
            None,
            None,
        ),
        timeline_tool(
            "g1-2",
            AgentKind::Gpt,
            ToolCategory::Explore,
            ToolStatus::Success,
            "codex: read src/app/events/editing.rs",
            "read_file",
            None,
            &["editing.rs"],
            None,
            None,
            None,
        ),
        timeline_tool(
            "g1-3",
            AgentKind::Gpt,
            ToolCategory::Explore,
            ToolStatus::Success,
            "codex: grep ToolGroup src/",
            "grep_search",
            None,
            &["src/"],
            Some("4 matches found"),
            None,
            None,
        ),
    ];
    let mut a2 = ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gpt),
        "Нашёл проблему в `src/app/events/keyboard.rs`: проверка `Ctrl+Q` не нормализовала регистр при CapsLock. Вношу исправление.",
    );
    a2.id = "tl-a2".into();
    a2.model = Some("gpt-6.2-sol".into());
    let g2 = vec![
        timeline_tool(
            "g2-1",
            AgentKind::Gpt,
            ToolCategory::Edit,
            ToolStatus::Success,
            "codex: edit keyboard.rs",
            "edit_file",
            None,
            &["src/app/events/keyboard.rs"],
            Some("Updated 1 hunk"),
            None,
            Some("--- a/keyboard.rs\n+++ b/keyboard.rs\n@@ -14,2 +14,2 @@\n- && matches!(key.code, KeyCode::Char('q' | 'й'))\n+ && matches!(key.code, KeyCode::Char(c) if matches!(c.to_lowercase().next().unwrap_or(c), 'q' | 'й'))"),
        ),
        timeline_tool(
            "g2-2",
            AgentKind::Gpt,
            ToolCategory::Command,
            ToolStatus::Success,
            "codex $ cargo fmt --all -- --check",
            "command",
            Some("cargo fmt --all -- --check"),
            &[],
            Some("exit 0"),
            None,
            None,
        ),
    ];
    let mut a3 = ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gpt),
        "Изменения внесены. Запускаю финальные проверки.",
    );
    a3.id = "tl-a3".into();
    a3.model = Some("gpt-6.2-sol".into());
    let g3 = vec![
        timeline_tool(
            "g3-1",
            AgentKind::Gpt,
            ToolCategory::Command,
            ToolStatus::Success,
            "codex $ cargo test --locked app::events",
            "command",
            Some("cargo test --locked app::events"),
            &[],
            Some("test result: ok. 18 passed; 0 failed"),
            None,
            None,
        ),
        timeline_tool(
            "g3-2",
            AgentKind::Gpt,
            ToolCategory::Command,
            ToolStatus::Success,
            "codex $ cargo clippy --all-targets -- -D warnings",
            "command",
            Some("cargo clippy --all-targets -- -D warnings"),
            &[],
            Some("Finished `dev` profile"),
            None,
            None,
        ),
    ];
    let mut a4 = ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gpt),
        "Все проверки успешно пройдены. Обработка `Ctrl+Q` теперь работает и с активным CapsLock.",
    );
    a4.id = "tl-a4".into();
    a4.model = Some("gpt-6.2-sol".into());
    a4.response_secs = Some(response_secs);
    a4.tokens_per_sec = Some(52.4);

    let mut msgs = vec![u, a1];
    msgs.extend(g1);
    msgs.push(a2);
    msgs.extend(g2);
    msgs.push(a3);
    msgs.extend(g3);
    msgs.push(a4);
    t.messages = msgs;
    t
}

#[test]
#[ignore]
fn export_timeline_previews() {
    let svg_dir = std::env::temp_dir().join("duo-timeline-preview-svg");
    let png_dir = Path::new("docs/ux-preview-timeline");
    fs::create_dir_all(&svg_dir).unwrap();
    fs::create_dir_all(png_dir).unwrap();

    let theme = Theme::default();
    let cfg = synthetic_config();
    let mut cfg_no_tps = cfg.clone();
    cfg_no_tps.show_tokens_per_second = false;
    let quota = synthetic_quota();
    let recent = VecDeque::new();
    let action_ctx = ActionContextSnapshot {
        is_busy: false,
        has_messages: true,
        has_assistant_reply: true,
        has_tasks: false,
        has_attachments: false,
        is_orch_mode: false,
        is_scrolled_up: false,
        bash_mode: false,
        has_queued: false,
    };
    let input_empty = vec![String::new()];
    let cl = ChatListState::default();
    let mp = ModelPickerState::default();
    let um = UsageModalState::default();
    let tp = ThemePickerState::default();
    let mut sm = SettingsModalState::default();
    sm.open_with(&cfg);
    sm.set_tab(SettingsTab::Interface);
    sm.selected = 5;
    let sm_default = SettingsModalState::default();
    let dm = DiffModalState::default();
    let km = KeysModalState::default();
    let cp = CommandPaletteState::default();
    let comp = crate::complete::CompletionState::default();
    let empty_tg = std::collections::HashMap::new();

    macro_rules! base_view {
        ($thread:expr, $config:expr, $tg:expr) => {
            UiView {
                confirmation: None,
                thread: $thread,
                thread_rev: None,
                mode: ChatMode::Gpt,
                bash_mode: false,
                orch_dir: OrchDirection::GeminiToGpt,
                safety: SafetyMode::Safe,
                config: $config,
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
                expanded_tool_groups: $tg,
                tool_groups_ui_rev: 0,
                focused_tool_group: None,
                scroll_pin_group: None,
                tasks: &[],
                tasks_expanded: false,
                queued_preview: None,
                scroll_anchor_top: None,
                chat_list: &cl,
                model_picker: &mp,
                usage_modal: &um,
                theme_picker: &tp,
                settings_modal: &sm_default,
                diff_modal: &dm,
                keys_modal: &km,
                command_palette: &cp,
                recent_actions: &recent,
                action_ctx,
                compact_ui: false,
                search: None,
                project_config_active: true,
                completion: &comp,
                pending_images: &[],
                mouse_pos: None,
                hovered_link: None,
                feed_selection: None,
                input_mouse_selection: None,
                input_key_selection: None,
                notice: None,
            }
        };
    }

    let t_base = synthetic_timeline_thread(14.6);

    // 01: collapsed
    render_and_save(
        "01-timeline-collapsed",
        140,
        42,
        &base_view!(&t_base, &cfg, &empty_tg),
        &svg_dir,
        png_dir,
    );

    // 02: second group expanded with edit diff + command + output
    let mut tg_exp = std::collections::HashMap::new();
    tg_exp.insert("g2-1".to_string(), true);
    render_and_save(
        "02-timeline-expanded",
        140,
        42,
        &base_view!(&t_base, &cfg, &tg_exp),
        &svg_dir,
        png_dir,
    );

    // 03: multiple groups with focus highlight on g2-1
    let mut v03 = base_view!(&t_base, &cfg, &empty_tg);
    v03.focused_tool_group = Some("g2-1");
    render_and_save(
        "03-timeline-multiple-groups",
        140,
        42,
        &v03,
        &svg_dir,
        png_dir,
    );

    // 04: running active group
    let mut t_run = DuoThread::new("/workspace/duo-cli".into());
    t_run.id = "tl-run".into();
    t_run.title = "Активный прогон тестов".into();
    t_run.messages.push(ChatMessage::basic(
        MessageRole::User,
        "Проверь сборку и все тесты.",
    ));
    let mut ra1 = ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gpt),
        "Начинаю диагностику и прогон тестов.",
    );
    ra1.model = Some("gpt-6.2-sol".into());
    t_run.messages.push(ra1);
    for i in 1..=11 {
        t_run.messages.push(timeline_tool(
            &format!("run-{i}"),
            AgentKind::Gpt,
            ToolCategory::Explore,
            ToolStatus::Success,
            &format!("codex: read file_{i}.rs"),
            "read_file",
            None,
            &[],
            None,
            None,
            None,
        ));
    }
    t_run.messages.push(timeline_tool(
        "run-12",
        AgentKind::Gpt,
        ToolCategory::Command,
        ToolStatus::Running,
        "codex $ cargo test",
        "command",
        Some("cargo test"),
        &[],
        None,
        None,
        None,
    ));
    let mut v04 = base_view!(&t_run, &cfg, &empty_tg);
    v04.busy_label = Some("GPT (gpt-6.2-sol) выполняет проверки...");
    v04.busy_elapsed_secs = Some(65);
    v04.live_tps = Some(48.3);
    render_and_save("04-timeline-running", 140, 42, &v04, &svg_dir, png_dir);

    // 05: errors and cancelled status (collapsed + expanded group)
    let mut t_err = DuoThread::new("/workspace/duo-cli".into());
    t_err.id = "tl-err".into();
    t_err.title = "Ошибки и отмена".into();
    t_err.messages.push(ChatMessage::basic(
        MessageRole::User,
        "Примени патч и запусти тесты.",
    ));
    t_err.messages.push(ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gpt),
        "Запускаю шаги проверки — один завершился ошибкой, один был отменён:",
    ));
    t_err.messages.push(timeline_tool(
        "err-1",
        AgentKind::Gpt,
        ToolCategory::Command,
        ToolStatus::Success,
        "codex $ cargo fmt --check",
        "command",
        Some("cargo fmt --check"),
        &[],
        Some("exit 0"),
        None,
        None,
    ));
    t_err.messages.push(timeline_tool(
        "err-2",
        AgentKind::Gpt,
        ToolCategory::Command,
        ToolStatus::Error,
        "codex $ cargo test store::",
        "command",
        Some("cargo test store::"),
        &[],
        None,
        Some("test store::corrupt_meta failed: assertion failed"),
        None,
    ));
    t_err.messages.push(timeline_tool(
        "err-3",
        AgentKind::Gpt,
        ToolCategory::Command,
        ToolStatus::Cancelled,
        "codex $ cargo build --release",
        "command",
        Some("cargo build --release"),
        &[],
        None,
        None,
        None,
    ));
    let mut err_exp = std::collections::HashMap::new();
    err_exp.insert("err-1".to_string(), true);
    render_and_save(
        "05-timeline-errors",
        140,
        42,
        &base_view!(&t_err, &cfg, &err_exp),
        &svg_dir,
        png_dir,
    );

    // 06: orchestration with chronological tool groups
    let mut t_orch = DuoThread::new("/workspace/duo-cli".into());
    t_orch.id = "tl-orch".into();
    t_orch.title = "Оркестрация с инструментами".into();
    t_orch.messages.push(ChatMessage::basic(
        MessageRole::User,
        "Отрефактори парсер конфигурации и проверь тесты.",
    ));
    t_orch.messages.push(ChatMessage::basic(
        MessageRole::OrchStep {
            from: AgentKind::Gemini,
            to: AgentKind::Gpt,
            phase: "Планирование".into(),
        },
        "",
    ));
    let mut oa1 = ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gemini),
        "Собираю карту модулей конфигурации перед постановкой задачи.",
    );
    oa1.model = Some("gemini-4-neon-high".into());
    t_orch.messages.push(oa1);
    t_orch.messages.push(timeline_tool(
        "og1-1",
        AgentKind::Gemini,
        ToolCategory::Explore,
        ToolStatus::Success,
        "agy: read src/config/mod.rs",
        "read_file",
        None,
        &["mod.rs"],
        None,
        None,
        None,
    ));
    t_orch.messages.push(timeline_tool(
        "og1-2",
        AgentKind::Gemini,
        ToolCategory::Explore,
        ToolStatus::Success,
        "agy: read src/config/options.rs",
        "read_file",
        None,
        &["options.rs"],
        None,
        None,
        None,
    ));
    let mut oa2 = ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gemini),
        "План готов: выделить валидацию в отдельный helper и обновить тесты.",
    );
    oa2.model = Some("gemini-4-neon-high".into());
    oa2.response_secs = Some(9.2);
    oa2.tokens_per_sec = Some(61.0);
    t_orch.messages.push(oa2);
    t_orch.messages.push(ChatMessage::basic(
        MessageRole::OrchStep {
            from: AgentKind::Gemini,
            to: AgentKind::Gpt,
            phase: "Выполнение".into(),
        },
        "",
    ));
    let mut og2_a = ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gpt),
        "Выношу проверки и прогоняю профильные тесты.",
    );
    og2_a.model = Some("gpt-6.2-sol".into());
    t_orch.messages.push(og2_a);
    t_orch.messages.push(timeline_tool(
        "og2-1",
        AgentKind::Gpt,
        ToolCategory::Edit,
        ToolStatus::Success,
        "codex: edit src/config/mod.rs",
        "edit_file",
        None,
        &["mod.rs"],
        None,
        None,
        None,
    ));
    t_orch.messages.push(timeline_tool(
        "og2-2",
        AgentKind::Gpt,
        ToolCategory::Command,
        ToolStatus::Success,
        "codex $ cargo test config::",
        "command",
        Some("cargo test config::"),
        &[],
        Some("ok"),
        None,
        None,
    ));
    let mut og2_f = ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gpt),
        "Рефакторинг завершён, все тесты `config::` прошли.",
    );
    og2_f.model = Some("gpt-6.2-sol".into());
    og2_f.response_secs = Some(183.0);
    og2_f.tokens_per_sec = Some(49.5);
    t_orch.messages.push(og2_f);
    let mut v06 = base_view!(&t_orch, &cfg, &empty_tg);
    v06.mode = ChatMode::Orch;
    render_and_save(
        "06-timeline-orchestration",
        140,
        42,
        &v06,
        &svg_dir,
        png_dir,
    );

    // 07: 129 tool calls collapsed cleanly into 1 line
    let mut t_129 = DuoThread::new("/workspace/duo-cli".into());
    t_129.id = "tl-129".into();
    t_129.title = "129 вызовов инструментов".into();
    t_129.messages.push(ChatMessage::basic(
        MessageRole::User,
        "Проведи аудит всех файлов.",
    ));
    t_129.messages.push(ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gpt),
        "Запускаю пакетный анализ модулей.",
    ));
    for i in 0..129 {
        t_129.messages.push(timeline_tool(
            &format!("t129-{i}"),
            AgentKind::Gpt,
            ToolCategory::Explore,
            ToolStatus::Success,
            &format!("codex: read mod_{i}.rs"),
            "read_file",
            None,
            &[],
            None,
            None,
            None,
        ));
    }
    let mut f129 = ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gpt),
        "Аудит завершён: проверены 129 модулей, критичных ошибок нет.",
    );
    f129.model = Some("gpt-6.2-sol".into());
    f129.response_secs = Some(1027.0);
    f129.tokens_per_sec = Some(44.2);
    t_129.messages.push(f129);
    render_and_save(
        "07-timeline-129-tools",
        140,
        42,
        &base_view!(&t_129, &cfg, &empty_tg),
        &svg_dir,
        png_dir,
    );

    // 08: minutes timer
    let t_min = synthetic_timeline_thread(183.0);
    let mut v08 = base_view!(&t_min, &cfg, &empty_tg);
    v08.busy_label = Some("GPT (gpt-6.2-sol) проверяет интеграцию...");
    v08.busy_elapsed_secs = Some(1027);
    v08.live_tps = Some(41.2);
    render_and_save("08-timer-minutes", 140, 42, &v08, &svg_dir, png_dir);

    // 09: hours timer
    let t_hr = synthetic_timeline_thread(3665.0);
    let mut v09 = base_view!(&t_hr, &cfg, &empty_tg);
    v09.busy_label = Some("GPT (gpt-6.2-sol) выполняет длительную миграцию...");
    v09.busy_elapsed_secs = Some(8142);
    v09.live_tps = Some(38.9);
    render_and_save("09-timer-hours", 140, 42, &v09, &svg_dir, png_dir);

    // 10: TPS disabled (no tok/s, no stray separator)
    let mut v10 = base_view!(&t_min, &cfg_no_tps, &empty_tg);
    v10.busy_label = Some("GPT (gpt-6.2-sol) готовит отчёт...");
    v10.busy_elapsed_secs = Some(65);
    v10.live_tps = Some(51.7);
    render_and_save("10-tps-disabled", 140, 42, &v10, &svg_dir, png_dir);

    // 11: Settings -> Interface with TPS toggle highlighted
    let mut v11 = base_view!(&t_base, &cfg, &empty_tg);
    v11.settings_modal = &sm;
    render_and_save("11-tps-settings", 140, 42, &v11, &svg_dir, png_dir);

    // 12: compact 80x24
    render_and_save(
        "12-timeline-80x24",
        80,
        24,
        &base_view!(&t_base, &cfg, &empty_tg),
        &svg_dir,
        png_dir,
    );
}
