use crate::theme::{InlineCodeStyle, TableStyle, Theme, ThemePreset};
use crate::ui::markdown::inline::parse_inline_segments;
use crate::ui::markdown::types::{InlineSeg, InlineStyles, LineWrapMeta, LinkSpan};
use crate::ui::markdown::wrapping::wrap_segments_into_lines;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

pub(super) fn is_table_line(line: &str) -> bool {
    let t = line.trim();
    t.contains('|') && (t.starts_with('|') || t.matches('|').count() >= 2)
}

fn is_table_separator(line: &str) -> bool {
    let cells = split_table_cells(line);
    !cells.is_empty()
        && cells.iter().all(|cell| {
            let c = cell.trim();
            !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':')) && c.contains('-')
        })
}

pub(super) fn is_table_start(lines: &[&str], idx: usize) -> bool {
    idx + 1 < lines.len() && is_table_line(lines[idx]) && is_table_separator(lines[idx + 1])
}

fn split_table_cells(line: &str) -> Vec<String> {
    let mut trimmed = line.trim();
    if let Some(stripped) = trimmed.strip_prefix('|') {
        trimmed = stripped;
    }
    if trimmed.ends_with('|') && !trimmed.ends_with("\\|") {
        trimmed = &trimmed[..trimmed.len() - 1];
    }

    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut escaped = false;
    for ch in trimmed.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '|' {
            cells.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    if escaped {
        cur.push('\\');
    }
    cells.push(cur.trim().to_string());
    cells
}

fn table_rule_line(left: char, mid: char, right: char, col_widths: &[usize]) -> String {
    let mut rule = String::from(left);
    for (c, &w) in col_widths.iter().enumerate() {
        rule.push_str(&"─".repeat(w + 2));
        rule.push(if c + 1 == col_widths.len() {
            right
        } else {
            mid
        });
    }
    rule
}

pub(super) fn render_table(
    table_lines: &[&str],
    max_width: usize,
    theme: &Theme,
    out: &mut Vec<Line<'static>>,
    meta_out: &mut Vec<LineWrapMeta>,
    links_out: &mut Vec<LinkSpan>,
    next_link_id: &mut usize,
) {
    let rows: Vec<Vec<String>> = table_lines.iter().map(|l| split_table_cells(l)).collect();
    let cols = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    if cols == 0 {
        return;
    }

    let text_style = Style::default().fg(theme.c(&theme.text));
    let header_color = if theme.preset == ThemePreset::Agy {
        theme.c(&theme.text)
    } else {
        theme.c(&theme.accent)
    };
    let header_style = Style::default()
        .fg(header_color)
        .add_modifier(Modifier::BOLD);
    let link_style = Style::default()
        .fg(theme.c(&theme.accent))
        .add_modifier(Modifier::UNDERLINED);
    let muted_style = Style::default().fg(theme.c(&theme.muted));
    let code_style = Style::default()
        .fg(theme.c(&theme.code_fg))
        .bg(theme.c(&theme.code_bg));

    let make_styles = |base: Style| InlineStyles {
        base,
        code: match theme.inline_code_style {
            InlineCodeStyle::Pill => code_style,
            InlineCodeStyle::Plain => Style::default().fg(theme.c(&theme.code_fg)),
        },
        pad_code: theme.inline_code_style == InlineCodeStyle::Pill,
        bold: header_style,
        strike: muted_style.add_modifier(Modifier::CROSSED_OUT),
        link: link_style,
    };

    let mut parsed_rows: Vec<Option<Vec<Vec<InlineSeg>>>> = Vec::with_capacity(rows.len());
    let mut col_widths = vec![1usize; cols];

    for (row_idx, row) in rows.iter().enumerate() {
        if row_idx == 1 && is_table_separator(table_lines[row_idx]) {
            parsed_rows.push(None);
            continue;
        }
        let base = if row_idx == 0 {
            header_style
        } else {
            text_style
        };
        let styles = make_styles(base);
        let mut parsed_cells = Vec::with_capacity(cols);
        for (c, width) in col_widths.iter_mut().enumerate() {
            let raw_cell = row.get(c).map(String::as_str).unwrap_or("");
            let segs = parse_inline_segments(raw_cell, styles, next_link_id);
            let cell_w: usize = segs.iter().map(|s| s.text.width()).sum();
            *width = (*width).max(cell_w);
            parsed_cells.push(segs);
        }
        parsed_rows.push(Some(parsed_cells));
    }

    let boxed = theme.table_style == TableStyle::Boxed;
    // Shrink widest columns cleanly until the table fits available width.
    let chrome = if boxed {
        cols * 3 + 1
    } else {
        cols.saturating_sub(1) * 2
    };
    let avail = max_width.saturating_sub(chrome).max(cols);
    let mut total_col_w: usize = col_widths.iter().sum();
    while total_col_w > avail {
        if let Some((max_idx, &max_w)) = col_widths.iter().enumerate().max_by_key(|(_, w)| *w) {
            if max_w <= 1 {
                break;
            }
            col_widths[max_idx] -= 1;
            total_col_w -= 1;
        } else {
            break;
        }
    }

    let border_style = Style::default().fg(theme.c(&theme.code_border));
    if boxed {
        out.push(Line::from(Span::styled(
            table_rule_line('┌', '┬', '┐', &col_widths),
            border_style,
        )));
        meta_out.push(LineWrapMeta::default());
    }

    for maybe_row in parsed_rows {
        let Some(parsed_cells) = maybe_row else {
            let sep = if boxed {
                table_rule_line('├', '┼', '┤', &col_widths)
            } else {
                let total_sep_w = col_widths.iter().sum::<usize>() + cols.saturating_sub(1) * 2;
                "─".repeat(total_sep_w)
            };
            out.push(Line::from(Span::styled(sep, border_style)));
            meta_out.push(LineWrapMeta::default());
            continue;
        };

        let mut wrapped_cells: Vec<(Vec<Line<'static>>, Vec<LinkSpan>)> = Vec::with_capacity(cols);
        let mut row_h = 1usize;
        for (c, cell_segs) in parsed_cells.into_iter().enumerate() {
            let mut cell_lines = Vec::new();
            let mut cell_links = Vec::new();
            let mut cell_joins = Vec::new();
            wrap_segments_into_lines(
                cell_segs,
                col_widths[c],
                0,
                0,
                &mut cell_lines,
                &mut cell_links,
                &mut cell_joins,
            );
            if cell_lines.is_empty() {
                cell_lines.push(Line::from(""));
            }
            row_h = row_h.max(cell_lines.len());
            wrapped_cells.push((cell_lines, cell_links));
        }

        for sub_idx in 0..row_h {
            let abs_line_idx = out.len();
            let mut line_spans = Vec::new();
            let mut cursor_col = 0usize;
            if boxed {
                line_spans.push(Span::styled("│", border_style));
                cursor_col = 1;
            }
            for (c, &col_w) in col_widths.iter().enumerate() {
                if boxed {
                    line_spans.push(Span::raw(" "));
                    cursor_col += 1;
                } else if c > 0 {
                    line_spans.push(Span::raw("  "));
                    cursor_col += 2;
                }

                let cell_start_col = cursor_col;
                let mut used_w = 0usize;
                if let Some(cell_line) = wrapped_cells[c].0.get(sub_idx) {
                    for s in &cell_line.spans {
                        used_w += s.content.width();
                        line_spans.push(s.clone());
                    }
                }
                for l in &wrapped_cells[c].1 {
                    if l.line_idx == sub_idx {
                        links_out.push(LinkSpan {
                            line_idx: abs_line_idx,
                            start_col: cell_start_col + l.start_col,
                            end_col: cell_start_col + l.end_col,
                            url: l.url.clone(),
                            link_id: l.link_id,
                        });
                    }
                }

                if boxed {
                    let pad = col_w.saturating_sub(used_w) + 1;
                    line_spans.push(Span::raw(" ".repeat(pad)));
                    line_spans.push(Span::styled("│", border_style));
                    cursor_col += used_w + pad + 1;
                } else {
                    let pad = col_w.saturating_sub(used_w);
                    if pad > 0 {
                        line_spans.push(Span::raw(" ".repeat(pad)));
                    }
                    cursor_col += used_w + pad;
                }
            }
            out.push(Line::from(line_spans));
            meta_out.push(LineWrapMeta::default());
        }
    }

    if boxed {
        out.push(Line::from(Span::styled(
            table_rule_line('└', '┴', '┘', &col_widths),
            border_style,
        )));
        meta_out.push(LineWrapMeta::default());
    }
}
