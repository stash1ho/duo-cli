use crate::sanitize::sanitize_agent_output;
use crate::theme::{CodeBlockStyle, InlineCodeStyle, TableStyle, Theme, ThemePreset};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// How a visually wrapped line joins with the line immediately above it when copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RowWrapJoin {
    #[default]
    Newline,
    SoftSpace,
    SoftDirect,
}

/// Per-line wrap metadata emitted alongside `RenderedMarkdown::lines`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LineWrapMeta {
    pub join_prev: RowWrapJoin,
    pub cont_prefix_cols: usize,
    pub lead_skip_cols: usize,
}

/// Captured screen row text together with wrap metadata for clean copy extraction.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SelectableRow {
    pub text: String,
    pub join_prev: RowWrapJoin,
    pub cont_prefix_cols: usize,
    pub lead_skip_cols: usize,
}

/// Clickable link hitbox relative to a rendered Markdown block.
#[derive(Debug, Clone)]
pub struct LinkSpan {
    pub line_idx: usize,
    pub start_col: usize,
    pub end_col: usize,
    pub url: String,
    pub link_id: usize,
}

/// Metadata for a fenced code block inside rendered Markdown, with `[Копировать]` button hitbox.
#[derive(Debug, Clone)]
pub struct CodeBlockSpan {
    pub start_line: usize,
    pub end_line: usize,
    pub header_line: usize,
    pub copy_btn_start: usize,
    pub copy_btn_end: usize,
    pub code: String,
}

/// Rendered Markdown lines plus clickable links, copyable code block metadata, and wrap info.
#[derive(Clone)]
pub struct RenderedMarkdown {
    pub lines: Vec<Line<'static>>,
    pub line_meta: Vec<LineWrapMeta>,
    pub links: Vec<LinkSpan>,
    pub code_blocks: Vec<CodeBlockSpan>,
}

/// Render Markdown text into wrapped `Line<'static>` using the active `Theme`.
#[cfg(test)]
pub fn render_markdown(input: &str, max_width: usize, theme: &Theme) -> Vec<Line<'static>> {
    render_markdown_rich(input, max_width, theme).lines
}

fn parse_heading(trimmed: &str) -> Option<&str> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) && trimmed.as_bytes().get(hashes) == Some(&b' ') {
        Some(trimmed[hashes + 1..].trim())
    } else {
        None
    }
}

fn parse_list_prefix(raw_line: &str) -> Option<(usize, String, &str)> {
    let leading = raw_line.chars().take_while(|&c| c == ' ').count();
    let t = &raw_line[leading..];
    if t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ") {
        return Some((leading, "• ".to_string(), &t[2..]));
    }
    let digits = t.bytes().take_while(|b| b.is_ascii_digit()).count();
    if (1..=4).contains(&digits) {
        let rest = &t[digits..];
        if let Some(after) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            let delim = rest.as_bytes()[0] as char;
            return Some((leading, format!("{}{} ", &t[..digits], delim), after));
        }
    }
    None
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
            let lang_disp = if code_lang.is_empty() { "code" } else { code_lang };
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
                            let mut row = vec![
                                Span::styled("┃ ", cont_border),
                                Span::raw(cont_pad.clone()),
                            ];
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

#[derive(Clone, Copy)]
struct InlineStyles {
    base: Style,
    code: Style,
    pad_code: bool,
    bold: Style,
    strike: Style,
    link: Style,
}

#[derive(Clone)]
struct InlineSeg {
    text: String,
    style: Style,
    link: Option<(String, usize)>,
}

/// Format a concise user-facing label for a hovered or clicked link.
pub fn short_link_label(url: &str) -> String {
    let trimmed = url.trim();
    let short = if let Some(rest) = trimmed.strip_prefix("file://") {
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        let decoded = crate::store::percent_decode(rest);
        let (path_part, frag) = match decoded.split_once('#') {
            Some((p, f)) => (p, Some(f)),
            None => (decoded.as_str(), None),
        };
        let clean_path = path_part.trim_end_matches('/');
        let base = clean_path
            .rsplit('/')
            .find(|s| !s.is_empty())
            .unwrap_or(clean_path);
        match (base.is_empty(), frag) {
            (false, Some(f)) if !f.is_empty() => format!("{base}#{f}"),
            (false, _) => base.to_string(),
            (true, _) => decoded,
        }
    } else if let Some(rest) = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
    {
        rest.trim_end_matches('/').to_string()
    } else {
        trimmed.to_string()
    };
    crate::types::truncate_chars(&short, 28)
}

