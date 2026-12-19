use crate::theme::{TasksStyle, Theme};
use crate::types::{truncate_chars, TaskStatus};
use crate::ui::effects::{shimmer_peak_color, shimmer_spans};
use crate::ui::view::{ChatSearchView, UiView};
use crate::ui::SPINNER_FRAMES;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

pub(super) fn render_search_bar(f: &mut Frame, area: Rect, sr: &ChatSearchView<'_>, t: &Theme) {
    if area.height == 0 || area.width < 12 {
        return;
    }
    let bg = t.c(&t.surface);
    let count_str = if sr.total == 0 {
        if sr.query.is_empty() {
            String::new()
        } else {
            "  0/0".to_string()
        }
    } else {
        format!("  {}/{}", sr.current + 1, sr.total)
    };
    let hint = if sr.typing {
        "  Enter/↓: след · ↑: пред · Tab: к тексту · Esc"
    } else {
        "  n/↓: след · N/↑: пред · /: ввод · Esc"
    };
    let head = " Поиск: ";
    let avail = (area.width as usize)
        .saturating_sub(head.width() + count_str.width() + hint.width() + 2)
        .max(4);
    let spans = vec![
        Span::styled(
            head,
            Style::default()
                .fg(t.c(&t.accent))
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            truncate_chars(sr.query, avail),
            Style::default().fg(t.c(&t.text)).bg(bg),
        ),
        Span::styled(
            count_str,
            Style::default()
                .fg(if sr.total == 0 && !sr.query.is_empty() {
                    t.c(&t.err_color)
                } else {
                    t.c(&t.ok_color)
                })
                .bg(bg),
        ),
        Span::styled(hint, Style::default().fg(t.c(&t.muted)).bg(bg)),
    ];
    f.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(bg)),
        area,
    );
}

pub(super) fn render_tasks_panel(f: &mut Frame, area: Rect, view: &UiView<'_>) {
    if view.tasks.is_empty() || area.height == 0 || area.width < 12 {
        return;
    }
    let t = view.theme;
    let total = view.tasks.len();
    let done_cnt = view
        .tasks
        .iter()
        .filter(|s| s.status == TaskStatus::Done)
        .count();
    let active_step = view
        .tasks
        .iter()
        .find(|s| s.status == TaskStatus::InProgress)
        .or_else(|| view.tasks.iter().find(|s| s.status == TaskStatus::Pending));

    let bg = t.c(&t.bg);
    let max_w = area.width.saturating_sub(2) as usize;
    let mut out_lines: Vec<Line<'static>> = Vec::new();
    let label_core = format!("{done_cnt}/{total} steps");
    let shimmer_full = if let Some(step) = active_step {
        let step_avail = max_w.saturating_sub(label_core.width() + 8);
        if step_avail > 4 {
            format!("{label_core} · {}", truncate_chars(&step.title, step_avail))
        } else {
            label_core
        }
    } else {
        label_core
    };

    let mut head_spans = Vec::new();
    let used;
    if view.busy_label.is_some() {
        let frame = SPINNER_FRAMES[view.spinner_tick % SPINNER_FRAMES.len()];
        head_spans.push(Span::styled(
            format!(" {frame} "),
            Style::default().fg(t.c(&t.warn_color)).bg(bg),
        ));
        let clipped_shimmer = truncate_chars(&shimmer_full, max_w.saturating_sub(3));
        used = 3 + clipped_shimmer.width();
        head_spans.extend(shimmer_spans(
            &clipped_shimmer,
            view.spinner_tick,
            t.c(&t.muted),
            shimmer_peak_color(t),
            Some(bg),
            false,
        ));
    } else {
        let clipped_head = truncate_chars(&format!(" ⠿ {shimmer_full}"), max_w);
        used = clipped_head.width();
        head_spans.push(Span::styled(
            clipped_head,
            Style::default()
                .fg(t.c(&t.text))
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ));
    }
    let toggle_hint = if t.tasks_style == TasksStyle::Compact {
        ""
    } else if view.tasks_expanded {
        "  (Ctrl+G — свернуть)"
    } else {
        "  (Ctrl+G — развернуть)"
    };
    if !toggle_hint.is_empty() && used + toggle_hint.width() <= max_w {
        head_spans.push(Span::styled(
            toggle_hint,
            Style::default().fg(t.c(&t.muted)).bg(bg),
        ));
    }
    out_lines.push(Line::from(head_spans));

    if area.height > 1 && view.tasks_expanded && t.tasks_style == TasksStyle::Expanded {
        let max_rows = (area.height - 1) as usize;
        for (i, step) in view.tasks.iter().take(max_rows).enumerate() {
            let (glyph, g_col) = match step.status {
                TaskStatus::Done => ("✓ ", t.c(&t.ok_color)),
                TaskStatus::InProgress => ("● ", t.c(&t.warn_color)),
                TaskStatus::Pending => ("○ ", t.c(&t.muted)),
                TaskStatus::Failed => ("✗ ", t.c(&t.err_color)),
                TaskStatus::Skipped => ("– ", t.c(&t.muted)),
            };
            let prefix = if i == 0 { "  └ " } else { "    " };
            let title_style = match step.status {
                TaskStatus::InProgress => Style::default().fg(t.c(&t.warn_color)).bg(bg),
                TaskStatus::Pending => Style::default().fg(t.c(&t.text)).bg(bg),
                TaskStatus::Failed => Style::default().fg(t.c(&t.err_color)).bg(bg),
                TaskStatus::Done | TaskStatus::Skipped => Style::default().fg(t.c(&t.muted)).bg(bg),
            };
            out_lines.push(Line::from(vec![
                Span::styled(prefix, Style::default().fg(t.c(&t.muted)).bg(bg)),
                Span::styled(glyph, Style::default().fg(g_col).bg(bg)),
                Span::styled(
                    truncate_chars(&step.title, max_w.saturating_sub(6)),
                    title_style,
                ),
            ]));
        }
    }

    f.render_widget(
        Paragraph::new(out_lines).style(Style::default().bg(bg)),
        area,
    );
}

