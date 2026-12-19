use crate::theme::{InputBoxStyle, ThemePreset};
use crate::types::truncate_chars;
use crate::ui::input::{char_display_width, InputLayout, InputVisualLine};
use crate::ui::markdown::SelectableRow;
use crate::ui::selection::highlight_mouse_rect_selection;
use crate::ui::view::{InputRowMap, UiView};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};
use ratatui::Frame;

#[derive(Default)]
pub(in crate::ui) struct InputRenderResult {
    pub(in crate::ui) cursor_pos: Option<(u16, u16)>,
    pub(in crate::ui) inner_rect: Rect,
    pub(in crate::ui) rows: Vec<SelectableRow>,
    pub(in crate::ui) row_map: Vec<InputRowMap>,
}

pub(in crate::ui) fn render_input_box(
    f: &mut Frame,
    area: Rect,
    view: &UiView<'_>,
    layout: &InputLayout,
    border_type: BorderType,
) -> InputRenderResult {
    let t = view.theme;
    let surface_bg = match t.input_style {
        InputBoxStyle::Surface | InputBoxStyle::Boxed => t.c(&t.surface),
        InputBoxStyle::Dividers => t.c(&t.bg),
    };

    if area.width < 4 || area.height == 0 {
        return InputRenderResult::default();
    }

    let inner = match t.input_style {
        InputBoxStyle::Surface => {
            f.render_widget(
                Block::default().style(Style::default().bg(surface_bg)),
                area,
            );
            let (top_pad, bot_pad) = if area.height >= 3 {
                (1u16, 1u16)
            } else {
                (0, 0)
            };
            Rect::new(
                area.x.saturating_add(1),
                area.y.saturating_add(top_pad),
                area.width.saturating_sub(2),
                area.height.saturating_sub(top_pad + bot_pad).max(1),
            )
        }
        InputBoxStyle::Dividers => {
            let block = if area.height >= 3 {
                Block::default()
                    .borders(Borders::TOP | Borders::BOTTOM)
                    .border_style(Style::default().fg(t.c(&t.border)))
                    .style(Style::default().bg(surface_bg))
            } else {
                Block::default().style(Style::default().bg(surface_bg))
            };
            let b_inner = block.inner(area);
            f.render_widget(block, area);
            Rect::new(
                area.x.saturating_add(1),
                b_inner.y,
                area.width.saturating_sub(2),
                b_inner.height.max(1),
            )
        }
        InputBoxStyle::Boxed => {
            let block = if area.height >= 3 {
                Block::default()
                    .borders(Borders::ALL)
                    .border_type(border_type)
                    .border_style(Style::default().fg(t.c(&t.border_active)))
                    .style(Style::default().bg(surface_bg))
            } else {
                Block::default().style(Style::default().bg(surface_bg))
            };
            let b_inner = block.inner(area);
            f.render_widget(block, area);
            Rect::new(
                b_inner.x.max(area.x.saturating_add(1)),
                b_inner.y,
                area.width.saturating_sub(2),
                b_inner.height.max(1),
            )
        }
    };

    let visible_rows = inner.height.max(1) as usize;
    let start_row = layout
        .cursor_row
        .saturating_sub(visible_rows.saturating_sub(1));

    let (lead_sym, lead_color) = if view.bash_mode {
        ("$ ", t.c(&t.warn_color))
    } else if t.preset == ThemePreset::Agy || t.input_style == InputBoxStyle::Dividers {
        ("> ", t.c(&t.user_color))
    } else {
        ("› ", t.c(&t.muted))
    };
    let lead_span = Span::styled(
        lead_sym,
        Style::default()
            .fg(lead_color)
            .bg(surface_bg)
            .add_modifier(Modifier::BOLD),
    );

    let placeholder = if view.bash_mode {
        "команда bash... (Enter — выполнить, Esc или Backspace — выход)"
    } else {
        "Напиши запрос, ! bash или /команду..."
    };

    let is_empty_input = view.input_lines.len() == 1 && view.input_lines[0].is_empty();
    let visible_slice: Vec<&InputVisualLine> = layout
        .lines
        .iter()
        .skip(start_row)
        .take(visible_rows)
        .collect();

    let mut rows: Vec<SelectableRow> = Vec::with_capacity(visible_slice.len());
    let mut row_map: Vec<InputRowMap> = Vec::with_capacity(visible_slice.len());

    let display_lines: Vec<Line<'static>> = if is_empty_input {
        vec![Line::from(vec![
            lead_span,
            Span::styled(
                truncate_chars(placeholder, inner.width.saturating_sub(2) as usize),
                Style::default().fg(t.c(&t.muted)).bg(surface_bg),
            ),
        ])]
    } else {
        visible_slice
            .iter()
            .map(|vl| {
                let prefix_str = if vl.has_lead_prefix {
                    lead_sym
                } else if vl.indent_cols > 0 {
                    "  "
                } else {
                    ""
                };
                rows.push(SelectableRow {
                    text: format!("{prefix_str}{}", vl.text),
                    join_prev: vl.join_prev,
                    cont_prefix_cols: vl.indent_cols,
                    lead_skip_cols: vl.indent_cols,
                });
                row_map.push(InputRowMap {
                    raw_row: vl.raw_row,
                    seg_start: vl.seg_start,
                    seg_end: vl.seg_end,
                    prefix_cols: vl.indent_cols,
                });
                if vl.has_lead_prefix {
                    Line::from(vec![
                        lead_span.clone(),
                        Span::styled(
                            vl.text.clone(),
                            Style::default().fg(t.c(&t.text)).bg(surface_bg),
                        ),
                    ])
                } else if vl.indent_cols > 0 {
                    Line::from(vec![
                        Span::styled("  ", Style::default().bg(surface_bg)),
                        Span::styled(
                            vl.text.clone(),
                            Style::default().fg(t.c(&t.text)).bg(surface_bg),
                        ),
                    ])
                } else {
                    Line::from(Span::styled(
                        vl.text.clone(),
                        Style::default().fg(t.c(&t.text)).bg(surface_bg),
                    ))
                }
            })
            .collect()
    };

    f.render_widget(Paragraph::new(display_lines), inner);

    // Highlight active prompt selection (mouse or Shift+arrows / Alt+A).
    if !is_empty_input
        && !view.chat_list.open
        && !view.model_picker.open
        && !view.usage_modal.open
        && !view.theme_picker.open
        && !view.settings_modal.open
        && !view.diff_modal.open
        && !view.keys_modal.open
    {
        let sel_bg = t.c(&t.selection_bg);
        if let Some(((r0, c0), (r1, c1))) = view.input_key_selection {
            let buf = f.buffer_mut();
            for (vis_idx, vl) in visible_slice.iter().enumerate() {
                if vl.raw_row < r0 || vl.raw_row > r1 {
                    continue;
                }
                let raw_line = view
                    .input_lines
                    .get(vl.raw_row)
                    .map(String::as_str)
                    .unwrap_or("");
                let raw_chars: Vec<char> = raw_line.chars().collect();
                let seg_end = vl.seg_end.min(raw_chars.len());
                let seg_start = vl.seg_start.min(seg_end);
                let sel_start = if vl.raw_row == r0 { c0 } else { 0 };
                let sel_end = if vl.raw_row == r1 {
                    c1
                } else {
                    raw_chars.len()
                };
                let a = sel_start.max(seg_start).min(seg_end);
                let b = sel_end.max(seg_start).min(seg_end);
                let col_a: usize = raw_chars[seg_start..a]
                    .iter()
                    .copied()
                    .map(char_display_width)
                    .sum();
                let col_b: usize = raw_chars[seg_start..b]
                    .iter()
                    .copied()
                    .map(char_display_width)
                    .sum();
                let y = inner.y + vis_idx as u16;
                if a < b {
                    let x0 = (inner.x + (vl.indent_cols + col_a) as u16)
                        .min(inner.x + inner.width.saturating_sub(1));
                    let x1 = (inner.x + (vl.indent_cols + col_b) as u16).min(inner.x + inner.width);
                    for x in x0..x1 {
                        if let Some(cell) = buf.cell_mut((x, y)) {
                            cell.set_style(cell.style().bg(sel_bg));
                        }
                    }
                } else if vl.raw_row < r1 && seg_start == seg_end {
                    let x0 = (inner.x + vl.indent_cols as u16)
                        .min(inner.x + inner.width.saturating_sub(1));
                    if let Some(cell) = buf.cell_mut((x0, y)) {
                        cell.set_style(cell.style().bg(sel_bg));
                    }
                }
            }
        }
        if let Some((ma, mb)) = view.input_mouse_selection {
            highlight_mouse_rect_selection(f.buffer_mut(), inner, ma, mb, sel_bg);
        }
    }

    let cursor_pos = if !view.chat_list.open
        && !view.model_picker.open
        && !view.usage_modal.open
        && !view.theme_picker.open
        && !view.settings_modal.open
        && !view.diff_modal.open
        && !view.keys_modal.open
    {
        let x_off = layout.cursor_col as u16;
        let y_off = layout.cursor_row.saturating_sub(start_row) as u16;
        let cx = (inner.x + x_off).min(inner.x + inner.width.saturating_sub(1));
        let cy = (inner.y + y_off).min(inner.y + inner.height.saturating_sub(1));
        f.set_cursor_position((cx, cy));
        Some((cx, cy))
    } else {
        None
    };

    InputRenderResult {
        cursor_pos,
        inner_rect: inner,
        rows,
        row_map,
    }
}
