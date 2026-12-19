use crate::theme::Theme;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

pub(in crate::ui) fn resolve_feed_scroll(
    total_lines: usize,
    visible_h: usize,
    anchor_top: Option<usize>,
) -> (usize, usize, usize) {
    let max_scroll = total_lines.saturating_sub(visible_h);
    let top_offset = match anchor_top {
        Some(top) => top.min(max_scroll),
        None => max_scroll,
    };
    let lines_below = max_scroll.saturating_sub(top_offset);
    (max_scroll, top_offset, lines_below)
}

pub(super) fn bottom_bar(
    f: &mut Frame,
    inner: Rect,
    lines_below: usize,
    t: &Theme,
) -> Option<Rect> {
    // Subtle scroll-to-bottom indicator pill when scrolled up.
    let mut scroll_bottom_bar = None;
    if lines_below > 0 && inner.height >= 4 && inner.width >= 24 {
        let label = format!(" ↓ К концу (↑ {lines_below}) · End ");
        let pill_w = (label.width() as u16).min(inner.width);
        let pill_x = inner.x + inner.width.saturating_sub(pill_w) / 2;
        let pill_y = inner.y + inner.height - 1;
        let pill_rect = Rect::new(pill_x, pill_y, pill_w, 1);
        f.render_widget(Clear, pill_rect);
        f.render_widget(
            Paragraph::new(Span::styled(
                label,
                Style::default()
                    .fg(t.c(&t.accent))
                    .bg(t.c(&t.surface))
                    .add_modifier(Modifier::BOLD),
            )),
            pill_rect,
        );
        scroll_bottom_bar = Some(pill_rect);
    }

    scroll_bottom_bar
}