pub(super) fn render_queued_prompt_bar(
    f: &mut Frame,
    area: Rect,
    count: usize,
    preview: &str,
    t: &Theme,
) {
    if area.height == 0 || area.width < 12 {
        return;
    }
    let bg = t.c(&t.bg);
    let head = format!(" ↳ В очереди ({count}): ");
    let hint = "  (Alt+↑ — вернуть)";
    let one_line = preview.replace(['\r', '\n'], " ");
    let avail = (area.width as usize)
        .saturating_sub(head.width() + hint.width() + 2)
        .max(4);
    let clipped = format!("«{}»", truncate_chars(one_line.trim(), avail));
    let mut spans = vec![
        Span::styled(
            head,
            Style::default()
                .fg(t.c(&t.accent))
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(clipped, Style::default().fg(t.c(&t.text)).bg(bg)),
    ];
    if area.width as usize >= 36 {
        spans.push(Span::styled(
            hint,
            Style::default().fg(t.c(&t.muted)).bg(bg),
        ));
    }
    f.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(bg)),
        area,
    );
}

pub(super) fn render_pinned_thinking_bar(f: &mut Frame, area: Rect, view: &UiView<'_>) {
    let Some(label) = view.busy_label else {
        return;
    };
    let t = view.theme;
    let bg = t.c(&t.bg);
    let frame = SPINNER_FRAMES[view.spinner_tick % SPINNER_FRAMES.len()];
    let secs = view.busy_elapsed_secs.unwrap_or(0);
    let tps_part = view
        .live_tps
        .map(|tps| format!(" · {tps:.1} tok/s"))
        .unwrap_or_default();

    let send_part = format!(" · Alt+I: {}", view.config.busy_send_mode.short_label());
    let suffix = format!(" ({secs}s{tps_part}{send_part} · esc — стоп)");
    let label_budget = (area.width as usize)
        .saturating_sub(3 + suffix.width())
        .max(6);
    let clipped_label = truncate_chars(label, label_budget);
    let mut spans = vec![Span::styled(
        format!(" {frame} "),
        Style::default().fg(t.c(&t.warn_color)).bg(bg),
    )];
    spans.extend(shimmer_spans(
        &clipped_label,
        view.spinner_tick,
        t.c(&t.muted),
        shimmer_peak_color(t),
        Some(bg),
        false,
    ));
    let used = 3 + clipped_label.width();
    let rem = (area.width as usize).saturating_sub(used);
    if rem > 3 {
        spans.push(Span::styled(
            truncate_chars(&suffix, rem),
            Style::default().fg(t.c(&t.muted)).bg(bg),
        ));
    }

    f.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(bg)),
        area,
    );
}

pub(super) fn render_pending_images_bar(
    f: &mut Frame,
    area: Rect,
    images: &[String],
    theme: &Theme,
) {
    let names: Vec<String> = images
        .iter()
        .map(|p| {
            std::path::Path::new(p)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(p)
                .to_string()
        })
        .collect();
    let max_names = area.width.saturating_sub(32).max(8) as usize;
    let line = Line::from(vec![
        Span::styled(
            format!(" 🖼 Фото ({}): ", images.len()),
            Style::default()
                .fg(theme.c(&theme.accent))
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            truncate_chars(&names.join(", "), max_names),
            Style::default().fg(theme.c(&theme.text)),
        ),
        Span::styled(
            "  ·  Ctrl+X — очистить",
            Style::default().fg(theme.c(&theme.muted)),
        ),
    ]);
    f.render_widget(
        Paragraph::new(line).style(Style::default().bg(theme.c(&theme.surface))),
        area,
    );
}
