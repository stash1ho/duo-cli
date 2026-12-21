use crate::config::AppConfig;
use crate::theme::Theme;
use crate::types::{
    AgentKind, ChatMessage, ChatMode, DuoThread, MessageRole, OrchDirection, SafetyMode,
};
use crate::ui::cache::MarkdownRenderCache;
use crate::ui::effects::shimmer_spans;
use crate::ui::input::layout_input_lines;
use crate::ui::layout::render_app;
use crate::ui::markdown::RowWrapJoin;
use crate::ui::view::{ChatSearchView, UiView};
use ratatui::style::Color;

use super::chat_feed::scrolling::resolve_feed_scroll;

#[test]
fn test_layout_input_lines_exact_width_cursor_wraps() {
    // inner_width = 10 -> first line has prefix `› ` (2 cols) + 8 chars = full width.
    let lines = vec!["12345678".to_string()];
    let layout = layout_input_lines(&lines, 10, false, 0, 8, false);
    assert_eq!(layout.lines.len(), 2);
    assert!(layout.lines[0].has_lead_prefix);
    assert_eq!(layout.lines[0].text, "12345678");
    assert!(!layout.lines[1].has_lead_prefix);
    assert_eq!(layout.lines[1].text, "");
    assert_eq!(layout.cursor_row, 1);
    assert_eq!(layout.cursor_col, 0);
}

#[test]
fn test_layout_input_lines_tab_expansion_cursor_alignment() {
    let lines = vec!["a\tb".to_string()];
    let layout = layout_input_lines(&lines, 20, false, 0, 2, false);
    assert!(layout.lines[0].has_lead_prefix);
    assert_eq!(layout.lines[0].text, "a    b");
    // prefix (2) + 'a' (1) + '\t' (4) = 7
    assert_eq!(layout.cursor_row, 0);
    assert_eq!(layout.cursor_col, 7);
}

#[test]
fn test_resolve_feed_scroll_stays_anchored_while_streaming() {
    // Following bottom (`None`) advances automatically as lines stream in.
    assert_eq!(resolve_feed_scroll(50, 20, None), (30, 30, 0));
    assert_eq!(resolve_feed_scroll(65, 20, None), (45, 45, 0));

    // Anchored at line 20 (`Some(20)`): viewport stays on line 20 as content grows!
    assert_eq!(resolve_feed_scroll(50, 20, Some(20)), (30, 20, 10));
    assert_eq!(resolve_feed_scroll(65, 20, Some(20)), (45, 20, 25));
    assert_eq!(resolve_feed_scroll(100, 20, Some(20)), (80, 20, 60));

    // Clamps cleanly if content shrinks (e.g., terminal resized taller or cleared).
    assert_eq!(resolve_feed_scroll(25, 20, Some(20)), (5, 5, 0));
    assert_eq!(resolve_feed_scroll(10, 20, Some(20)), (0, 0, 0));
}

#[test]
fn test_layout_input_lines_word_wrap_and_cursor_mapping() {
    // Width 16 -> first row cap = 14 (`› ` takes 2 cols), second row cap = 16.
    // "нужно реализовать отправление" must wrap at spaces without splitting words.
    let lines = vec!["нужно реализовать отправление".to_string()];
    let layout = layout_input_lines(&lines, 16, false, 0, 6, false);
    let pairs: Vec<(bool, String)> = layout
        .lines
        .iter()
        .map(|v| (v.has_lead_prefix, v.text.clone()))
        .collect();
    assert_eq!(
        pairs,
        vec![
            (true, "нужно ".to_string()),
            (false, "реализовать ".to_string()),
            (false, "отправление".to_string()),
        ]
    );
    // Cursor at char 6 ('р' of "реализовать") -> row 1, col 0.
    assert_eq!((layout.cursor_row, layout.cursor_col), (1, 0));

    // Exact cap_w boundary before space: "и у меня сломалось", width = 10 -> row 0 cap = 8.
    let exact = vec!["и у меня сломалось".to_string()];
    let l2 = layout_input_lines(&exact, 10, false, 0, 9, false);
    let pairs2: Vec<(bool, String)> = l2
        .lines
        .iter()
        .map(|v| (v.has_lead_prefix, v.text.clone()))
        .collect();
    assert_eq!(
        pairs2,
        vec![
            (true, "и у меня".to_string()),
            (false, "сломалось".to_string()),
        ]
    );
    assert_eq!((l2.cursor_row, l2.cursor_col), (1, 0));

    // Super-long single word without spaces still wraps cleanly at width.
    let long_word = vec!["супердлинноесловобезпробелов".to_string()];
    let l3 = layout_input_lines(&long_word, 12, false, 0, 0, false);
    assert_eq!(l3.lines.len(), 3);
}

