use crate::theme::Theme;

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
            format!("  {title}  "),
            Style::default()
                .fg(theme.c(&theme.text))
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .padding(ratatui::widgets::Padding::horizontal(1))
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
        let tok_w = tok.width();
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
        format!(" {}", clip(text, width.saturating_sub(2))),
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
        let piece_w = key.width() + 1 + label.width();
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

mod confirm;
pub(crate) use confirm::render_confirmation;
pub use confirm::{Confirmation, Destructive};

use super::settings_modal::SettingsTab;
use crate::config::ChatKindFilter;
use ratatui::{
    widgets::{Clear, Paragraph},
    Frame,
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Only clickable cells from the last rendered modal are sent to the event loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Chat(usize),
    Menu(usize),
    Scope,
    Filter(ChatKindFilter),
    More,
    Provider(crate::types::AgentKind),
    Model(usize),
    Effort(usize),
    Role(super::model_picker::OrchPickerField),
    Tab(SettingsTab),
    Setting(usize),
    Apply,
    Cancel,
    Confirm(bool),
}
pub type Hits = Vec<(Rect, Hit)>;

pub fn clip(value: &str, width: u16) -> String {
    let n = width as usize;
    if n == 0 {
        return String::new();
    }
    if value.width() <= n {
        return value.to_owned();
    }
    let mut left = n - 1;
    let mut s = String::new();
    for c in value.chars() {
        let w = c.width().unwrap_or(0);
        if w > left {
            break;
        }
        left -= w;
        s.push(c);
    }
    s.push('…');
    s
}
pub fn row(r: Rect, n: u16) -> Rect {
    if n >= r.height {
        return Rect::default();
    }
    Rect::new(r.x, r.y + n, r.width, 1)
}
pub fn cols(r: Rect, start: u16, width: u16) -> Rect {
    let start = start.min(r.width);
    Rect::new(r.x + start, r.y, width.min(r.width - start), r.height)
}
pub fn window(f: &mut Frame, title: &str, w: u16, h: u16, t: &Theme) -> Rect {
    let a = modal_rect(f.area(), 100, 100, 1, 1, w, h);
    f.render_widget(Clear, a);
    let b = modal_block(clip(title, a.width.saturating_sub(6)), t);
    let inner = b.inner(a);
    f.render_widget(b, a);
    inner
}
pub fn selected(t: &Theme, active: bool) -> Style {
    let base = Style::default().fg(t.c(&t.text));
    if active {
        base.bg(t.c(&t.selection_bg)).add_modifier(Modifier::BOLD)
    } else {
        base
    }
}
pub fn token(
    f: &mut Frame,
    r: Rect,
    label: &str,
    active: bool,
    t: &Theme,
    hit: Hit,
    hits: &mut Hits,
) -> u16 {
    let w = (label.width() + 2).min(r.width as usize) as u16;
    let a = cols(r, 0, w);
    let style = if active {
        selected(t, true).fg(t.c(&t.accent))
    } else {
        Style::default().fg(t.c(&t.muted))
    };
    f.render_widget(
        Paragraph::new(clip(label, w.saturating_sub(2)))
            .centered()
            .style(style),
        a,
    );
    if !a.is_empty() {
        hits.push((a, hit));
    }
    w
}
pub fn search(
    f: &mut Frame,
    a: Rect,
    prompt: &str,
    value: &str,
    placeholder: &str,
    focus: bool,
    t: &Theme,
) -> Option<(u16, u16)> {
    if a.is_empty() {
        return None;
    }
    let prefix = clip(&format!(" {prompt}  "), a.width.saturating_sub(1));
    let avail = (a.width as usize).saturating_sub(prefix.width() + 1);
    let mut remaining = avail;
    let mut start = value.len();
    for (i, c) in value.char_indices().rev() {
        let w = c.width().unwrap_or(0);
        if w > remaining {
            break;
        }
        start = i;
        remaining -= w;
    }
    let text = &value[start..];
    let x = a.x + (prefix.width() + text.width()).min(a.width.saturating_sub(1) as usize) as u16;
    let spans = vec![
        Span::styled(prefix, Style::default().fg(t.c(&t.accent))),
        if value.is_empty() {
            Span::styled(placeholder, Style::default().fg(t.c(&t.muted)))
        } else {
            Span::styled(text, Style::default().fg(t.c(&t.text)))
        },
    ];
    f.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(t.c(&t.bg))),
        a,
    );
    if focus {
        f.set_cursor_position((x, a.y));
        return Some((x, a.y));
    }
    None
}
pub fn empty(f: &mut Frame, r: Rect, msg: &str, t: &Theme) {
    f.render_widget(
        Paragraph::new(msg)
            .centered()
            .style(Style::default().fg(t.c(&t.muted))),
        row(r, r.height / 2),
    );
}
pub fn scrollbar(f: &mut Frame, a: Rect, pos: usize, total: usize, visible: usize, t: &Theme) {
    if a.is_empty() || total <= visible || a.height < 2 {
        return;
    }
    let h = a.height as usize;
    let thumb = (h * visible / total).max(1);
    let top = (h - thumb) * pos.min(total - visible) / (total - visible);
    for i in 0..h {
        let on = (top..top + thumb).contains(&i);
        let cell = &mut f.buffer_mut()[(a.right() - 1, a.y + i as u16)];
        cell.set_symbol(if on { "┃" } else { "│" })
            .set_fg(t.c(if on { &t.accent } else { &t.border }));
    }
}
pub fn controls(f: &mut Frame, a: Rect, items: &[(&str, Hit)], t: &Theme, hits: &mut Hits) {
    let mut x = 0;
    for &(label, hit) in items {
        if x + label.width() + 2 > a.width as usize {
            break;
        }
        x += token(
            f,
            cols(a, x as u16, a.width),
            label,
            hit == Hit::Apply,
            t,
            hit,
            hits,
        ) as usize
            + 1;
    }
}