fn parse_alert_header<'a>(line: &'a str, theme: &Theme) -> Option<(&'static str, Color, &'a str)> {
    let t = line.trim();
    let specs: [(&str, &str, &str); 5] = [
        ("[!NOTE]", "ℹ NOTE", &theme.accent),
        ("[!TIP]", "💡 TIP", &theme.ok_color),
        ("[!IMPORTANT]", "❗ IMPORTANT", &theme.orch_color),
        ("[!WARNING]", "⚠ WARNING", &theme.warn_color),
        ("[!CAUTION]", "⛔ CAUTION", &theme.err_color),
    ];
    for (tag, label, hex) in specs {
        if let Some(rest) = t.strip_prefix(tag) {
            return Some((label, theme.c(hex), rest.trim()));
        }
    }
    None
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    let non_space: Vec<char> = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if non_space.len() < 3 {
        return false;
    }
    let first = non_space[0];
    matches!(first, '-' | '*' | '_') && non_space.iter().all(|&c| c == first)
}

fn is_table_line(line: &str) -> bool {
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

fn is_table_start(lines: &[&str], idx: usize) -> bool {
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
        rule.push(if c + 1 == col_widths.len() { right } else { mid });
    }
    rule
}

fn render_table(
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
        let base = if row_idx == 0 { header_style } else { text_style };
        let styles = make_styles(base);
        let mut parsed_cells = Vec::with_capacity(cols);
        for c in 0..cols {
            let raw_cell = row.get(c).map(String::as_str).unwrap_or("");
            let segs = parse_inline_segments(raw_cell, styles, next_link_id);
            let cell_w: usize = segs.iter().map(|s| s.text.width()).sum();
            col_widths[c] = col_widths[c].max(cell_w);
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

fn chars_match_prefix(chars: &[char], idx: usize, prefix: &str) -> bool {
    let mut k = idx;
    for expected in prefix.chars() {
        if chars.get(k) != Some(&expected) {
            return false;
        }
        k += 1;
    }
    true
}

fn try_parse_bare_url(chars: &[char], idx: usize) -> Option<(String, usize)> {
    let at_boundary = idx == 0
        || matches!(
            chars[idx - 1],
            ' ' | '\t' | '(' | '[' | '<' | '"' | '\''
        );
    if !at_boundary {
        return None;
    }
    let scheme_len = if chars_match_prefix(chars, idx, "https://") {
        8
    } else if chars_match_prefix(chars, idx, "http://") || chars_match_prefix(chars, idx, "file://") {
        7
    } else {
        return None;
    };

    let mut end = idx + scheme_len;
    while end < chars.len() {
        let ch = chars[end];
        if ch.is_whitespace() || matches!(ch, '>' | '"' | '\'') {
            break;
        }
        end += 1;
    }

    while end > idx + scheme_len {
        let last = chars[end - 1];
        if matches!(last, '.' | ',' | ';' | ':' | '!' | '?') {
            end -= 1;
            continue;
        }
        if last == ')' {
            let open_n = chars[idx..end].iter().filter(|&&c| c == '(').count();
            let close_n = chars[idx..end].iter().filter(|&&c| c == ')').count();
            if close_n > open_n {
                end -= 1;
                continue;
            }
        }
        if last == ']' {
            let open_n = chars[idx..end].iter().filter(|&&c| c == '[').count();
            let close_n = chars[idx..end].iter().filter(|&&c| c == ']').count();
            if close_n > open_n {
                end -= 1;
                continue;
            }
        }
        break;
    }

    if end <= idx + scheme_len {
        return None;
    }
    let url: String = chars[idx..end].iter().collect();
    Some((url, end))
}

fn find_matching_backticks(chars: &[char], start: usize) -> Option<(usize, usize, String)> {
    let tick_n = chars[start..].iter().take_while(|&&c| c == '`').count();
    if tick_n == 0 {
        return None;
    }
    let mut k = start + tick_n;
    while k < chars.len() {
        if chars[k] == '`' {
            let run = chars[k..].iter().take_while(|&&c| c == '`').count();
            if run == tick_n {
                let mut inner: String = chars[start + tick_n..k].iter().collect();
                if inner.len() >= 2
                    && inner.starts_with(' ')
                    && inner.ends_with(' ')
                    && inner.chars().any(|c| !c.is_whitespace())
                {
                    inner = inner[1..inner.len() - 1].to_string();
                }
                return Some((k + run, tick_n, inner));
            }
            k += run;
        } else {
            k += 1;
        }
    }
    None
}

fn find_closing_delim(
    chars: &[char],
    start: usize,
    delim: &str,
    forbid_right_alnum: bool,
) -> Option<usize> {
    let dchars: Vec<char> = delim.chars().collect();
    let dlen = dchars.len();
    let mut k = start;
    while k + dlen <= chars.len() {
        if chars[k] == '\\' && k + 1 < chars.len() && chars[k + 1].is_ascii_punctuation() {
            k += 2;
            continue;
        }
        if chars[k] == '`' {
            if let Some((after_code, _, _)) = find_matching_backticks(chars, k) {
                k = after_code;
                continue;
            }
        }
        if chars[k..k + dlen] == dchars[..] {
            if k == start {
                k += 1;
                continue;
            }
            let prev_space = chars[k - 1].is_whitespace();
            let after_alnum = chars
                .get(k + dlen)
                .is_some_and(|c| c.is_alphanumeric());
            if forbid_right_alnum && (prev_space || after_alnum) {
                k += 1;
                continue;
            }
            if !forbid_right_alnum && prev_space {
                k += 1;
                continue;
            }
            return Some(k);
        }
        k += 1;
    }
    None
}

fn parse_inline_segments(
    line: &str,
    styles: InlineStyles,
    next_link_id: &mut usize,
) -> Vec<InlineSeg> {
    let chars: Vec<char> = line.chars().collect();
    let mut segs = Vec::new();
    parse_inline_segments_inner(&chars, styles, styles.base, next_link_id, 0, &mut segs);
    if segs.is_empty() {
        segs.push(InlineSeg {
            text: String::new(),
            style: styles.base,
            link: None,
        });
    }
    segs
}

fn parse_inline_segments_inner(
    chars: &[char],
    styles: InlineStyles,
    base_style: Style,
    next_link_id: &mut usize,
    depth: usize,
    segs: &mut Vec<InlineSeg>,
) {
    let mut i = 0;
    let mut buf = String::new();

    let push_buf = |b: &mut String, out: &mut Vec<InlineSeg>, style: Style| {
        if !b.is_empty() {
            out.push(InlineSeg {
                text: std::mem::take(b),
                style,
                link: None,
            });
        }
    };

    while i < chars.len() {
        // Escaped Markdown ASCII punctuation
        if chars[i] == '\\' && i + 1 < chars.len() && chars[i + 1].is_ascii_punctuation() {
            buf.push(chars[i + 1]);
            i += 2;
            continue;
        }
        // Inline multi-backtick `code`
        if chars[i] == '`' {
            if let Some((after_idx, _, inner)) = find_matching_backticks(chars, i) {
                push_buf(&mut buf, segs, base_style);
                let text = if styles.pad_code {
                    format!(" {inner} ")
                } else {
                    inner
                };
                segs.push(InlineSeg {
                    text,
                    style: styles.code,
                    link: None,
                });
                i = after_idx;
                continue;
            }
        }
        // Markdown links [label](url)
        if chars[i] == '[' {
            if let Some((label, url, after_idx)) = try_parse_link(chars, i) {
                push_buf(&mut buf, segs, base_style);
                let id = *next_link_id;
                *next_link_id += 1;
                let link_st = if base_style.add_modifier.contains(Modifier::BOLD) {
                    styles.link.add_modifier(Modifier::BOLD)
                } else {
                    styles.link
                };
                segs.push(InlineSeg {
                    text: label,
                    style: link_st,
                    link: Some((url, id)),
                });
                i = after_idx;
                continue;
            }
        }
        // Bare URLs (https://, http://, file://)
        if matches!(chars[i], 'h' | 'f') {
            if let Some((url, after_idx)) = try_parse_bare_url(chars, i) {
                push_buf(&mut buf, segs, base_style);
                let id = *next_link_id;
                *next_link_id += 1;
                segs.push(InlineSeg {
                    text: url.clone(),
                    style: styles.link,
                    link: Some((url, id)),
                });
                i = after_idx;
                continue;
            }
        }

        if depth < 6 {
            // Bold+Italic ***text***
            if i + 3 < chars.len()
                && chars[i] == '*'
                && chars[i + 1] == '*'
                && chars[i + 2] == '*'
                && !chars[i + 3].is_whitespace()
            {
                if let Some(end) = find_closing_delim(chars, i + 3, "***", false) {
                    push_buf(&mut buf, segs, base_style);
                    let mut child_style = if let Some(fg) = styles.bold.fg {
                        base_style.fg(fg)
                    } else {
                        base_style
                    };
                    child_style = child_style.add_modifier(Modifier::BOLD | Modifier::ITALIC);
                    parse_inline_segments_inner(
                        &chars[i + 3..end],
                        styles,
                        child_style,
                        next_link_id,
                        depth + 1,
                        segs,
                    );
                    i = end + 3;
                    continue;
                }
            }
            // Strikethrough ~~text~~
            if i + 2 < chars.len()
                && chars[i] == '~'
                && chars[i + 1] == '~'
                && !chars[i + 2].is_whitespace()
            {
                if let Some(end) = find_closing_delim(chars, i + 2, "~~", false) {
                    push_buf(&mut buf, segs, base_style);
                    let child_style = styles.strike;
                    parse_inline_segments_inner(
                        &chars[i + 2..end],
                        styles,
                        child_style,
                        next_link_id,
                        depth + 1,
                        segs,
                    );
                    i = end + 2;
                    continue;
                }
            }
            // Bold **text**
            if i + 2 < chars.len()
                && chars[i] == '*'
                && chars[i + 1] == '*'
                && chars[i + 2] != '*'
                && !chars[i + 2].is_whitespace()
            {
                if let Some(end) = find_closing_delim(chars, i + 2, "**", false) {
                    push_buf(&mut buf, segs, base_style);
                    let mut child_style = if base_style == styles.base {
                        styles.bold
                    } else {
                        base_style.add_modifier(Modifier::BOLD)
                    };
                    if let Some(fg) = styles.bold.fg {
                        if base_style == styles.base {
                            child_style = child_style.fg(fg);
                        }
                    }
                    parse_inline_segments_inner(
                        &chars[i + 2..end],
                        styles,
                        child_style,
                        next_link_id,
                        depth + 1,
                        segs,
                    );
                    i = end + 2;
                    continue;
                }
            }
            // Italic *text* or _text_ (with flanking word-boundary guard for 2*3*4 and foo_bar_baz)
            if (chars[i] == '*' || chars[i] == '_')
                && i + 1 < chars.len()
                && !chars[i + 1].is_whitespace()
                && chars[i + 1] != chars[i]
                && (i == 0 || !chars[i - 1].is_alphanumeric())
            {
                let delim = if chars[i] == '*' { "*" } else { "_" };
                if let Some(end) = find_closing_delim(chars, i + 1, delim, true) {
                    push_buf(&mut buf, segs, base_style);
                    let child_style = base_style.add_modifier(Modifier::ITALIC);
                    parse_inline_segments_inner(
                        &chars[i + 1..end],
                        styles,
                        child_style,
                        next_link_id,
                        depth + 1,
                        segs,
                    );
                    i = end + 1;
                    continue;
                }
            }
        }

        buf.push(chars[i]);
        i += 1;
    }

    push_buf(&mut buf, segs, base_style);
}

fn try_parse_link(chars: &[char], open_bracket: usize) -> Option<(String, String, usize)> {
    let close_bracket = (open_bracket + 1..chars.len()).find(|&k| chars[k] == ']')?;
    if close_bracket + 1 >= chars.len() || chars[close_bracket + 1] != '(' {
        return None;
    }
    let mut depth = 1usize;
    let mut close_paren = None;
    for k in close_bracket + 2..chars.len() {
        match chars[k] {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    close_paren = Some(k);
                    break;
                }
            }
            _ => {}
        }
    }
    let close_paren = close_paren?;
    let label: String = chars[open_bracket + 1..close_bracket].iter().collect();
    let url: String = chars[close_bracket + 2..close_paren].iter().collect();
    let trimmed_url = url.trim();
    if label.trim().is_empty() || trimmed_url.is_empty() || trimmed_url.chars().any(char::is_whitespace) {
        return None;
    }
    let clean_label = label.trim_matches('`').to_string();
    Some((clean_label, trimmed_url.to_string(), close_paren + 1))
}