#[test]
fn test_shimmer_spans_wave_progression() {
    let base = Color::Rgb(100, 100, 100);
    let peak = Color::Rgb(200, 220, 255);
    let s0 = shimmer_spans("Exploring 4 files", 2, base, peak, None, false);
    let s1 = shimmer_spans("Exploring 4 files", 12, base, peak, None, false);
    assert!(!s0.is_empty());
    assert_ne!(s0, s1);
    let joined: String = s0.iter().map(|sp| sp.content.as_ref()).collect();
    assert_eq!(joined, "Exploring 4 files");
}

#[test]
fn test_layout_input_lines_agy_indent_and_wrap_joins() {
    let lines = vec![
        "нужно реализовать отправление".to_string(),
        "второй абзац".to_string(),
    ];
    let layout = layout_input_lines(&lines, 18, false, 0, 6, true);
    assert!(layout.lines.len() >= 3);
    assert_eq!(layout.lines[0].indent_cols, 2);
    assert_eq!(layout.lines[0].join_prev, RowWrapJoin::Newline);
    assert_eq!(layout.lines[1].indent_cols, 2);
    assert_eq!(layout.lines[1].join_prev, RowWrapJoin::SoftSpace);
    assert_eq!(layout.cursor_row, 1);
    assert_eq!(layout.cursor_col, 2);
    let second_para = layout
        .lines
        .iter()
        .find(|v| v.raw_row == 1)
        .expect("second raw row present");
    assert_eq!(second_para.join_prev, RowWrapJoin::Newline);
    assert_eq!(second_para.indent_cols, 2);
}

fn with_view(
    theme: &Theme,
    config: &AppConfig,
    thread: &DuoThread,
    inspect: impl FnOnce(UiView<'_>),
) {
    let empty_tg = std::collections::HashMap::new();
    let view = UiView {
        confirmation: None,
        thread,
        thread_rev: None,
        mode: ChatMode::Gpt,
        bash_mode: false,
        orch_dir: OrchDirection::GeminiToGpt,
        safety: SafetyMode::Safe,
        config,
        theme,
        quota: &Default::default(),
        input_lines: &["ввод 🐈".into()],
        cursor_row: 0,
        cursor_col: 4,
        busy_label: None,
        busy_elapsed_secs: None,
        live_tps: None,
        spinner_tick: 0,
        active_plan_confirm: None,
        active_permission: None,
        active_question: None,
        show_tool_details: false,
        expanded_tool_groups: &empty_tg,
        tool_groups_ui_rev: 0,
        focused_tool_group: None,
        scroll_pin_group: None,
        tasks: &[],
        tasks_expanded: false,
        queued_preview: None,
        scroll_anchor_top: None,
        chat_list: &Default::default(),
        model_picker: &Default::default(),
        usage_modal: &Default::default(),
        theme_picker: &Default::default(),
        settings_modal: &Default::default(),
        diff_modal: &Default::default(),
        keys_modal: &Default::default(),
        command_palette: &Default::default(),
        recent_actions: &Default::default(),
        action_ctx: Default::default(),
        compact_ui: false,
        search: Some(ChatSearchView {
            query: "пример",
            typing: false,
            current: 0,
            total: 1,
            active_line: None,
        }),
        project_config_active: false,
        completion: &Default::default(),
        pending_images: &[],
        mouse_pos: None,
        hovered_link: None,
        feed_selection: None,
        input_mouse_selection: None,
        input_key_selection: None,
        notice: None,
    };
    inspect(view);
}
fn buffer_hash(buf: &ratatui::buffer::Buffer) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = crate::ui::cache::FastHasher::default();
    buf.area.width.hash(&mut h);
    buf.area.height.hash(&mut h);
    for cell in &buf.content {
        cell.symbol().as_bytes().hash(&mut h);
        cell.fg.hash(&mut h);
        cell.bg.hash(&mut h);
        cell.modifier.bits().hash(&mut h);
    }
    h.finish()
}

