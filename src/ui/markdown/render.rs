use super::*;
#[cfg(test)]
pub fn render_markdown(input: &str, max_width: usize, theme: &Theme) -> Vec<Line<'static>> {
    render_markdown_rich(input, max_width, theme).lines
}

struct PendingCodeBlock {
    marker: String,
    header_line: usize,
    copy_btn_start: usize,
    copy_btn_end: usize,
    raw_lines: Vec<String>,
}

fn finalize_code_block(
    pending: PendingCodeBlock,
    lines: &mut Vec<Line<'static>>,
    line_meta: &mut Vec<LineWrapMeta>,
    code_blocks: &mut Vec<CodeBlockSpan>,
    code_block_style: CodeBlockStyle,
    code_border_style: Style,
) {
    if code_block_style == CodeBlockStyle::Boxed {
        lines.push(Line::from(Span::styled("└────", code_border_style)));
        line_meta.push(LineWrapMeta::default());
    }
    let end_line = lines.len().saturating_sub(1);
    code_blocks.push(CodeBlockSpan {
        start_line: pending.header_line,
        end_line,
        header_line: pending.header_line,
        copy_btn_start: pending.copy_btn_start,
        copy_btn_end: pending.copy_btn_end,
        code: pending.raw_lines.join("\n"),
    });
}

