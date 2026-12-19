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
    let view = UiView {
        thread,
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
fn frame_hash(cells: &[ratatui::buffer::Cell]) -> u64 {
    format!("{cells:?}")
        .bytes()
        .fold(0xcbf29ce484222325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
        })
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
        let mut frames = Vec::new();
        for (width, height) in [(80, 24), (120, 40), (160, 50)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            for _ in 0..2 {
                terminal
                    .draw(|f| {
                        let result = render_app(f, &view, &mut cache);
                        assert!(!result.search_matches.is_empty());
                        assert!(!result.copy_blocks.is_empty());
                        assert!(!result.links.is_empty());
                    })
                    .unwrap();
                // FNV-1a over the entire cell grid, including styles.
                frames.push(frame_hash(&terminal.backend().buffer().content));
            }
        }
        assert_eq!(
            frames,
            [
                3449582066648944875,
                3449582066648944875,
                7756137659533419471,
                7756137659533419471,
                2714315383014468841,
                2714315383014468841
            ]
        );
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
    let mut hashes = Vec::new();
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
            for expanded in [false, true] {
                view.show_tool_details = expanded;
                terminal
                    .draw(|f| {
                        let result = render_app(f, &view, &mut cache);
                        assert!(result.copy_blocks.iter().any(|b| b.text.contains("привет")));
                    })
                    .unwrap();
                hashes.push(frame_hash(&terminal.backend().buffer().content));
            }
        });
    }
    assert_eq!(
        hashes,
        [
            7104545111448418303,
            17752595167309973747,
            5316291410481112678,
            5935207589358190089,
            12519194207822059372,
            12519194207822059372
        ]
    );
}
