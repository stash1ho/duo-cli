use crate::theme::Theme;
use crate::types::{truncate_chars, ChatMode};
use crate::ui::chrome::badge;
use crate::ui::view::UiView;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use std::path::Path;
use unicode_width::UnicodeWidthStr;

/// Minimal 1-row top context header.
/// Automatically hidden in compact mode or on very short terminals (< 16 rows).
pub fn render_header(f: &mut Frame, area: Rect, view: &UiView<'_>) {
    if area.height == 0 || area.width < 20 {
        return;
    }
    let bg = view.theme.c(&view.theme.surface);
    let fg = view.theme.c(&view.theme.text);
    let muted = view.theme.c(&view.theme.muted);
    let accent = view.theme.c(&view.theme.accent);

    let mode_color = match view.mode {
        ChatMode::Gemini => view.theme.c(&view.theme.gemini_color),
        ChatMode::Gpt => view.theme.c(&view.theme.gpt_color),
        ChatMode::Orch => view.theme.c(&view.theme.orch_color),
    };

    let mut left: Vec<Span<'static>> = vec![
        Span::styled(
            " ✦ ",
            Style::default()
                .fg(accent)
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            "duo",
            Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            "  │  ",
            Style::default().fg(view.theme.c(&view.theme.border)).bg(bg),
        ),
    ];

    let chat_kind = match view.mode {
        ChatMode::Gemini => "AGY",
        ChatMode::Gpt => "GPT",
        ChatMode::Orch => "MIX",
    };
    let title_raw = if view.thread.messages.is_empty() {
        "Новый чат"
    } else if view.thread.title.trim().is_empty() {
        "Без названия"
    } else {
        view.thread.title.trim()
    };

    // Build right side first so we know exact space left for chat title.
    let ws_name = Path::new(&view.thread.workspace)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(&view.thread.workspace);

    let mut right: Vec<Span<'static>> = Vec::new();
    let mut right_w = 1usize;

    if view.mode == ChatMode::Orch && area.width >= 76 {
        let dir = view.orch_dir.label();
        let pill = format!(" ⇄ {dir} ");
        right_w += pill.width() + 2;
        right.push(Span::styled(
            pill,
            Style::default()
                .fg(mode_color)
                .bg(view.theme.c(&view.theme.code_bg))
                .add_modifier(Modifier::BOLD),
        ));
        right.push(Span::styled("  ", Style::default().bg(bg)));
    }
    if view.project_config_active && area.width >= 68 {
        let tok = ".duo.toml";
        right_w += tok.width() + 3;
        right.push(Span::styled(
            tok,
            Style::default()
                .fg(view.theme.c(&view.theme.ok_color))
                .bg(bg),
        ));
        right.push(Span::styled(
            " · ",
            Style::default().fg(view.theme.c(&view.theme.border)).bg(bg),
        ));
    }
    let ws_cap = (area.width as usize / 4).clamp(8, 28);
    let ws_shown = truncate_chars(ws_name, ws_cap);
    right_w += ws_shown.width() + 2;
    right.push(Span::styled(ws_shown, Style::default().fg(muted).bg(bg)));
    right.push(Span::styled(" ", Style::default().bg(bg)));

    let left_used = 10usize;
    let kind_badge_w = if area.width >= 54 {
        chat_kind.width() + 4
    } else {
        0
    };
    let title_cap = (area.width as usize)
        .saturating_sub(left_used + right_w + kind_badge_w + 2)
        .max(6);
    let title_shown = truncate_chars(title_raw, title_cap);
    left.push(Span::styled(
        title_shown.clone(),
        Style::default().fg(fg).bg(bg),
    ));

    if area.width >= 54 {
        left.push(Span::styled("  ", Style::default().bg(bg)));
        left.push(badge(
            chat_kind,
            mode_color,
            view.theme.c(&view.theme.code_bg),
        ));
    }

    let left_w = left_used + title_shown.width() + kind_badge_w;
    let pad = (area.width as usize).saturating_sub(left_w + right_w);
    let mut spans = left;
    spans.push(Span::styled(" ".repeat(pad), Style::default().bg(bg)));
    spans.extend(right);

    f.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(bg)),
        area,
    );
}
#[allow(dead_code)]
fn _keep_theme_import(_: &Theme) {}