fn buffer_text(buf: &ratatui::buffer::Buffer) -> String {
    buf.content.iter().map(|c| c.symbol()).collect()
}
fn fixed_config() -> AppConfig {
    AppConfig {
        show_response_stats: false,
        codex_model: "gpt-6.2-sol".into(),
        codex_effort: "high".into(),
        agy_model: "gemini-4-neon-high".into(),
        agy_effort: "high".into(),
        ..AppConfig::default()
    }
}
#[test]
fn terminal_frames_with_search_unicode_and_code() {
    use ratatui::{backend::TestBackend, Terminal};
    let theme = Theme::default();
    let config = fixed_config();
    let mut thread = DuoThread::new("/work/example".into());
    thread.messages = vec![
        ChatMessage::basic(MessageRole::User, "界🙂 вопрос ".repeat(18)),
        ChatMessage::basic(
            MessageRole::Assistant(AgentKind::Gpt),
            "**пример** [link](https://example.org)\n\n```rust\nlet n = 1;\n```",
        ),
    ];
    for msg in &mut thread.messages {
        msg.timestamp = chrono::DateTime::UNIX_EPOCH;
    }
    with_view(&theme, &config, &thread, |view| {
        let mut cache = MarkdownRenderCache::default();
        let mut size_hashes = Vec::new();
        for (width, height) in [(80, 24), (120, 40), (160, 50)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            let mut pair = Vec::new();
            for _ in 0..2 {
                terminal
                    .draw(|f| {
                        let result = render_app(f, &view, &mut cache);
                        assert!(!result.search_matches.is_empty());
                        assert!(!result.copy_blocks.is_empty());
                        assert!(!result.links.is_empty());
                    })
                    .unwrap();
                let buf = terminal.backend().buffer();
                let text = buffer_text(buf);
                assert!(
                    text.contains("пример"),
                    "missing search term at {width}x{height}"
                );
                assert!(
                    text.contains("link"),
                    "missing link label at {width}x{height}"
                );
                assert!(
                    text.contains("let n = 1;"),
                    "missing code block at {width}x{height}"
                );
                assert!(
                    text.contains("界🙂") || text.contains("вопрос"),
                    "missing unicode prompt at {width}x{height}"
                );
                pair.push(buffer_hash(buf));
            }
            assert_eq!(
                pair[0], pair[1],
                "repeated render diverged at {width}x{height}"
            );
            size_hashes.push(pair[0]);
        }
        assert_ne!(size_hashes[0], size_hashes[1]);
        assert_ne!(size_hashes[1], size_hashes[2]);
        assert_ne!(size_hashes[0], size_hashes[2]);
    });
}

#[test]
fn tool_and_shell_frames_across_styles() {
    use crate::theme::{ThemePreset, ToolStyle};
    use crate::types::{ToolCategory, ToolStatus};
    use ratatui::{backend::TestBackend, Terminal};
    let config = fixed_config();
    let mut thread = DuoThread::new("/work/example".into());
    thread.messages.push(ChatMessage::basic(
        MessageRole::Bash {
            command: "echo привет".into(),
            exit_code: Some(0),
        },
        "привет",
    ));
    thread.messages.push(ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gemini),
        "# Title\n> [!NOTE] Note\n> quote\n- пример\n\n| left | right |\n|---|---|\n| 界 | xyz |",
    ));
    for (i, cat) in [
        ToolCategory::Explore,
        ToolCategory::Explore,
        ToolCategory::Command,
        ToolCategory::Edit,
        ToolCategory::Thought,
        ToolCategory::Other,
        ToolCategory::Command,
    ]
    .into_iter()
    .enumerate()
    {
        let mut msg = ChatMessage::basic(
            MessageRole::Tool(AgentKind::Gemini),
            format!("agy: action {i}"),
        );
        msg.tool_category = Some(cat);
        msg.tool_status = Some(if i == 6 {
            ToolStatus::Running
        } else {
            ToolStatus::Success
        });
        if cat == ToolCategory::Edit {
            msg.tool_diff = Some("- old\n+ new".into());
        }
        thread.messages.push(msg);
    }
    for msg in &mut thread.messages {
        msg.timestamp = chrono::DateTime::UNIX_EPOCH;
    }
    let mut style_hashes = Vec::new();
    for (preset, style) in [
        (ThemePreset::Agy, ToolStyle::Agy),
        (ThemePreset::Codex, ToolStyle::Tree),
        (ThemePreset::Midnight, ToolStyle::Detailed),
    ] {
        let mut theme = Theme::from_preset(preset);
        theme.tool_style = style;
        with_view(&theme, &config, &thread, |mut view| {
            view.busy_label = Some("working");
            view.busy_elapsed_secs = Some(7);
            view.spinner_tick = 2;
            let mut cache = MarkdownRenderCache::default();
            let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
            let mut pair = Vec::new();
            for expanded in [false, true] {
                view.show_tool_details = expanded;
                terminal
                    .draw(|f| {
                        let result = render_app(f, &view, &mut cache);
                        assert!(result.copy_blocks.iter().any(|b| b.text.contains("привет")));
                    })
                    .unwrap();
                let buf = terminal.backend().buffer();
                let text = buffer_text(buf);
                assert!(
                    text.contains("echo привет"),
                    "missing bash command for {preset:?}"
                );
                assert!(text.contains("Title"), "missing heading for {preset:?}");
                assert!(text.contains("NOTE"), "missing alert for {preset:?}");
                assert!(text.contains("xyz"), "missing table cell for {preset:?}");
                assert!(
                    text.contains("working"),
                    "missing busy label for {preset:?}"
                );
                if expanded {
                    assert!(
                        text.contains("+ new"),
                        "missing expanded diff for {preset:?}"
                    );
                }
                pair.push(buffer_hash(buf));
            }
            assert_ne!(
                pair[0], pair[1],
                "{style:?} should collapse by default and differ when tool details are expanded"
            );
            style_hashes.push(pair[1]);
        });
    }
    assert_eq!(style_hashes.len(), 3);
}

