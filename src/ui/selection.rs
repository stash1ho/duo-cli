use ratatui::layout::Rect;
use ratatui::style::Color;

pub(super) fn highlight_mouse_rect_selection(
    buf: &mut ratatui::buffer::Buffer,
    clip: Rect,
    start: (u16, u16),
    end: (u16, u16),
    sel_bg: Color,
) {
    if clip.width == 0 || clip.height == 0 {
        return;
    }
    let ((sy, sx), (ey, ex)) = if (start.1, start.0) <= (end.1, end.0) {
        ((start.1, start.0), (end.1, end.0))
    } else {
        ((end.1, end.0), (start.1, start.0))
    };
    let min_y = clip.y;
    let max_y = clip.y + clip.height.saturating_sub(1);
    let min_x = clip.x;
    let max_x = clip.x + clip.width.saturating_sub(1);
    if ey < min_y || sy > max_y {
        return;
    }
    for y in sy.clamp(min_y, max_y)..=ey.clamp(min_y, max_y) {
        let row_x0 = if y == sy {
            sx.clamp(min_x, max_x)
        } else {
            min_x
        };
        let row_x1 = if y == ey {
            ex.clamp(min_x, max_x)
        } else {
            max_x
        };
        for x in row_x0..=row_x1 {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_style(cell.style().bg(sel_bg));
            }
        }
    }
}
