use crate::sanitize::sanitize_agent_output;
use crate::theme::{InlineCodeStyle, Theme, ThemePreset};
use crate::ui::markdown::inline::parse_inline_segments;
use crate::ui::markdown::parser::{
    is_horizontal_rule, parse_alert_header, parse_heading, parse_list_prefix,
};
use crate::ui::markdown::tables::{is_table_line, is_table_start, render_table};
use crate::ui::markdown::types::{InlineStyles, LineWrapMeta, RenderedMarkdown};
use crate::ui::markdown::wrapping::wrap_segments_into_lines;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

#[cfg(test)]
pub fn render_markdown(input: &str, max_width: usize, theme: &Theme) -> Vec<Line<'static>> {
    render_markdown_rich(input, max_width, theme).lines
}

mod fences;
use fences::{finalize_code_block, PendingCodeBlock};

struct BlockRenderer<'a> {
    theme: &'a Theme,
    width: usize,
    is_agy: bool,
    muted_style: Style,
    block_code_style: Style,
    code_border_style: Style,
    minimal_code_fg: Color,
    list_marker_style: Style,
    inline_styles: InlineStyles,
    active_fence: Option<PendingCodeBlock>,
    active_alert: Option<(&'static str, Color)>,
    next_link_id: usize,
    out: RenderedMarkdown,
}
/// Render Markdown text with clickable `LinkSpan`, copyable `CodeBlockSpan`, and wrap metadata.
pub fn render_markdown_rich(input: &str, max_width: usize, theme: &Theme) -> RenderedMarkdown {
    let cleaned = sanitize_agent_output(input);

    let mut renderer = BlockRenderer::new(max_width, theme);
    renderer.render(&cleaned);
    renderer.out
}

impl<'a> BlockRenderer<'a> {
    fn new(max_width: usize, theme: &'a Theme) -> Self {
        let width = max_width.max(12);
        let is_agy = theme.preset == ThemePreset::Agy;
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

        Self {
            theme,
            width,
            is_agy,
            muted_style,
            block_code_style,
            code_border_style,
            minimal_code_fg,
            list_marker_style,
            inline_styles,
            active_fence: None,
            active_alert: None,
            next_link_id: 1,
            out: RenderedMarkdown {
                lines: Vec::new(),
                line_meta: Vec::new(),
                links: Vec::new(),
                code_blocks: Vec::new(),
            },
        }
    }

    fn render(&mut self, cleaned: &str) {
        let raw_lines: Vec<&str> = cleaned.lines().collect();
        let mut idx = 0usize;

        while idx < raw_lines.len() {
            let raw_line = raw_lines[idx];
            let trimmed = raw_line.trim_start();

            if let Some(pending) = self.active_fence.take() {
                self.code_line(raw_line, trimmed, pending);
                idx += 1;
                continue;
            }

            if let Some((marker, code_lang)) = crate::sanitize::code_fence(trimmed) {
                self.start_fence(marker, code_lang);
                idx += 1;
                continue;
            }

            if trimmed.is_empty() {
                self.active_alert = None;
                self.out.lines.push(Line::from(""));
                self.out.line_meta.push(LineWrapMeta::default());
                idx += 1;
                continue;
            }

            // GitHub alerts & blockquotes
            if let Some(q_raw) = trimmed.strip_prefix('>') {
                self.quote(q_raw);
                idx += 1;
                continue;
            }
            self.active_alert = None;

            // Horizontal rules
            if is_horizontal_rule(trimmed) {
                let rule_len = if self.is_agy {
                    self.width.min(8)
                } else {
                    self.width.min(48)
                };
                let rule = "─".repeat(rule_len);
                self.out
                    .lines
                    .push(Line::from(Span::styled(rule, self.muted_style)));
                self.out.line_meta.push(LineWrapMeta::default());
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
                    self.width,
                    self.theme,
                    &mut self.out.lines,
                    &mut self.out.line_meta,
                    &mut self.out.links,
                    &mut self.next_link_id,
                );
                idx = end;
                continue;
            }

            // Headings (# .. ######) with inline formatting preserved
            if let Some(h) = parse_heading(trimmed) {
                let heading_styles = InlineStyles {
                    base: self.inline_styles.bold,
                    ..self.inline_styles
                };

                self.paragraph(h, heading_styles);
                idx += 1;
                continue;
            }

            // Ordered / unordered lists with hanging indents
            if let Some((raw_indent, marker, body)) = parse_list_prefix(raw_line) {
                self.list_item(raw_indent, marker, body);
                idx += 1;
                continue;
            }

            // Plain inline styled paragraphs
            self.paragraph(raw_line, self.inline_styles);
            idx += 1;
        }

