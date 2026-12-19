use crate::theme::Theme;
use crate::types::{truncate_chars, QuotaInfo};
use crate::ui::chat_list::centered_rect;
use crate::ui::status::format_tokens;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

/// Format remaining reset duration concisely (e.g. `2h14m` or `3d`).
fn format_reset_delta(reset_epoch: Option<i64>) -> String {
    let Some(epoch) = reset_epoch else {
        return String::new();
    };
    let now = chrono::Utc::now().timestamp();
    let diff = epoch - now;
    if diff <= 0 {
        return "now".to_string();
    }
    let mins = diff / 60;
    let hours = mins / 60;
    let days = hours / 24;
    if days >= 1 {
        format!("{}d{}h", days, hours % 24)
    } else if hours >= 1 {
        format!("{}h{}m", hours, mins % 60)
    } else {
        format!("{}m", mins.max(1))
    }
}

#[derive(Debug, Default)]
pub struct UsageModalState {
    pub open: bool,
    pub scroll: usize,
}

fn progress_bar_remaining(rem_pct: f64, width: usize) -> String {
    let pct = rem_pct.clamp(0.0, 100.0);
    let filled = ((pct / 100.0) * width as f64).round() as usize;
    let empty = width.saturating_sub(filled);
    format!("[{}{}]", "█".repeat(filled), "░".repeat(empty))
}

fn quota_color(rem_pct: f64, ok_color: Color, theme: &Theme) -> Color {
    if rem_pct <= 15.0 {
        theme.c(&theme.err_color)
    } else if rem_pct <= 35.0 {
        theme.c(&theme.warn_color)
    } else {
        ok_color
    }
}

fn render_remaining_row(
    label: &str,
    rem_opt: Option<f64>,
    reset_epoch: Option<i64>,
    bar_width: usize,
    ok_color: Color,
    theme: &Theme,
) -> Line<'static> {
    let text_style = Style::default().fg(theme.c(&theme.text));
    let muted = Style::default().fg(theme.c(&theme.muted));

    if let Some(rem) = rem_opt {
        let color = quota_color(rem, ok_color, theme);
        let reset = format_reset_delta(reset_epoch);
        Line::from(vec![
            Span::styled(format!("  {label:<16}: "), text_style),
            Span::styled(
                progress_bar_remaining(rem, bar_width),
                Style::default().fg(color),
            ),
            Span::styled(
                format!("  {rem:.0}%"),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                if reset.is_empty() {
                    String::new()
                } else {
                    format!(" · сброс {reset}")
                },
                muted,
            ),
        ])
    } else {
        Line::from(Span::styled(
            format!("  {label:<16}: загрузка / нет данных"),
            muted,
        ))
    }
}

pub fn render_usage_modal(
    f: &mut Frame,
    quota: &QuotaInfo,
    state: &UsageModalState,
    theme: &Theme,
) {
    let area = centered_rect(76, 76, f.area());
    f.render_widget(Clear, area);

    let border_type = if theme.rounded_borders {
        BorderType::Rounded
    } else {
        BorderType::Plain
    };

    let outer = Block::default()
        .title(" Лимиты подписок (/usage) ")
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(Style::default().fg(theme.c(&theme.border_active)))
        .style(
            Style::default()
                .bg(theme.c(&theme.surface))
                .fg(theme.c(&theme.text)),
        );

    let inner = outer.inner(area);
    f.render_widget(outer, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(4), Constraint::Length(1)])
        .split(inner);

    let bar_w = (inner.width.saturating_sub(42) as usize).clamp(8, 20);
    let sep_w = (inner.width.saturating_sub(4) as usize).clamp(10, 65);

    let mut lines: Vec<Line<'static>> = Vec::new();
    let gpt_color = theme.c(&theme.gpt_color);
    let gem_color = theme.c(&theme.gemini_color);
    let orch_color = theme.c(&theme.orch_color);
    let muted = Style::default().fg(theme.c(&theme.muted));
    let text_style = Style::default().fg(theme.c(&theme.text));

    // ---- Section 1: Gemini & Claude (AGY) ----
    let agy_st = if quota.agy_status.is_empty() {
        "OK"
    } else {
        &quota.agy_status
    };
    lines.push(Line::from(Span::styled(
        format!(" {} Gemini (AGY)  [статус: {agy_st}]", theme.gemini_icon),
        Style::default().fg(gem_color).add_modifier(Modifier::BOLD),
    )));
    lines.push(render_remaining_row(
        "5-часовое окно",
        quota.agy_gemini_5h_rem,
        quota.agy_gemini_5h_reset,
        bar_w,
        gem_color,
        theme,
    ));
    lines.push(render_remaining_row(
        "Недельное (7д)",
        quota.agy_gemini_7d_rem,
        quota.agy_gemini_7d_reset,
        bar_w,
        gem_color,
        theme,
    ));
    lines.push(Line::from(vec![
        Span::styled("  Расход (логи)   : ", text_style),
        Span::styled(
            format!(
                "5ч {} ({} отв.)  ·  7д {} ({} отв.)",
                format_tokens(quota.agy_5h_tokens),
                quota.agy_5h_turns,
                format_tokens(quota.agy_7d_tokens),
                quota.agy_7d_turns
            ),
            muted,
        ),
    ]));

    lines.push(Line::from(""));

    // Claude pool in AGY
    lines.push(Line::from(Span::styled(
        " ◆ Claude (пул AGY)",
        Style::default().fg(orch_color).add_modifier(Modifier::BOLD),
    )));
    lines.push(render_remaining_row(
        "5-часовое окно",
        quota.agy_claude_5h_rem,
        quota.agy_claude_5h_reset,
        bar_w,
        orch_color,
        theme,
    ));
    lines.push(render_remaining_row(
        "Недельное (7д)",
        quota.agy_claude_7d_rem,
        quota.agy_claude_7d_reset,
        bar_w,
        orch_color,
        theme,
    ));

    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        format!(" {}", "─".repeat(sep_w)),
        muted,
    )));
    lines.push(Line::from(""));

    // ---- Section 2: ChatGPT (Codex) ----
    let plan = quota
        .codex_plan
        .as_deref()
        .map(|p| format!(" (подписка: {p})"))
        .unwrap_or_default();
    lines.push(Line::from(Span::styled(
        format!(" {} ChatGPT / Codex{plan}", theme.gpt_icon),
        Style::default().fg(gpt_color).add_modifier(Modifier::BOLD),
    )));
    lines.push(render_remaining_row(
        "5-часовое окно",
        quota.codex_5h_used.map(|u| (100.0 - u).max(0.0)),
        quota.codex_5h_reset,
        bar_w,
        gpt_color,
        theme,
    ));
    lines.push(render_remaining_row(
        "Недельное (7д)",
        quota.codex_7d_used.map(|u| (100.0 - u).max(0.0)),
        quota.codex_7d_reset,
        bar_w,
        gpt_color,
        theme,
    ));

    let view_h = chunks[0].height as usize;
    let max_scroll = lines.len().saturating_sub(view_h);
    let top = state.scroll.min(max_scroll);
    let visible: Vec<Line<'static>> = lines.into_iter().skip(top).take(view_h).collect();
    f.render_widget(Paragraph::new(visible), chunks[0]);

    let hint_txt = if max_scroll > 0 {
        " ↑/↓: прокрутка · r: обновить · Esc/Enter: закрыть"
    } else {
        " r: обновить · Esc/Enter: закрыть"
    };
    let hint = Paragraph::new(truncate_chars(hint_txt, inner.width as usize)).style(muted);
    f.render_widget(hint, chunks[1]);
}
