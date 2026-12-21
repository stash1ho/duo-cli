use crate::theme::Theme;
use crate::types::truncate_chars;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders};

/// Compute a centered modal rectangle safely clamped to `area`, including tiny terminals.
pub fn modal_rect(
    area: Rect,
    pct_x: u16,
    pct_y: u16,
    min_w: u16,
    min_h: u16,
    max_w: u16,
    max_h: u16,
) -> Rect {
    if area.width == 0 || area.height == 0 {
        return area;
    }
    let avail_w = area
        .width
        .saturating_sub(if area.width > 6 { 2 } else { 0 });
    let avail_h = area
        .height
        .saturating_sub(if area.height > 6 { 2 } else { 0 });
    let eff_min_w = min_w.min(avail_w);
    let eff_min_h = min_h.min(avail_h);
    let target_w = ((u32::from(area.width) * u32::from(pct_x)) / 100) as u16;
    let target_h = ((u32::from(area.height) * u32::from(pct_y)) / 100) as u16;
    let w = target_w.max(eff_min_w).min(max_w.min(avail_w)).max(1);
    let h = target_h.max(eff_min_h).min(max_h.min(avail_h)).max(1);
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    Rect::new(x, y, w.min(area.width), h.min(area.height))
}

pub fn border_type(theme: &Theme) -> BorderType {
    if theme.rounded_borders {
        BorderType::Rounded
    } else {
        BorderType::Plain
    }
}

pub fn modal_block(title: String, theme: &Theme) -> Block<'static> {
    Block::default()
        .title(Span::styled(
            format!(" {title} "),
            Style::default()
                .fg(theme.c(&theme.text))
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(border_type(theme))
        .border_style(Style::default().fg(theme.c(&theme.border_active)))
        .style(Style::default().bg(theme.c(&theme.surface)))
}

pub fn hairline(width: u16, theme: &Theme) -> Line<'static> {
    Line::from(Span::styled(
        "─".repeat(width as usize),
        Style::default().fg(theme.c(&theme.border)),
    ))
}

pub fn tab_strip(tabs: &[(bool, &str)], width: u16, theme: &Theme) -> Line<'static> {
    let mut spans = vec![Span::raw(" ")];
    let mut used = 1usize;
    let limit = width as usize;
    for (idx, (active, label)) in tabs.iter().enumerate() {
        let sep_len = if idx > 0 { 2 } else { 0 };
        let tok = format!(" {label} ");
        let tok_w = tok.chars().count();
        if used + sep_len + tok_w > limit && idx > 0 {
            break;
        }
        if idx > 0 {
            spans.push(Span::raw("  "));
            used += sep_len;
        }
        let style = if *active {
            Style::default()
                .fg(theme.c(&theme.bg))
                .bg(theme.c(&theme.accent))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.c(&theme.muted))
        };
        spans.push(Span::styled(tok, style));
        used += tok_w;
    }
    Line::from(spans)
}

pub fn badge(label: &str, fg: Color, bg: Color) -> Span<'static> {
    Span::styled(
        format!(" {label} "),
        Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD),
    )
}

pub fn key_cap(key: &str, theme: &Theme, highlighted: bool) -> Span<'static> {
    let (fg, bg) = if highlighted {
        (theme.c(&theme.accent), theme.c(&theme.selection_bg))
    } else {
        (theme.c(&theme.text), theme.c(&theme.code_bg))
    };
    Span::styled(format!(" {key} "), Style::default().fg(fg).bg(bg))
}

pub fn footer_line(text: &str, width: u16, theme: &Theme) -> Line<'static> {
    Line::from(Span::styled(
        format!(
            " {}",
            truncate_chars(text, width.saturating_sub(2) as usize)
        ),
        Style::default().fg(theme.c(&theme.muted)),
    ))
}

/// Build a compact single-line hint bar from `(key, label)` pairs fitting greedily into `width`.
pub fn fit_key_hints(items: &[(String, &str)], width: u16, theme: &Theme) -> Line<'static> {
    let limit = width as usize;
    let mut spans: Vec<Span<'static>> = vec![Span::raw(" ")];
    let mut used = 1usize;

    for (count, (key, label)) in items.iter().enumerate() {
        let sep_w = if count > 0 { 3 } else { 0 };
        let piece_w = key.chars().count() + 1 + label.chars().count();
        if used + sep_w + piece_w > limit {
            break;
        }
        if count > 0 {
            spans.push(Span::styled(
                " · ",
                Style::default().fg(theme.c(&theme.border)),
            ));
            used += sep_w;
        }
        spans.push(Span::styled(
            key.clone(),
            Style::default()
                .fg(theme.c(&theme.accent))
                .add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(
            format!(" {label}"),
            Style::default().fg(theme.c(&theme.muted)),
        ));
        used += piece_w;
    }

    Line::from(spans)
}
