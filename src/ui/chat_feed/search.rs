use crate::ui::markdown::SelectableRow;
use crate::ui::view::UiView;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::Line;
use ratatui::Frame;
use unicode_width::UnicodeWidthChar;

fn find_query_col_ranges(row: &str, q_low: &str) -> Vec<(usize, usize)> {
    let q_chars: Vec<char> = q_low.chars().collect();
    if q_chars.is_empty() {
        return Vec::new();
    }
    let mut row_chars: Vec<(usize, usize, char)> = Vec::new();
    let mut col = 0usize;
    for ch in row.chars() {
        let w = ch.width().unwrap_or(1).max(1);
        let lc = ch.to_lowercase().next().unwrap_or(ch);
        row_chars.push((col, col + w, lc));
        col += w;
    }
    if row_chars.len() < q_chars.len() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + q_chars.len() <= row_chars.len() {
        if (0..q_chars.len()).all(|k| row_chars[i + k].2 == q_chars[k]) {
            out.push((row_chars[i].0, row_chars[i + q_chars.len() - 1].1));
            i += q_chars.len();
        } else {
            i += 1;
        }
    }
    out
}

pub(super) fn search_matches(view: &UiView<'_>, lines: &[Line<'_>]) -> Vec<usize> {
    let search_matches: Vec<usize> = if let Some(ref sr) = view.search {
        let q = sr.query.trim().to_lowercase();
        if q.is_empty() {
            Vec::new()
        } else {
            lines
                .iter()
                .enumerate()
                .filter_map(|(i, l)| {
                    let row: String = l.spans.iter().map(|s| s.content.as_ref()).collect();
                    row.to_lowercase().contains(&q).then_some(i)
                })
                .collect()
        }
    } else {
        Vec::new()
    };

    search_matches
}
pub(super) fn highlight(
    f: &mut Frame,
    view: &UiView<'_>,
    inner: Rect,
    top_offset: usize,
    feed_rows: &[SelectableRow],
) {
    let t = view.theme;
    // Highlight in-chat search matches across visible feed rows.
    if let Some(ref sr) = view.search {
        let q = sr.query.trim().to_lowercase();
        if !q.is_empty() {
            let buf = f.buffer_mut();
            let norm_bg = t.c(&t.hover_bg);
            let norm_fg = t.c(&t.warn_color);
            let cur_bg = t.c(&t.accent);
            let cur_fg = t.c(&t.bg);
            for (rel_y, row) in feed_rows.iter().enumerate() {
                let abs_idx = top_offset + rel_y;
                let y = inner.y + rel_y as u16;
                let is_cur = sr.active_line == Some(abs_idx);
                for (c0, c1) in find_query_col_ranges(&row.text, &q) {
                    for dx in c0..c1 {
                        let x = inner.x + dx as u16;
                        if x < inner.x + inner.width {
                            if let Some(cell) = buf.cell_mut((x, y)) {
                                let mut st = cell
                                    .style()
                                    .bg(if is_cur { cur_bg } else { norm_bg })
                                    .fg(if is_cur { cur_fg } else { norm_fg });
                                if is_cur {
                                    st = st.add_modifier(Modifier::BOLD);
                                }
                                cell.set_style(st);
                            }
                        }
                    }
                }
            }
        }
    }
}