/// Render Markdown text with clickable `LinkSpan`, copyable `CodeBlockSpan`, and wrap metadata.
pub fn render_markdown_rich(input: &str, max_width: usize, theme: &Theme) -> RenderedMarkdown {
    let cleaned = sanitize_agent_output(input);
    let width = max_width.max(12);
    let is_agy = theme.preset == ThemePreset::Agy;
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut line_meta: Vec<LineWrapMeta> = Vec::new();
    let mut links: Vec<LinkSpan> = Vec::new();
    let mut code_blocks: Vec<CodeBlockSpan> = Vec::new();
    let mut next_link_id = 1usize;
    let mut active_fence: Option<PendingCodeBlock> = None;
    let mut active_alert: Option<(&'static str, Color)> = None;

    let text_style = Style::default().fg(theme.c(&theme.text));
    let muted_style = Style::default().fg(theme.c(&theme.muted));
    let accent_style = Style::default()
        .fg(theme.c(&theme.accent))
        .add_modifier(Modifier::BOLD);
    let agy_bold_style = Style::default()
        .fg(theme.c(&theme.text))
        .add_modifier(Modifier::BOLD);
    let bold_style = if is_agy { agy_bold_style } else { accent_style };
    let list_marker_style = if is_agy { text_style } else { muted_style };
    let link_style = Style::default()
        .fg(theme.c(&theme.accent))
        .add_modifier(Modifier::UNDERLINED);
    let inline_code_style = match theme.inline_code_style {
        InlineCodeStyle::Pill => Style::default()
            .fg(theme.c(&theme.code_fg))
            .bg(theme.c(&theme.code_bg)),
        InlineCodeStyle::Plain => Style::default().fg(theme.c(&theme.code_fg)),
    };
    let block_code_style = Style::default()
        .fg(theme.c(&theme.code_fg))
        .bg(theme.c(&theme.code_bg));
    let minimal_code_fg = if is_agy {
        theme.c(&theme.text)
    } else {
        theme.c(&theme.code_fg)
    };
    let code_border_style = Style::default().fg(theme.c(&theme.code_border));

    let inline_styles = InlineStyles {
        base: text_style,
        code: inline_code_style,
        pad_code: theme.inline_code_style == InlineCodeStyle::Pill,
        bold: bold_style,
        strike: muted_style.add_modifier(Modifier::CROSSED_OUT),
        link: link_style,
    };

    let raw_lines: Vec<&str> = cleaned.lines().collect();
    let mut idx = 0usize;

    while idx < raw_lines.len() {
        let raw_line = raw_lines[idx];
        let trimmed = raw_line.trim_start();

        if let Some(mut pending) = active_fence.take() {
            if crate::sanitize::closes_fence(trimmed, &pending.marker) {
                finalize_code_block(
                    pending,
                    &mut lines,
                    &mut line_meta,
                    &mut code_blocks,
                    theme.code_block_style,
                    code_border_style,
                );
            } else {
                pending.raw_lines.push(raw_line.to_string());
                let code_w = match theme.code_block_style {
                    CodeBlockStyle::Filled => width.max(8),
                    CodeBlockStyle::Boxed | CodeBlockStyle::Minimal => {
                        width.saturating_sub(3).max(8)
                    }
                };
                let cont_prefix_cols = if theme.code_block_style == CodeBlockStyle::Filled {
                    0
                } else {
                    2
                };
                for (j, (w, join)) in wrap_plain_with_joins(raw_line, code_w)
                    .into_iter()
                    .enumerate()
                {
                    let pad = code_w.saturating_sub(w.width());
                    let padded = if pad > 0 {
                        format!("{w}{}", " ".repeat(pad))
                    } else {
                        w
                    };
                    match theme.code_block_style {
                        CodeBlockStyle::Boxed => {
                            lines.push(Line::from(vec![
                                Span::styled("│ ", code_border_style),
                                Span::styled(padded, block_code_style),
                            ]));
                        }
                        CodeBlockStyle::Minimal => {
                            lines.push(Line::from(vec![
                                Span::styled("│ ", code_border_style),
                                Span::styled(
                                    w_trim_or_raw(&padded),
                                    Style::default().fg(minimal_code_fg),
                                ),
                            ]));
                        }
                        CodeBlockStyle::Filled => {
                            lines.push(Line::from(Span::styled(padded, block_code_style)));
                        }
                    }
                    line_meta.push(if j == 0 {
                        LineWrapMeta::default()
                    } else {
                        LineWrapMeta {
                            join_prev: join,
                            cont_prefix_cols,
                            lead_skip_cols: 0,
                        }
                    });
                }
                active_fence = Some(pending);
            }
            idx += 1;
            continue;
        }

        if let Some((marker, code_lang)) = crate::sanitize::code_fence(trimmed) {
            active_alert = None;
            let lang_disp = if code_lang.is_empty() {
                "code"
            } else {
                code_lang
            };
            let header_line = lines.len();
            let btn_label = "[Копировать]";
            let prefix = match theme.code_block_style {
                CodeBlockStyle::Boxed => format!("┌─ {lang_disp} ── "),
                CodeBlockStyle::Minimal | CodeBlockStyle::Filled => format!("  {lang_disp}  "),
            };
            let copy_btn_start = prefix.width();
            let copy_btn_end = copy_btn_start + btn_label.width();
            let hdr_spans = match theme.code_block_style {
                CodeBlockStyle::Boxed => vec![
                    Span::styled(prefix, code_border_style),
                    Span::styled(btn_label, muted_style),
                ],
                CodeBlockStyle::Minimal => vec![
                    Span::styled(prefix, muted_style),
                    Span::styled(btn_label, muted_style),
                ],
                CodeBlockStyle::Filled => {
                    let fill_pad = width.saturating_sub(copy_btn_end);
                    vec![
                        Span::styled(prefix, block_code_style.fg(theme.c(&theme.muted))),
                        Span::styled(btn_label, block_code_style.fg(theme.c(&theme.muted))),
                        Span::styled(" ".repeat(fill_pad), block_code_style),
                    ]
                }
            };
            lines.push(Line::from(hdr_spans));
            line_meta.push(LineWrapMeta::default());
            active_fence = Some(PendingCodeBlock {
                marker: marker.to_string(),
                header_line,
                copy_btn_start,
                copy_btn_end,
                raw_lines: Vec::new(),
            });
            idx += 1;
            continue;
        }

        if trimmed.is_empty() {
            active_alert = None;
            lines.push(Line::from(""));
            line_meta.push(LineWrapMeta::default());
            idx += 1;
            continue;
        }

        // GitHub alerts & blockquotes
        if let Some(q_raw) = trimmed.strip_prefix('>') {
            let q = q_raw.strip_prefix(' ').unwrap_or(q_raw).trim_end();
            if let Some((label, color, rest_title)) = parse_alert_header(q, theme) {
                active_alert = Some((label, color));
                let badge_style = Style::default().fg(color).add_modifier(Modifier::BOLD);
                let lead = format!("┃ {label}");
                if rest_title.is_empty() {
                    lines.push(Line::from(Span::styled(lead, badge_style)));
                    line_meta.push(LineWrapMeta::default());
                } else {
                    let sep_w = format!("{lead} — ").width();
                    let segs = parse_inline_segments(rest_title, inline_styles, &mut next_link_id);
                    let mut wrapped_title = Vec::new();
                    let mut joins = Vec::new();
                    let base_idx = lines.len();
                    wrap_segments_into_lines(
                        segs,
                        width.saturating_sub(sep_w).max(8),
                        base_idx,
                        sep_w,
                        &mut wrapped_title,
                        &mut links,
                        &mut joins,
                    );
                    let cont_pad = " ".repeat(sep_w.saturating_sub(2));
                    let cont_border = Style::default().fg(color);
                    for (t_i, tline) in wrapped_title.into_iter().enumerate() {
                        if t_i == 0 {
                            let mut row = vec![
                                Span::styled(lead.clone(), badge_style),
                                Span::styled(" — ", text_style),
                            ];
                            row.extend(tline.spans);
                            lines.push(Line::from(row));
                            line_meta.push(LineWrapMeta::default());
                        } else {
                            let mut row =
                                vec![Span::styled("┃ ", cont_border), Span::raw(cont_pad.clone())];
                            row.extend(tline.spans);
                            lines.push(Line::from(row));
                            line_meta.push(LineWrapMeta {
                                join_prev: joins[t_i],
                                cont_prefix_cols: sep_w,
                                lead_skip_cols: 0,
                            });
                        }
                    }
                }
                idx += 1;
                continue;
            }

            let border_style = if let Some((_, color)) = active_alert {
                Style::default().fg(color)
            } else {
                muted_style
            };
            let quote_inline = InlineStyles {
                base: if active_alert.is_some() {
                    text_style
                } else {
                    muted_style.add_modifier(Modifier::ITALIC)
                },
                ..inline_styles
            };
            let segs = parse_inline_segments(q, quote_inline, &mut next_link_id);
            let mut wrapped_quote = Vec::new();
            let mut joins = Vec::new();
            let base_idx = lines.len();
            wrap_segments_into_lines(
                segs,
                width.saturating_sub(2),
                base_idx,
                2,
                &mut wrapped_quote,
                &mut links,
                &mut joins,
            );
            for (i, line) in wrapped_quote.into_iter().enumerate() {
                let mut row = vec![Span::styled("┃ ", border_style)];
                row.extend(line.spans);
                lines.push(Line::from(row));
                line_meta.push(if i == 0 {
                    LineWrapMeta::default()
                } else {
                    LineWrapMeta {
                        join_prev: joins[i],
                        cont_prefix_cols: 2,
                        lead_skip_cols: 0,
                    }
                });
            }
            idx += 1;
            continue;
        }
        active_alert = None;

        // Horizontal rules
        if is_horizontal_rule(trimmed) {
            let rule_len = if is_agy { width.min(8) } else { width.min(48) };
            let rule = "─".repeat(rule_len);
            lines.push(Line::from(Span::styled(rule, muted_style)));
            line_meta.push(LineWrapMeta::default());
            idx += 1;
            continue;
        }

        // Markdown tables
        if is_table_start(&raw_lines, idx) {
            let mut end = idx + 1;
            while end < raw_lines.len() && is_table_line(raw_lines[end]) {
                end += 1;
            }
            render_table(
                &raw_lines[idx..end],
                width,
                theme,
                &mut lines,
                &mut line_meta,
                &mut links,
                &mut next_link_id,
            );
            idx = end;
            continue;
        }

        // Headings (# .. ######) with inline formatting preserved
        if let Some(h) = parse_heading(trimmed) {
            let heading_styles = InlineStyles {
                base: bold_style,
                ..inline_styles
            };
            let segs = parse_inline_segments(h, heading_styles, &mut next_link_id);
            let mut wrapped = Vec::new();
            let mut joins = Vec::new();
            let base_idx = lines.len();
            wrap_segments_into_lines(
                segs,
                width,
                base_idx,
                0,
                &mut wrapped,
                &mut links,
                &mut joins,
            );
            for (line, join) in wrapped.into_iter().zip(joins) {
                lines.push(line);
                line_meta.push(LineWrapMeta {
                    join_prev: join,
                    cont_prefix_cols: 0,
                    lead_skip_cols: 0,
                });
            }
            idx += 1;
            continue;
        }

        // Ordered / unordered lists with hanging indents
        if let Some((raw_indent, marker, body)) = parse_list_prefix(raw_line) {
            let indent_cols = raw_indent.min(width / 3);
            let hang = indent_cols + marker.width();
            let segs = parse_inline_segments(body, inline_styles, &mut next_link_id);
            let mut wrapped = Vec::new();
            let mut joins = Vec::new();
            let base_idx = lines.len();
            wrap_segments_into_lines(
                segs,
                width.saturating_sub(hang).max(8),
                base_idx,
                hang,
                &mut wrapped,
                &mut links,
                &mut joins,
            );
            let lead_pad = " ".repeat(indent_cols);
            let cont_pad = " ".repeat(hang);
            for (i, wline) in wrapped.into_iter().enumerate() {
                if i == 0 {
                    let mut row = Vec::new();
                    if !lead_pad.is_empty() {
                        row.push(Span::raw(lead_pad.clone()));
                    }
                    row.push(Span::styled(marker.clone(), list_marker_style));
                    row.extend(wline.spans);
                    lines.push(Line::from(row));
                    line_meta.push(LineWrapMeta::default());
                } else {
                    let mut row = vec![Span::raw(cont_pad.clone())];
                    row.extend(wline.spans);
                    lines.push(Line::from(row));
                    line_meta.push(LineWrapMeta {
                        join_prev: joins[i],
                        cont_prefix_cols: hang,
                        lead_skip_cols: 0,
                    });
                }
            }
            idx += 1;
            continue;
        }

        // Plain inline styled paragraphs
        let segs = parse_inline_segments(raw_line, inline_styles, &mut next_link_id);
        let mut wrapped = Vec::new();
        let mut joins = Vec::new();
        let base_idx = lines.len();
        wrap_segments_into_lines(
            segs,
            width,
            base_idx,
            0,
            &mut wrapped,
            &mut links,
            &mut joins,
        );
        for (line, join) in wrapped.into_iter().zip(joins) {
            lines.push(line);
            line_meta.push(LineWrapMeta {
                join_prev: join,
                cont_prefix_cols: 0,
                lead_skip_cols: 0,
            });
        }
        idx += 1;
    }

    if let Some(pending) = active_fence {
        finalize_code_block(
            pending,
            &mut lines,
            &mut line_meta,
            &mut code_blocks,
            theme.code_block_style,
            code_border_style,
        );
    }

    RenderedMarkdown {
        lines,
        line_meta,
        links,
        code_blocks,
    }
}

fn w_trim_or_raw(padded: &str) -> String {
    padded.trim_end().to_string()
}
