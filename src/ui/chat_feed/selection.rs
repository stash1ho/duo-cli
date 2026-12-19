use crate::ui::markdown::{LineWrapMeta, SelectableRow};
use ratatui::layout::Rect;
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

pub(super) fn capture_rows(
    f: &mut Frame,
    inner: Rect,
    line_meta: &[LineWrapMeta],
    top_offset: usize,
) -> Vec<SelectableRow> {
    // Capture exact rendered rows before overlays so text selection copies clean feed text.
    let mut feed_rows: Vec<SelectableRow> = Vec::with_capacity(inner.height as usize);
    {
        let buf = f.buffer_mut();
        for (rel_y, y) in (inner.y..inner.y.saturating_add(inner.height)).enumerate() {
            let mut row = String::new();
            let mut x = inner.x;
            while x < inner.x.saturating_add(inner.width) {
                let Some(cell) = buf.cell((x, y)) else {
                    break;
                };
                let sym = cell.symbol();
                let w = sym.width();
                row.push_str(sym);
                x = x.saturating_add(w.max(1) as u16);
            }
            let meta = line_meta
                .get(top_offset + rel_y)
                .copied()
                .unwrap_or_default();
            feed_rows.push(SelectableRow {
                text: row.trim_end().to_string(),
                join_prev: meta.join_prev,
                cont_prefix_cols: meta.cont_prefix_cols,
                lead_skip_cols: meta.lead_skip_cols,
            });
        }
    }

    feed_rows
}
