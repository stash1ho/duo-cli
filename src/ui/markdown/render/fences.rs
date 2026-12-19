use super::BlockRenderer;
use crate::theme::CodeBlockStyle;
use crate::ui::markdown::{wrap_plain_with_joins, CodeBlockSpan, LineWrapMeta};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

pub(super) struct PendingCodeBlock {
    marker: String,
    header_line: usize,
    copy_btn_start: usize,
    copy_btn_end: usize,
    raw_lines: Vec<String>,
}

pub(super) fn finalize_code_block(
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

impl BlockRenderer<'_> {
    pub(super) fn start_fence(&mut self, marker: &str, code_lang: &str) {
        self.active_alert = None;
        let lang_disp = if code_lang.is_empty() {
            "code"
        } else {
            code_lang
        };
        let header_line = self.out.lines.len();
        let btn_label = "[Копировать]";
        let prefix = match self.theme.code_block_style {
            CodeBlockStyle::Boxed => format!("┌─ {lang_disp} ── "),
            CodeBlockStyle::Minimal | CodeBlockStyle::Filled => format!("  {lang_disp}  "),
        };
        let copy_btn_start = prefix.width();
        let copy_btn_end = copy_btn_start + btn_label.width();
        let hdr_spans = match self.theme.code_block_style {
            CodeBlockStyle::Boxed => vec![
                Span::styled(prefix, self.code_border_style),
                Span::styled(btn_label, self.muted_style),
            ],
            CodeBlockStyle::Minimal => vec![
                Span::styled(prefix, self.muted_style),
                Span::styled(btn_label, self.muted_style),
            ],
            CodeBlockStyle::Filled => {
                let fill_pad = self.width.saturating_sub(copy_btn_end);
                vec![
                    Span::styled(
                        prefix,
                        self.block_code_style.fg(self.theme.c(&self.theme.muted)),
                    ),
                    Span::styled(
                        btn_label,
                        self.block_code_style.fg(self.theme.c(&self.theme.muted)),
                    ),
                    Span::styled(" ".repeat(fill_pad), self.block_code_style),
                ]
            }
        };
        self.out.lines.push(Line::from(hdr_spans));
        self.out.line_meta.push(LineWrapMeta::default());
        self.active_fence = Some(PendingCodeBlock {
            marker: marker.to_string(),
            header_line,
            copy_btn_start,
            copy_btn_end,
            raw_lines: Vec::new(),
        });
    }

    pub(super) fn code_line(
        &mut self,
        raw_line: &str,
        trimmed: &str,
        mut pending: PendingCodeBlock,
    ) {
        if crate::sanitize::closes_fence(trimmed, &pending.marker) {
            finalize_code_block(
                pending,
                &mut self.out.lines,
                &mut self.out.line_meta,
                &mut self.out.code_blocks,
                self.theme.code_block_style,
                self.code_border_style,
            );
        } else {
            pending.raw_lines.push(raw_line.to_string());
            let code_w = match self.theme.code_block_style {
                CodeBlockStyle::Filled => self.width.max(8),
                CodeBlockStyle::Boxed | CodeBlockStyle::Minimal => {
                    self.width.saturating_sub(3).max(8)
                }
            };
            let cont_prefix_cols = if self.theme.code_block_style == CodeBlockStyle::Filled {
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
                match self.theme.code_block_style {
                    CodeBlockStyle::Boxed => {
                        self.out.lines.push(Line::from(vec![
                            Span::styled("│ ", self.code_border_style),
                            Span::styled(padded, self.block_code_style),
                        ]));
                    }
                    CodeBlockStyle::Minimal => {
                        self.out.lines.push(Line::from(vec![
                            Span::styled("│ ", self.code_border_style),
                            Span::styled(
                                padded.trim_end().to_string(),
                                Style::default().fg(self.minimal_code_fg),
                            ),
                        ]));
                    }
                    CodeBlockStyle::Filled => {
                        self.out
                            .lines
                            .push(Line::from(Span::styled(padded, self.block_code_style)));
                    }
                }
                self.out.line_meta.push(if j == 0 {
                    LineWrapMeta::default()
                } else {
                    LineWrapMeta {
                        join_prev: join,
                        cont_prefix_cols,
                        lead_skip_cols: 0,
                    }
                });
            }
            self.active_fence = Some(pending);
        }
    }
}