#[test]
fn cached_feed_matches_fresh_render_across_scroll_streaming_search_and_toggles() {
    use crate::theme::ThemePreset;
    use crate::types::{ToolCategory, ToolStatus};
    use ratatui::{backend::TestBackend, Terminal};

    fn link_tuples(links: &[crate::ui::ScreenLink]) -> Vec<(u16, u16, u16, String, usize)> {
        links
            .iter()
            .map(|l| (l.y, l.x_start, l.x_end, l.url.clone(), l.link_id))
            .collect()
    }

    fn copy_tuples(
        blocks: &[crate::ui::ScreenCopyBlock],
    ) -> Vec<(u16, u16, u16, u16, u16, String, &'static str)> {
        blocks
            .iter()
            .map(|b| {
                (
                    b.y_start,
                    b.y_end,
                    b.btn_y,
                    b.btn_x_start,
                    b.btn_x_end,
                    b.text.clone(),
                    b.label,
                )
            })
            .collect()
    }

    fn assert_warm_matches_cold(
        label: &str,
        warm: &mut MarkdownRenderCache,
        view: &UiView<'_>,
        size: (u16, u16),
    ) {
        let mut t_warm = Terminal::new(TestBackend::new(size.0, size.1)).unwrap();
        let mut t_cold = Terminal::new(TestBackend::new(size.0, size.1)).unwrap();
        let mut cold = MarkdownRenderCache::default();
        let mut r_warm = crate::ui::FeedRenderResult::default();
        let mut r_cold = crate::ui::FeedRenderResult::default();
        t_warm
            .draw(|f| {
                r_warm = render_app(f, view, warm);
            })
            .unwrap();
        t_cold
            .draw(|f| {
                r_cold = render_app(f, view, &mut cold);
            })
            .unwrap();

        assert_eq!(
            buffer_hash(t_warm.backend().buffer()),
            buffer_hash(t_cold.backend().buffer()),
            "{label}: frame pixels diverged"
        );
        assert_eq!(r_warm.max_scroll, r_cold.max_scroll, "{label}: max_scroll");
        assert_eq!(
            r_warm.search_matches, r_cold.search_matches,
            "{label}: search_matches"
        );
        assert_eq!(
            link_tuples(&r_warm.links),
            link_tuples(&r_cold.links),
            "{label}: links"
        );
        assert_eq!(
            copy_tuples(&r_warm.copy_blocks),
            copy_tuples(&r_cold.copy_blocks),
            "{label}: copy_blocks"
        );
        assert_eq!(
            r_warm.dot_anchors, r_cold.dot_anchors,
            "{label}: dot_anchors"
        );
    }

    let mut theme = Theme::from_preset(ThemePreset::Midnight);
    let mut config = fixed_config();
    let mut thread = DuoThread::new("/work/diff-oracle".into());
    thread.messages.push(ChatMessage::basic(
        MessageRole::User,
        "Первый вопрос с пример и ссылкой",
    ));
    thread.messages.push(ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gemini),
        "Ответ 1: [doc](https://example.org/1)\n\n```rust\nfn a() {}\n```\n\nпример здесь",
    ));
    thread.messages.push(ChatMessage::basic(
        MessageRole::OrchStep {
            from: AgentKind::Gemini,
            to: AgentKind::Gpt,
            phase: "Execute".into(),
        },
        "",
    ));
    for i in 0..4usize {
        let mut tm = ChatMessage::basic(
            MessageRole::Tool(AgentKind::Gpt),
            format!("codex: read file_{i}.rs"),
        );
        tm.tool_category = Some(ToolCategory::Explore);
        tm.tool_status = Some(if i == 3 {
            ToolStatus::Running
        } else {
            ToolStatus::Success
        });
        if i == 1 {
            tm.tool_diff = Some("- old\n+ new".into());
        }
        thread.messages.push(tm);
    }
    thread.messages.push(ChatMessage::basic(
        MessageRole::Bash {
            command: "echo ok".into(),
            exit_code: Some(0),
        },
        "ok\nпример bash",
    ));
    thread.messages.push(ChatMessage::basic(
        MessageRole::System,
        "Системное сообщение пример",
    ));
    let mut tail = ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gpt),
        "Финальный [link](https://example.org/2) пример",
    );
    tail.response_secs = Some(2.4);
    tail.tokens_per_sec = Some(42.5);
    thread.messages.push(tail);
    for msg in &mut thread.messages {
        msg.timestamp = chrono::DateTime::UNIX_EPOCH;
    }

    let mut warm = MarkdownRenderCache::default();

    // 1. Scroll positions
    for (idx, anchor) in [None, Some(0), Some(4), Some(10), None]
        .into_iter()
        .enumerate()
    {
        with_view(&theme, &config, &thread, |mut view| {
            view.scroll_anchor_top = anchor;
            assert_warm_matches_cold(&format!("scroll_{idx}"), &mut warm, &view, (100, 30));
        });
    }

    // 2. Streaming deltas on tail assistant message
    for step in 0..5usize {
        if let Some(last) = thread.messages.last_mut() {
            last.content.push_str(&format!(" дельта_{step} пример"));
        }
        with_view(&theme, &config, &thread, |mut view| {
            view.busy_label = Some("working");
            view.spinner_tick = step * 3;
            assert_warm_matches_cold(&format!("stream_{step}"), &mut warm, &view, (100, 30));
        });
    }

    // 3. Toggles: show_tool_details and show_response_stats
    for details in [false, true, false] {
        for stats in [false, true, false] {
            config.show_response_stats = stats;
            with_view(&theme, &config, &thread, |mut view| {
                view.show_tool_details = details;
                view.busy_label = Some("working");
                view.spinner_tick = 5;
                assert_warm_matches_cold(
                    &format!("toggle_d{details}_s{stats}"),
                    &mut warm,
                    &view,
                    (100, 30),
                );
            });
        }
    }

    // 4. Search queries (including empty and None)
    for (label, search) in [
        (
            "search_пример",
            Some(ChatSearchView {
                query: "пример",
                typing: false,
                current: 0,
                total: 1,
                active_line: None,
            }),
        ),
        (
            "search_delta",
            Some(ChatSearchView {
                query: "ДЕЛЬТА",
                typing: true,
                current: 0,
                total: 1,
                active_line: Some(12),
            }),
        ),
        (
            "search_empty",
            Some(ChatSearchView {
                query: "   ",
                typing: true,
                current: 0,
                total: 0,
                active_line: None,
            }),
        ),
        ("search_none", None),
    ] {
        with_view(&theme, &config, &thread, |mut view| {
            view.search = search;
            assert_warm_matches_cold(label, &mut warm, &view, (100, 30));
        });
    }

    // 5. spinner_tick updates with Running tool and after completing it
    for tick in [1usize, 4, 7] {
        with_view(&theme, &config, &thread, |mut view| {
            view.busy_label = Some("working");
            view.spinner_tick = tick;
            assert_warm_matches_cold(
                &format!("spinner_active_{tick}"),
                &mut warm,
                &view,
                (100, 30),
            );
        });
    }
    if let Some(m) = thread
        .messages
        .iter_mut()
        .find(|m| m.tool_status == Some(ToolStatus::Running))
    {
        m.tool_status = Some(ToolStatus::Success);
    }
    for tick in [2usize, 6] {
        with_view(&theme, &config, &thread, |mut view| {
            view.busy_label = Some("working");
            view.spinner_tick = tick;
            assert_warm_matches_cold(&format!("spinner_idle_{tick}"), &mut warm, &view, (100, 30));
        });
    }

    // 6. Theme switches
    for preset in [ThemePreset::Agy, ThemePreset::Codex, ThemePreset::Midnight] {
        theme = Theme::from_preset(preset);
        with_view(&theme, &config, &thread, |view| {
            assert_warm_matches_cold(&format!("theme_{preset:?}"), &mut warm, &view, (100, 30));
        });
    }

    // 7. Terminal resizes
    for size in [(70u16, 20u16), (140, 40), (100, 30)] {
        with_view(&theme, &config, &thread, |view| {
            assert_warm_matches_cold(
                &format!("resize_{}x{}", size.0, size.1),
                &mut warm,
                &view,
                size,
            );
        });
    }
}

