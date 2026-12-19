use crate::ui::chat_feed::FeedCopyBlock;
use crate::ui::markdown::LinkSpan;
use crate::ui::view::{Osc8Cell, Osc8Run, ScreenCopyBlock, ScreenLink, UiView};
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

pub(super) struct Viewport {
    pub inner: Rect,
    pub top_offset: usize,
    pub visible_end: usize,
    pub modal_open: bool,
    pub scroll_bottom_bar: Option<Rect>,
    pub tooltip_rect: Option<Rect>,
}
impl Viewport {
    pub(super) fn project(
        self,
        all_links: Vec<LinkSpan>,
        all_copy_blocks: Vec<FeedCopyBlock>,
    ) -> (Vec<ScreenLink>, Vec<ScreenCopyBlock>) {
        let Self {
            inner,
            top_offset,
            visible_end,
            modal_open,
            scroll_bottom_bar,
            tooltip_rect,
        } = self;
        let span_overlaps_rect = |x0: u16, x1: u16, y: u16, r: Rect| -> bool {
            y >= r.y
                && y < r.y.saturating_add(r.height)
                && x0 < r.x.saturating_add(r.width)
                && x1 > r.x
        };

        // Map visible links to screen coordinates (excluding areas covered by overlays/pills/modals).
        let screen_links: Vec<ScreenLink> = if modal_open {
            Vec::new()
        } else {
            all_links
                .into_iter()
                .filter(|l| l.line_idx >= top_offset && l.line_idx < visible_end)
                .filter_map(|l| {
                    let y = inner.y + (l.line_idx - top_offset) as u16;
                    let x_start = inner.x + l.start_col as u16;
                    let x_end = (inner.x + l.end_col as u16).min(inner.x + inner.width);
                    if x_start >= x_end {
                        return None;
                    }
                    if scroll_bottom_bar.is_some_and(|r| span_overlaps_rect(x_start, x_end, y, r)) {
                        return None;
                    }
                    if tooltip_rect.is_some_and(|r| span_overlaps_rect(x_start, x_end, y, r)) {
                        return None;
                    }
                    Some(ScreenLink {
                        y,
                        x_start,
                        x_end,
                        url: l.url,
                        link_id: l.link_id,
                    })
                })
                .collect()
        };

        // Map visible copyable blocks ([Копировать] button & Ctrl+Click block bounds).
        let screen_copy_blocks: Vec<ScreenCopyBlock> = if modal_open || visible_end == 0 {
            Vec::new()
        } else {
            all_copy_blocks
                .into_iter()
                .filter(|b| b.end_line >= top_offset && b.start_line < visible_end)
                .map(|b| {
                    let y_start = inner.y + b.start_line.saturating_sub(top_offset) as u16;
                    let y_end = inner.y
                        + (b.end_line.min(visible_end.saturating_sub(1)) - top_offset) as u16;
                    let (btn_y, btn_x_start, btn_x_end) = if b.btn_line >= top_offset
                        && b.btn_line < visible_end
                    {
                        let by = inner.y + (b.btn_line - top_offset) as u16;
                        let bx0 = inner.x + b.btn_col_start as u16;
                        let bx1 = (inner.x + b.btn_col_end as u16).min(inner.x + inner.width);
                        let occluded = bx0 >= bx1
                            || scroll_bottom_bar
                                .is_some_and(|r| span_overlaps_rect(bx0, bx1, by, r))
                            || tooltip_rect.is_some_and(|r| span_overlaps_rect(bx0, bx1, by, r));
                        if occluded {
                            (by, 0, 0)
                        } else {
                            (by, bx0, bx1)
                        }
                    } else {
                        (y_start, 0, 0)
                    };
                    ScreenCopyBlock {
                        y_start,
                        y_end,
                        btn_y,
                        btn_x_start,
                        btn_x_end,
                        text: b.text,
                        label: b.label,
                    }
                })
                .collect()
        };

        (screen_links, screen_copy_blocks)
    }
}
pub(super) fn hover(
    f: &mut Frame,
    view: &UiView<'_>,
    modal_open: bool,
    screen_links: &[ScreenLink],
    screen_copy_blocks: &[ScreenCopyBlock],
) {
    let t = view.theme;
    // Visually highlight all screen segments of the currently hovered link or copy button.
    if !modal_open {
        let hover_fg = t.c(&t.text);
        let hover_bg = t.c(&t.hover_bg);
        let hovered_id = view.mouse_pos.and_then(|(mx, my)| {
            screen_links
                .iter()
                .find(|l| my == l.y && mx >= l.x_start && mx < l.x_end)
                .map(|l| l.link_id)
        });
        if let Some(hid) = hovered_id {
            let buf = f.buffer_mut();
            for l in screen_links.iter().filter(|l| l.link_id == hid) {
                for x in l.x_start..l.x_end {
                    if let Some(cell) = buf.cell_mut((x, l.y)) {
                        let st = cell
                            .style()
                            .fg(hover_fg)
                            .bg(hover_bg)
                            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED);
                        cell.set_style(st);
                    }
                }
            }
        } else if let Some((mx, my)) = view.mouse_pos {
            if let Some(cb) = screen_copy_blocks.iter().find(|b| {
                b.btn_x_start < b.btn_x_end
                    && my == b.btn_y
                    && mx >= b.btn_x_start
                    && mx < b.btn_x_end
            }) {
                let buf = f.buffer_mut();
                for x in cb.btn_x_start..cb.btn_x_end {
                    if let Some(cell) = buf.cell_mut((x, cb.btn_y)) {
                        let st = cell
                            .style()
                            .fg(hover_fg)
                            .bg(hover_bg)
                            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED);
                        cell.set_style(st);
                    }
                }
            }
        }
    }
}
pub(super) fn capture_osc8(f: &mut Frame, screen_links: &[ScreenLink]) -> Vec<Osc8Run> {
    // Capture exact styled cells for OSC 8 native hyperlink overlays.
    let mut osc8_runs: Vec<Osc8Run> = Vec::with_capacity(screen_links.len());
    if !screen_links.is_empty() {
        let buf = f.buffer_mut();
        for l in screen_links {
            let mut cells = Vec::new();
            let mut x = l.x_start;
            while x < l.x_end {
                let Some(cell) = buf.cell((x, l.y)) else {
                    break;
                };
                let sym = cell.symbol().to_string();
                let step = (sym.width().max(1)) as u16;
                cells.push(Osc8Cell {
                    symbol: sym,
                    style: cell.style(),
                });
                x = x.saturating_add(step);
            }
            if !cells.is_empty() {
                osc8_runs.push(Osc8Run {
                    y: l.y,
                    x_start: l.x_start,
                    url: l.url.clone(),
                    link_id: l.link_id,
                    cells,
                });
            }
        }
    }

    osc8_runs
}