#[derive(Clone)]
struct WordPart {
    text: String,
    style: Style,
    link: Option<(String, usize)>,
}

#[derive(Clone)]
enum WrapToken {
    Word(Vec<WordPart>, usize),
    Spaces(String, Style, usize),
}

fn push_styled_piece(dest: &mut Vec<Span<'static>>, text: &str, style: Style) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = dest.last_mut() {
        if last.style == style {
            let mut merged = last.content.to_string();
            merged.push_str(text);
            last.content = merged.into();
            return;
        }
    }
    dest.push(Span::styled(text.to_string(), style));
}

fn record_link_hitbox(
    links_out: &mut Vec<LinkSpan>,
    link: Option<&(String, usize)>,
    line_idx: usize,
    start_col: usize,
    end_col: usize,
) {
    let Some((u, link_id)) = link else {
        return;
    };
    if end_col <= start_col {
        return;
    }
    if let Some(last) = links_out.last_mut() {
        if last.line_idx == line_idx && last.end_col == start_col && last.link_id == *link_id {
            last.end_col = end_col;
            return;
        }
    }
    links_out.push(LinkSpan {
        line_idx,
        start_col,
        end_col,
        url: u.clone(),
        link_id: *link_id,
    });
}

fn tokenize_segments_for_wrap(segs: Vec<InlineSeg>) -> Vec<WrapToken> {
    let mut tokens: Vec<WrapToken> = Vec::new();
    let mut word_parts: Vec<WordPart> = Vec::new();
    let mut word_w = 0usize;

    let flush_word = |parts: &mut Vec<WordPart>, w: &mut usize, out: &mut Vec<WrapToken>| {
        if !parts.is_empty() {
            out.push(WrapToken::Word(std::mem::take(parts), *w));
            *w = 0;
        }
    };

    for seg in segs {
        let style = seg.style;
        let link = seg.link;
        let mut space_buf = String::new();
        let mut space_w = 0usize;
        let mut text_buf = String::new();
        let mut text_w = 0usize;

        for ch in seg.text.chars() {
            let cw = ch.width().unwrap_or(1);
            if ch.is_whitespace() {
                if !text_buf.is_empty() {
                    word_parts.push(WordPart {
                        text: std::mem::take(&mut text_buf),
                        style,
                        link: link.clone(),
                    });
                    word_w += std::mem::take(&mut text_w);
                }
                flush_word(&mut word_parts, &mut word_w, &mut tokens);
                space_buf.push(ch);
                space_w += cw;
            } else {
                if !space_buf.is_empty() {
                    tokens.push(WrapToken::Spaces(
                        std::mem::take(&mut space_buf),
                        style,
                        std::mem::take(&mut space_w),
                    ));
                }
                text_buf.push(ch);
                text_w += cw;
            }
        }

        if !space_buf.is_empty() {
            tokens.push(WrapToken::Spaces(space_buf, style, space_w));
        }
        if !text_buf.is_empty() {
            word_parts.push(WordPart {
                text: text_buf,
                style,
                link,
            });
            word_w += text_w;
        }
    }

    flush_word(&mut word_parts, &mut word_w, &mut tokens);
    tokens
}

