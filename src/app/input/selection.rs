use crate::app::state::{App, SelectionTarget, TextSelection};
use crate::ui::{RowWrapJoin, SelectableRow};
use ratatui::layout::Rect;
use unicode_width::UnicodeWidthChar;

impl App {
    pub(in crate::app) fn input_selected_bounds(&self) -> Option<((usize, usize), (usize, usize))> {
        let anchor = self.selection.input_anchor?;
        let cur = (self.input.cursor_row, self.input.cursor_col);
        if anchor == cur {
            return None;
        }
        if anchor < cur {
            Some((anchor, cur))
        } else {
            Some((cur, anchor))
        }
    }

    pub(in crate::app) fn extract_input_selection(&self) -> Option<String> {
        let ((r0, c0), (r1, c1)) = self.input_selected_bounds()?;
        if r0 == r1 {
            let line = self.input.lines.get(r0)?;
            let b0 = Self::char_to_byte_idx(line, c0);
            let b1 = Self::char_to_byte_idx(line, c1);
            return Some(line[b0..b1].to_string());
        }
        let mut out = String::new();
        for r in r0..=r1 {
            let Some(line) = self.input.lines.get(r) else {
                continue;
            };
            if r == r0 {
                let b0 = Self::char_to_byte_idx(line, c0);
                out.push_str(&line[b0..]);
            } else if r == r1 {
                out.push('\n');
                let b1 = Self::char_to_byte_idx(line, c1);
                out.push_str(&line[..b1]);
            } else {
                out.push('\n');
                out.push_str(line);
            }
        }
        Some(out)
    }

    pub(in crate::app) fn delete_input_selection(&mut self) -> bool {
        let Some(((r0, c0), (r1, c1))) = self.input_selected_bounds() else {
            self.selection.input_anchor = None;
            return false;
        };
        self.selection.input_anchor = None;
        if r0 == r1 {
            if let Some(line) = self.input.lines.get_mut(r0) {
                let b0 = Self::char_to_byte_idx(line, c0);
                let b1 = Self::char_to_byte_idx(line, c1);
                line.replace_range(b0..b1, "");
            }
        } else if r0 < self.input.lines.len() && r1 < self.input.lines.len() {
            let prefix = {
                let l0 = &self.input.lines[r0];
                let b0 = Self::char_to_byte_idx(l0, c0);
                l0[..b0].to_string()
            };
            let suffix = {
                let l1 = &self.input.lines[r1];
                let b1 = Self::char_to_byte_idx(l1, c1);
                l1[b1..].to_string()
            };
            self.input.lines.drain(r0 + 1..=r1);
            self.input.lines[r0] = format!("{prefix}{suffix}");
        }
        self.input.cursor_row = r0.min(self.input.lines.len().saturating_sub(1));
        let max_c = self.input.lines[self.input.cursor_row].chars().count();
        self.input.cursor_col = c0.min(max_c);
        self.reset_history_nav();
        self.refresh_completion();
        true
    }

    pub(in crate::app) fn set_cursor_from_input_click(&mut self, col_x: u16, row_y: u16) {
        if self.viewport.input_rect.height == 0 || self.viewport.input_rect.width == 0 {
            return;
        }
        let vis_idx = (row_y.saturating_sub(self.viewport.input_rect.y) as usize)
            .min(self.viewport.input_row_map.len().saturating_sub(1));
        let Some(rm) = self.viewport.input_row_map.get(vis_idx) else {
            return;
        };
        let target_col = (col_x.saturating_sub(self.viewport.input_rect.x) as usize)
            .saturating_sub(rm.prefix_cols);
        let Some(line) = self.input.lines.get(rm.raw_row) else {
            return;
        };
        let chars: Vec<char> = line.chars().collect();
        let seg_start = rm.seg_start.min(chars.len());
        let seg_end = rm.seg_end.min(chars.len());
        let mut acc_w = 0usize;
        let mut new_col = seg_end;
        for (idx, &ch) in chars[seg_start..seg_end].iter().enumerate() {
            let w = if ch == '\t' {
                4
            } else {
                ch.width().unwrap_or(1).max(1)
            };
            if target_col < acc_w + w {
                new_col = seg_start + idx;
                break;
            }
            acc_w += w;
        }
        self.input.cursor_row = rm.raw_row;
        self.input.cursor_col = new_col;
    }

    pub(in crate::app) fn extract_current_mouse_selection(&self, sel: TextSelection) -> String {
        match sel.target {
            SelectionTarget::Feed => extract_selected_text(
                &self.viewport.feed_rows,
                self.viewport.feed_rect,
                sel.start,
                sel.end,
            ),
            SelectionTarget::Input => extract_selected_text(
                &self.viewport.input_rows,
                self.viewport.input_rect,
                sel.start,
                sel.end,
            ),
        }
    }
}
pub(in crate::app) fn extract_selected_text(
    rows: &[SelectableRow],
    rect: Rect,
    start: (u16, u16),
    end: (u16, u16),
) -> String {
    if rows.is_empty() || rect.height == 0 || rect.width == 0 {
        return String::new();
    }
    let ((sy, sx), (ey, ex)) = if (start.1, start.0) <= (end.1, end.0) {
        ((start.1, start.0), (end.1, end.0))
    } else {
        ((end.1, end.0), (start.1, start.0))
    };

    let top = rect.y;
    let bot = rect.y + rect.height.saturating_sub(1);
    if ey < top || sy > bot {
        return String::new();
    }

    let y0 = sy.max(top);
    let y1 = ey.min(bot);
    let mut result = String::new();

    for y in y0..=y1 {
        let row_idx = (y - rect.y) as usize;
        let Some(row) = rows.get(row_idx) else {
            if y > y0 {
                result.push('\n');
            }
            continue;
        };

        let raw_c0 = if y == sy {
            sx.saturating_sub(rect.x) as usize
        } else {
            0
        };
        let c1_incl = if y == ey {
            if ex < rect.x {
                if y > y0 && row.join_prev == RowWrapJoin::Newline {
                    result.push('\n');
                }
                continue;
            }
            (ex - rect.x) as usize
        } else {
            usize::MAX
        };

        let c0 = if y == y0 {
            if raw_c0 < row.lead_skip_cols && c1_incl >= row.lead_skip_cols {
                row.lead_skip_cols
            } else {
                raw_c0
            }
        } else {
            match row.join_prev {
                RowWrapJoin::Newline => row.lead_skip_cols,
                RowWrapJoin::SoftSpace | RowWrapJoin::SoftDirect => row.cont_prefix_cols,
            }
        };

        let piece = if c0 > c1_incl {
            String::new()
        } else {
            let mut out = String::new();
            let mut col = 0usize;
            for ch in row.text.chars() {
                let w = ch.width().unwrap_or(1).max(1);
                let ch_end = col + w - 1;
                if ch_end >= c0 && col <= c1_incl {
                    out.push(ch);
                }
                col += w;
                if col > c1_incl {
                    break;
                }
            }
            out.trim_end().to_string()
        };

        if y == y0 {
            result.push_str(&piece);
        } else {
            match row.join_prev {
                RowWrapJoin::Newline => {
                    result.push('\n');
                    result.push_str(&piece);
                }
                RowWrapJoin::SoftSpace => {
                    if !result.is_empty()
                        && !piece.is_empty()
                        && !result.ends_with(char::is_whitespace)
                        && !piece.starts_with(char::is_whitespace)
                    {
                        result.push(' ');
                    }
                    result.push_str(&piece);
                }
                RowWrapJoin::SoftDirect => {
                    result.push_str(&piece);
                }
            }
        }
    }

    result
}
