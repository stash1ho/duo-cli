use crate::ui::markdown::RowWrapJoin;
use unicode_width::UnicodeWidthChar;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::ui) struct InputVisualLine {
    pub(in crate::ui) has_lead_prefix: bool,
    pub(in crate::ui) indent_cols: usize,
    pub(in crate::ui) text: String,
    pub(in crate::ui) raw_row: usize,
    pub(in crate::ui) seg_start: usize,
    pub(in crate::ui) seg_end: usize,
    pub(in crate::ui) join_prev: RowWrapJoin,
}

pub(in crate::ui) struct InputLayout {
    pub(in crate::ui) lines: Vec<InputVisualLine>,
    pub(in crate::ui) cursor_row: usize,
    pub(in crate::ui) cursor_col: usize,
}

pub(in crate::ui) fn char_display_width(c: char) -> usize {
    if c == '\t' {
        4
    } else {
        c.width().unwrap_or(1)
    }
}

pub(in crate::ui) fn layout_input_lines(
    raw_lines: &[String],
    inner_width: usize,
    _bash_mode: bool,
    cur_row: usize,
    cur_col: usize,
    indent_cont: bool,
) -> InputLayout {
    let w = inner_width.max(4);
    let mut out_lines: Vec<InputVisualLine> = Vec::new();
    let mut vis_cur_row = 0usize;
    let mut vis_cur_col = 2usize;

    for (row_idx, line) in raw_lines.iter().enumerate() {
        let mut is_first_seg = true;
        let chars: Vec<char> = line.chars().collect();
        let mut seg_start = 0usize;

        loop {
            let has_lead_prefix = row_idx == 0 && is_first_seg;
            let indent_cols = if has_lead_prefix || indent_cont { 2 } else { 0 };
            let cap_w = w.saturating_sub(indent_cols).max(2);

            let mut raw_end = seg_start;
            let mut raw_w = 0usize;
            while raw_end < chars.len() {
                let cw = char_display_width(chars[raw_end]);
                if raw_w + cw > cap_w && raw_end > seg_start {
                    break;
                }
                raw_w += cw;
                raw_end += 1;
            }

            let seg_end = if raw_end < chars.len() {
                if chars[raw_end].is_whitespace() && !chars[raw_end - 1].is_whitespace() {
                    // Word filled cap_w right up to a separator space: absorb the single space
                    // so the next visual line starts flush-left at the next word.
                    raw_end + 1
                } else if let Some(ws_idx) =
                    (seg_start..raw_end).rfind(|&i| chars[i].is_whitespace())
                {
                    if chars[seg_start..ws_idx].iter().any(|c| !c.is_whitespace()) {
                        ws_idx + 1
                    } else {
                        raw_end
                    }
                } else {
                    raw_end
                }
            } else {
                raw_end
            };

            let used_w: usize = chars[seg_start..seg_end]
                .iter()
                .copied()
                .map(char_display_width)
                .sum();

            let vis_idx = out_lines.len();
            let mut seg_str = String::new();
            let mut disp_end = seg_end;
            if used_w > cap_w && disp_end > seg_start && chars[disp_end - 1].is_whitespace() {
                disp_end -= 1;
            }
            for &ch in &chars[seg_start..disp_end] {
                if ch == '\t' {
                    seg_str.push_str("    ");
                } else {
                    seg_str.push(ch);
                }
            }
            let join_prev = if is_first_seg {
                RowWrapJoin::Newline
            } else if seg_start > 0 && chars[seg_start - 1].is_whitespace() {
                RowWrapJoin::SoftSpace
            } else {
                RowWrapJoin::SoftDirect
            };
            out_lines.push(InputVisualLine {
                has_lead_prefix,
                indent_cols,
                text: seg_str,
                raw_row: row_idx,
                seg_start,
                seg_end: disp_end,
                join_prev,
            });

            if row_idx == cur_row {
                let at_end = seg_end == chars.len();
                if cur_col >= seg_start && (cur_col < seg_end || (at_end && cur_col == seg_end)) {
                    if at_end && cur_col == seg_end && indent_cols + used_w >= w {
                        let next_indent = if indent_cont { 2 } else { 0 };
                        out_lines.push(InputVisualLine {
                            has_lead_prefix: false,
                            indent_cols: next_indent,
                            text: String::new(),
                            raw_row: row_idx,
                            seg_start: seg_end,
                            seg_end,
                            join_prev: if seg_end > 0 && chars[seg_end - 1].is_whitespace() {
                                RowWrapJoin::SoftSpace
                            } else {
                                RowWrapJoin::SoftDirect
                            },
                        });
                        vis_cur_row = out_lines.len() - 1;
                        vis_cur_col = next_indent;
                    } else {
                        let cols_before: usize = chars[seg_start..cur_col]
                            .iter()
                            .copied()
                            .map(char_display_width)
                            .sum();
                        vis_cur_row = vis_idx;
                        vis_cur_col = indent_cols + cols_before;
                    }
                }
            }

            is_first_seg = false;
            if seg_end >= chars.len() {
                break;
            }
            seg_start = seg_end;
        }
    }

    if out_lines.is_empty() {
        out_lines.push(InputVisualLine {
            has_lead_prefix: true,
            indent_cols: 2,
            text: String::new(),
            raw_row: 0,
            seg_start: 0,
            seg_end: 0,
            join_prev: RowWrapJoin::Newline,
        });
        vis_cur_col = 2;
    }

    InputLayout {
        lines: out_lines,
        cursor_row: vis_cur_row,
        cursor_col: vis_cur_col,
    }
}