pub fn wrap_plain(text: &str, max_width: usize) -> Vec<String> {
    wrap_plain_with_joins(text, max_width)
        .into_iter()
        .map(|(s, _)| s)
        .collect()
}

pub fn wrap_plain_with_joins(text: &str, max_width: usize) -> Vec<(String, RowWrapJoin)> {
    let w = max_width.max(4);
    if text.is_empty() {
        return vec![(String::new(), RowWrapJoin::Newline)];
    }
    let mut lines = Vec::new();
    let mut links = Vec::new();
    let mut joins = Vec::new();
    wrap_segments_into_lines(
        vec![InlineSeg {
            text: text.to_string(),
            style: Style::default(),
            link: None,
        }],
        w,
        0,
        0,
        &mut lines,
        &mut links,
        &mut joins,
    );
    if lines.is_empty() {
        vec![(String::new(), RowWrapJoin::Newline)]
    } else {
        lines
            .into_iter()
            .zip(joins)
            .map(|(l, j)| (l.spans.into_iter().map(|s| s.content.into_owned()).collect(), j))
            .collect()
    }
}

fn wrap_segments_into_lines(
    segs: Vec<InlineSeg>,
    max_width: usize,
    base_line_idx: usize,
    col_offset: usize,
    out: &mut Vec<Line<'static>>,
    links_out: &mut Vec<LinkSpan>,
    joins_out: &mut Vec<RowWrapJoin>,
) {
    let w = max_width.max(2);
    let initial_len = out.len();
    let tokens = tokenize_segments_for_wrap(segs);
    if tokens.is_empty() {
        out.push(Line::from(""));
        joins_out.push(RowWrapJoin::Newline);
        return;
    }

    let mut current_spans: Vec<Span<'static>> = Vec::new();
    let mut current_w = 0usize;
    let mut pending_spaces: Vec<(String, Style, usize)> = Vec::new();
    let mut at_line_start = true;
    let mut next_join = RowWrapJoin::Newline;

    let emit_word = |parts: Vec<WordPart>,
                     cur_spans: &mut Vec<Span<'static>>,
                     cur_w: &mut usize,
                     cur_line_idx: usize,
                     links: &mut Vec<LinkSpan>| {
        for part in parts {
            let pw = part.text.width();
            let start = col_offset + *cur_w;
            push_styled_piece(cur_spans, &part.text, part.style);
            *cur_w += pw;
            record_link_hitbox(links, part.link.as_ref(), cur_line_idx, start, col_offset + *cur_w);
        }
    };

    for token in tokens {
        match token {
            WrapToken::Spaces(s, style, sw) => {
                if at_line_start && current_w == 0 && pending_spaces.is_empty() {
                    let fit = sw.min(w.saturating_sub(1));
                    if fit > 0 {
                        let clipped: String = s.chars().take(fit).collect();
                        let cw = clipped.width();
                        push_styled_piece(&mut current_spans, &clipped, style);
                        current_w += cw;
                    }
                } else {
                    pending_spaces.push((s, style, sw));
                }
                at_line_start = false;
            }
            WrapToken::Word(parts, word_w) => {
                at_line_start = false;
                let pend_w: usize = pending_spaces.iter().map(|(_, _, sw)| *sw).sum();

                if current_w > 0 && current_w + pend_w + word_w <= w {
                    for (s, st, sw) in pending_spaces.drain(..) {
                        push_styled_piece(&mut current_spans, &s, st);
                        current_w += sw;
                    }
                    let line_idx = base_line_idx + out.len();
                    emit_word(parts, &mut current_spans, &mut current_w, line_idx, links_out);
                } else if current_w == 0 && word_w <= w {
                    pending_spaces.clear();
                    let line_idx = base_line_idx + out.len();
                    emit_word(parts, &mut current_spans, &mut current_w, line_idx, links_out);
                } else if word_w <= w {
                    pending_spaces.clear();
                    out.push(Line::from(std::mem::take(&mut current_spans)));
                    joins_out.push(next_join);
                    next_join = RowWrapJoin::SoftSpace;
                    current_w = 0;
                    let line_idx = base_line_idx + out.len();
                    emit_word(parts, &mut current_spans, &mut current_w, line_idx, links_out);
                } else {
                    if current_w > 0 && current_w + pend_w < w {
                        for (s, st, sw) in pending_spaces.drain(..) {
                            push_styled_piece(&mut current_spans, &s, st);
                            current_w += sw;
                        }
                    } else if current_w > 0 {
                        pending_spaces.clear();
                        out.push(Line::from(std::mem::take(&mut current_spans)));
                        joins_out.push(next_join);
                        next_join = RowWrapJoin::SoftSpace;
                        current_w = 0;
                    } else {
                        pending_spaces.clear();
                    }

                    for part in parts {
                        let mut seg = String::new();
                        let mut seg_w = 0usize;
                        for ch in part.text.chars() {
                            let cw = ch.width().unwrap_or(1);
                            if current_w + cw > w && current_w > 0 {
                                let line_idx = base_line_idx + out.len();
                                let start = col_offset + current_w - seg_w;
                                push_styled_piece(
                                    &mut current_spans,
                                    &std::mem::take(&mut seg),
                                    part.style,
                                );
                                record_link_hitbox(
                                    links_out,
                                    part.link.as_ref(),
                                    line_idx,
                                    start,
                                    col_offset + current_w,
                                );
                                seg_w = 0;
                                out.push(Line::from(std::mem::take(&mut current_spans)));
                                joins_out.push(next_join);
                                next_join = RowWrapJoin::SoftDirect;
                                current_w = 0;
                            }
                            seg.push(ch);
                            seg_w += cw;
                            current_w += cw;
                        }
                        if !seg.is_empty() {
                            let line_idx = base_line_idx + out.len();
                            let start = col_offset + current_w - seg_w;
                            push_styled_piece(&mut current_spans, &seg, part.style);
                            record_link_hitbox(
                                links_out,
                                part.link.as_ref(),
                                line_idx,
                                start,
                                col_offset + current_w,
                            );
                        }
                    }
                }
            }
        }
    }

    if !current_spans.is_empty() {
        out.push(Line::from(current_spans));
        joins_out.push(next_join);
    } else if out.len() == initial_len {
        out.push(Line::from(""));
        joins_out.push(RowWrapJoin::Newline);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line_text(line: &Line<'_>) -> String {
        line.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn test_markdown_headings_and_fenced_blocks() {
        let theme = Theme::default();
        let md = "# Заголовок\nТекст с **жирным** и `кодом`\n```rust\nfn main() {}\n```";
        let rendered = render_markdown(md, 60, &theme);
        assert!(rendered.len() >= 5);
    }

    #[test]
    fn test_markdown_links_alerts_rules_tables_and_sanitizer() {
        let theme = Theme::default();
        let md = "\
> [!WARNING] Важно
> Проверь [report.docx](file:///tmp/report.docx) и ~~старое~~ *новое*.

---

| Имя | Статус |
|---|---|
| AGY | OK |

Готово :codex-file-citation{path=\"/tmp/out.docx\" purpose=\"output\"}
<oai-mem-citation><citation_entries>secret</citation_entries></oai-mem-citation>";

        let rendered = render_markdown(md, 80, &theme);
        let full: Vec<String> = rendered.iter().map(line_text).collect();
        let joined = full.join("\n");

        assert!(joined.contains("⚠ WARNING"));
        assert!(joined.contains("report.docx"));
        assert!(!joined.contains("file:///tmp/report.docx"));
        assert!(joined.contains("────"));
        assert!(joined.contains("├─"));
        assert!(joined.contains("📄 out.docx"));
        assert!(!joined.contains("oai-mem-citation"));
        assert!(!joined.contains("codex-file-citation"));
    }

    #[test]
    fn test_word_wrap_keeps_words_and_trailing_punctuation_intact() {
        let theme = Theme::default();
        let md = "Представь, что ты пытаешься угадать результат броска монеты, **узнав исход**.";
        let rendered = render_markdown(md, 42, &theme);
        let rows: Vec<String> = rendered.iter().map(line_text).collect();

        for row in &rows {
            assert!(!row.starts_with(' '), "unexpected leading space: {:?}", row);
            assert!(!row.starts_with('.'), "orphan punctuation on line: {:?}", row);
        }
        let rejoined = rows.join(" ");
        assert!(rejoined.contains("пытаешься"));
        assert!(rejoined.contains("результат"));
        assert!(rejoined.contains("исход."));
    }

    #[test]
    fn test_narrow_table_wraps_cells_without_truncation_and_strips_links() {
        let theme = Theme::default();
        let md = "\
| Шифр | Где применялся |
|---|---|
| **A5/1** | Мобильная связь GSM (2G). [Описание A5/1](https://example.com) |";

        let rendered = render_markdown(md, 44, &theme);
        let full: Vec<String> = rendered.iter().map(line_text).collect();
        let joined = full.join("\n");

        assert!(joined.contains("A5/1"));
        assert!(!joined.contains("**A5/1**"));
        assert!(joined.contains("Описание A5/1"));
        assert!(!joined.contains("https://example.com"));
        assert!(!joined.contains('…'));
        assert!(joined.contains("GSM (2G)"));
    }

    #[test]
    fn test_rich_markdown_preserves_link_hitboxes_and_nested_parens() {
        let theme = Theme::default();
        let md = "- [src/app.rs](file:///tmp/src/app.rs)\nСм. [Rust](https://en.wikipedia.org/wiki/Rust_(programming_language))";
        let rich = render_markdown_rich(md, 80, &theme);
        assert_eq!(rich.links.len(), 2);
        assert_eq!(rich.links[0].url, "file:///tmp/src/app.rs");
        assert_eq!(rich.links[0].line_idx, 0);
        assert_eq!(rich.links[0].start_col, 2);
        assert_eq!(rich.links[0].end_col, 12);
        assert_eq!(
            rich.links[1].url,
            "https://en.wikipedia.org/wiki/Rust_(programming_language)"
        );
        assert_ne!(rich.links[0].link_id, rich.links[1].link_id);
    }

    #[test]
    fn test_bare_urls_link_ids_and_short_label() {
        let theme = Theme::default();
        let md = "Открой (https://example.com/docs/path) и file:///home/user/src/app.rs#L10-L20.";
        let rich = render_markdown_rich(md, 24, &theme);

        assert!(rich.links.len() >= 3);
        let https_segs: Vec<&LinkSpan> = rich
            .links
            .iter()
            .filter(|l| l.url == "https://example.com/docs/path")
            .collect();
        assert!(https_segs.len() >= 2, "expected wrapped bare URL segments");
        assert!(https_segs.iter().all(|l| l.link_id == https_segs[0].link_id));

        let file_segs: Vec<&LinkSpan> = rich
            .links
            .iter()
            .filter(|l| l.url == "file:///home/user/src/app.rs#L10-L20")
            .collect();
        assert!(!file_segs.is_empty());
        assert_ne!(https_segs[0].link_id, file_segs[0].link_id);

        assert_eq!(
            short_link_label("file:///home/user/src/app.rs#L10-L20"),
            "app.rs#L10-L20"
        );
        assert_eq!(
            short_link_label("https://example.com/docs/"),
            "example.com/docs"
        );
    }

    #[test]
    fn test_recursive_inline_fences_headings_lists_and_tables() {
        let theme = Theme::default();
        let md = "\
##### Заголовок с `кодом` и **жирным**

- Первый ***жирный курсив***, **смешанный `inline` и [ссылка](https://example.com)**, _курсив_, `foo_bar_baz`, 2*3*4 и ``внутри `backtick` тут``

~~~rust
fn demo() {}
~~~

| Колонка | Формула |
|---|---|
| A \\| B | значение |";

        let rich = render_markdown_rich(md, 44, &theme);
        let rows: Vec<String> = rich.lines.iter().map(line_text).collect();
        let joined = rows.join("\n");

        assert!(joined.contains("Заголовок с  кодом "));
        assert!(joined.contains("жирный курсив"));
        assert!(joined.contains("foo_bar_baz"));
        assert!(joined.contains("2*3*4"));
        assert!(joined.contains("внутри `backtick` тут"));
        assert!(joined.contains("┌─ rust ──"));
        assert!(joined.contains("┌─"));
        assert!(joined.contains("└─"));
        assert!(joined.contains("A | B"));
        assert_eq!(rich.links.len(), 1);
        assert_eq!(rich.links[0].url, "https://example.com");
        assert_eq!(rich.code_blocks.len(), 1);
        assert_eq!(rich.code_blocks[0].code, "fn demo() {}");
        assert!(joined.contains("[Копировать]"));
    }

    #[test]
    fn test_agy_preset_plain_inline_code_and_minimal_table() {
        let theme = Theme::from_preset(crate::theme::ThemePreset::Agy);
        let md = "Файл `src/app.rs` готов.\n\n| A | B |\n|---|---|\n| 1 | 2 |";
        let rich = render_markdown_rich(md, 60, &theme);
        let joined: String = rich.lines.iter().map(line_text).collect::<Vec<_>>().join("\n");
        assert!(joined.contains("Файл src/app.rs готов."));
        assert!(!joined.contains("┌"));
        assert!(joined.contains("────"));
    }

    #[test]
    fn test_markdown_wrap_joins_and_agy_bold_style() {
        let theme = Theme::from_preset(crate::theme::ThemePreset::Agy);
        let md = "Первый абзац с длинной фразой для переноса.\nВторой абзац.\n\n- пункт **жирный** и длинный перенос строки\n\n---\n\nhttps://example.com/very_long_unbroken_token_for_split";
        let rich = render_markdown_rich(md, 24, &theme);
        assert_eq!(rich.lines.len(), rich.line_meta.len());

        // First paragraph wrapped across multiple visual lines -> SoftSpace on continuations
        assert_eq!(rich.line_meta[0].join_prev, RowWrapJoin::Newline);
        assert_eq!(rich.line_meta[1].join_prev, RowWrapJoin::SoftSpace);

        // Second paragraph starts after hard \n -> Newline
        let second_idx = rich
            .lines
            .iter()
            .position(|l| line_text(l).starts_with("Второй"))
            .unwrap();
        assert_eq!(rich.line_meta[second_idx].join_prev, RowWrapJoin::Newline);

        // AGY bold is warm white text color (not blue accent) + BOLD modifier
        let bold_line = rich
            .lines
            .iter()
            .find(|l| l.spans.iter().any(|s| s.content.contains("жирный")))
            .unwrap();
        let bold_span = bold_line
            .spans
            .iter()
            .find(|s| s.content.contains("жирный"))
            .unwrap();
        assert_eq!(bold_span.style.fg, Some(theme.c(&theme.text)));
        assert!(bold_span.style.add_modifier.contains(Modifier::BOLD));

        // AGY short horizontal rule (8 chars instead of full 48)
        let rule_line = rich
            .lines
            .iter()
            .find(|l| line_text(l).starts_with('─'))
            .unwrap();
        assert_eq!(line_text(rule_line), "────────");

        // Overlong unbroken URL splits with SoftDirect
        let url_tail_idx = rich
            .lines
            .iter()
            .position(|l| line_text(l).contains("unbroken"))
            .unwrap();
        assert_eq!(rich.line_meta[url_tail_idx].join_prev, RowWrapJoin::SoftDirect);
    }
}