#[test]
fn permission_overlay_renders_title_detail_options_and_hints() {
    use crate::types::PermissionOption;
    use crate::ui::view::PermissionOverlayView;
    use ratatui::{backend::TestBackend, Terminal};

    let theme = Theme::default();
    let config = fixed_config();
    let thread = DuoThread::new("/work/example".into());
    let quota = Default::default();
    let input_lines = ["ввод 🐈".to_string()];
    let chat_list = Default::default();
    let model_picker = Default::default();
    let usage_modal = Default::default();
    let theme_picker = Default::default();
    let settings_modal = Default::default();
    let diff_modal = Default::default();
    let keys_modal = Default::default();
    let completion = Default::default();
    let options = vec![
        PermissionOption {
            id: "allow".into(),
            label: "Allow once".into(),
            is_allow: true,
        },
        PermissionOption {
            id: "deny".into(),
            label: "Deny action".into(),
            is_allow: false,
        },
    ];

    let empty_tg = std::collections::HashMap::new();
    let view = UiView {
        confirmation: None,
        thread: &thread,
        thread_rev: None,
        mode: ChatMode::Gpt,
        bash_mode: false,
        orch_dir: OrchDirection::GeminiToGpt,
        safety: SafetyMode::Safe,
        config: &config,
        theme: &theme,
        quota: &quota,
        input_lines: &input_lines,
        cursor_row: 0,
        cursor_col: 0,
        busy_label: None,
        busy_elapsed_secs: None,
        live_tps: None,
        spinner_tick: 0,
        active_plan_confirm: None,
        active_permission: Some(PermissionOverlayView {
            agent: AgentKind::Gpt,
            title: "Выполнить команду",
            detail: "$ echo synthetic_check",
            options: &options,
            selected: 0,
        }),
        active_question: None,
        show_tool_details: false,
        expanded_tool_groups: &empty_tg,
        tool_groups_ui_rev: 0,
        focused_tool_group: None,
        scroll_pin_group: None,
        tasks: &[],
        tasks_expanded: false,
        queued_preview: None,
        scroll_anchor_top: None,
        chat_list: &chat_list,
        model_picker: &model_picker,
        usage_modal: &usage_modal,
        theme_picker: &theme_picker,
        settings_modal: &settings_modal,
        diff_modal: &diff_modal,
        keys_modal: &keys_modal,
        command_palette: &Default::default(),
        recent_actions: &Default::default(),
        action_ctx: Default::default(),
        compact_ui: false,
        search: None,
        project_config_active: false,
        completion: &completion,
        pending_images: &[],
        mouse_pos: None,
        hovered_link: None,
        feed_selection: None,
        input_mouse_selection: None,
        input_key_selection: None,
        notice: None,
    };

    let mut cache = MarkdownRenderCache::default();
    let mut terminal = Terminal::new(TestBackend::new(100, 28)).unwrap();
    terminal
        .draw(|f| {
            render_app(f, &view, &mut cache);
        })
        .unwrap();
    let text = buffer_text(terminal.backend().buffer());
    assert!(text.contains(AgentKind::Gpt.label()), "missing agent label");
    assert!(text.contains("Выполнить команду"), "missing title");
    assert!(text.contains("$ echo synthetic_check"), "missing detail");
    assert!(text.contains("1. Allow once"), "missing option 1");
    assert!(text.contains("2. Deny action"), "missing option 2");
    assert!(text.contains("Esc Отмена"), "missing cancel hint");
    assert!(text.contains("n Отказать"), "missing deny hint");
    assert!(text.contains("y Разрешить"), "missing allow hint");
}