        if let Some(pending) = self.active_fence.take() {
            finalize_code_block(
                pending,
                &mut self.out.lines,
                &mut self.out.line_meta,
                &mut self.out.code_blocks,
                self.theme.code_block_style,
                self.code_border_style,
            );
        }
    }

    fn paragraph(&mut self, raw_line: &str, styles: InlineStyles) {
        let segs = parse_inline_segments(raw_line, styles, &mut self.next_link_id);
        let mut wrapped = Vec::new();
        let mut joins = Vec::new();
        let base_idx = self.out.lines.len();
        wrap_segments_into_lines(
            segs,
            self.width,
            base_idx,
            0,
            &mut wrapped,
            &mut self.out.links,
            &mut joins,
        );
        for (line, join) in wrapped.into_iter().zip(joins) {
            self.out.lines.push(line);
            self.out.line_meta.push(LineWrapMeta {
                join_prev: join,
                cont_prefix_cols: 0,
                lead_skip_cols: 0,
            });
        }
    }

    fn list_item(&mut self, raw_indent: usize, marker: String, body: &str) {
        let indent_cols = raw_indent.min(self.width / 3);
        let hang = indent_cols + marker.width();
        let segs = parse_inline_segments(body, self.inline_styles, &mut self.next_link_id);
        let mut wrapped = Vec::new();
        let mut joins = Vec::new();
        let base_idx = self.out.lines.len();
        wrap_segments_into_lines(
            segs,
            self.width.saturating_sub(hang).max(8),
            base_idx,
            hang,
            &mut wrapped,
            &mut self.out.links,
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
                row.push(Span::styled(marker.clone(), self.list_marker_style));
                row.extend(wline.spans);
                self.out.lines.push(Line::from(row));
                self.out.line_meta.push(LineWrapMeta::default());
            } else {
                let mut row = vec![Span::raw(cont_pad.clone())];
                row.extend(wline.spans);
                self.out.lines.push(Line::from(row));
                self.out.line_meta.push(LineWrapMeta {
                    join_prev: joins[i],
                    cont_prefix_cols: hang,
                    lead_skip_cols: 0,
                });
            }
        }
    }

    fn quote(&mut self, q_raw: &str) {
        let q = q_raw.strip_prefix(' ').unwrap_or(q_raw).trim_end();
        if let Some((label, color, rest_title)) = parse_alert_header(q, self.theme) {
            self.active_alert = Some((label, color));
            let badge_style = Style::default().fg(color).add_modifier(Modifier::BOLD);
            let lead = format!("┃ {label}");
            if rest_title.is_empty() {
                self.out
                    .lines
                    .push(Line::from(Span::styled(lead, badge_style)));
                self.out.line_meta.push(LineWrapMeta::default());
            } else {
                let sep_w = format!("{lead} — ").width();
                let segs =
                    parse_inline_segments(rest_title, self.inline_styles, &mut self.next_link_id);
                let mut wrapped_title = Vec::new();
                let mut joins = Vec::new();
                let base_idx = self.out.lines.len();
                wrap_segments_into_lines(
                    segs,
                    self.width.saturating_sub(sep_w).max(8),
                    base_idx,
                    sep_w,
                    &mut wrapped_title,
                    &mut self.out.links,
                    &mut joins,
                );
                let cont_pad = " ".repeat(sep_w.saturating_sub(2));
                let cont_border = Style::default().fg(color);
                for (t_i, tline) in wrapped_title.into_iter().enumerate() {
                    if t_i == 0 {
                        let mut row = vec![
                            Span::styled(lead.clone(), badge_style),
                            Span::styled(" — ", self.inline_styles.base),
                        ];
                        row.extend(tline.spans);
                        self.out.lines.push(Line::from(row));
                        self.out.line_meta.push(LineWrapMeta::default());
                    } else {
                        let mut row =
                            vec![Span::styled("┃ ", cont_border), Span::raw(cont_pad.clone())];
                        row.extend(tline.spans);
                        self.out.lines.push(Line::from(row));
                        self.out.line_meta.push(LineWrapMeta {
                            join_prev: joins[t_i],
                            cont_prefix_cols: sep_w,
                            lead_skip_cols: 0,
                        });
                    }
                }
            }
            return;
        }

        let border_style = if let Some((_, color)) = self.active_alert {
            Style::default().fg(color)
        } else {
            self.muted_style
        };
        let quote_inline = InlineStyles {
            base: if self.active_alert.is_some() {
                self.inline_styles.base
            } else {
                self.muted_style.add_modifier(Modifier::ITALIC)
            },
            ..self.inline_styles
        };
        let segs = parse_inline_segments(q, quote_inline, &mut self.next_link_id);
        let mut wrapped_quote = Vec::new();
        let mut joins = Vec::new();
        let base_idx = self.out.lines.len();
        wrap_segments_into_lines(
            segs,
            self.width.saturating_sub(2),
            base_idx,
            2,
            &mut wrapped_quote,
            &mut self.out.links,
            &mut joins,
        );
        for (i, line) in wrapped_quote.into_iter().enumerate() {
            let mut row = vec![Span::styled("┃ ", border_style)];
            row.extend(line.spans);
            self.out.lines.push(Line::from(row));
            self.out.line_meta.push(if i == 0 {
                LineWrapMeta::default()
            } else {
                LineWrapMeta {
                    join_prev: joins[i],
                    cont_prefix_cols: 2,
                    lead_skip_cols: 0,
                }
            });
        }
    }
}
