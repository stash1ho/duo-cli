use crate::format::{
    format_cancelled_count, format_error_count, format_tool_calls_count, format_tool_calls_short,
};
use crate::theme::{Theme, ToolStyle};
use crate::types::{truncate_chars, ChatMessage, ToolCategory, ToolStatus};
use crate::ui::chat_feed::{FeedCopyBlock, FeedLines};
use crate::ui::effects::{shimmer_peak_color, shimmer_spans};
use crate::ui::markdown;
use crate::ui::markdown::{LineWrapMeta, RowWrapJoin};
use crate::ui::view::UiView;
use crate::ui::SPINNER_FRAMES;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

pub(super) fn infer_tool_status(msg: &ChatMessage, clean: &str) -> ToolStatus {
    if let Some(st) = msg.tool_status {
        return st;
    }
    if clean.starts_with("Thought") || clean.starts_with("Мысль") {
        ToolStatus::Thought
    } else if clean.starts_with("agy ! ")
        || clean.contains("permission")
        || clean.starts_with("error")
        || clean.starts_with("✗ ")
    {
        ToolStatus::Error
    } else {
        ToolStatus::Success
    }
}

pub(super) fn infer_tool_category(msg: &ChatMessage, clean: &str) -> ToolCategory {
    if let Some(cat) = msg.tool_category {
        return cat;
    }
    let low = clean.to_ascii_lowercase();
    if low.starts_with("thought") || low.starts_with("мысль") {
        ToolCategory::Thought
    } else if low.contains("read ")
        || low.contains("grep")
        || low.contains("find")
        || low.contains("list_dir")
        || low.contains("search")
        || low.contains("view_file")
    {
        ToolCategory::Explore
    } else if low.contains("edit")
        || low.contains("write")
        || low.contains("patch")
        || low.contains("filechange")
    {
        ToolCategory::Edit
    } else if low.contains("run")
        || low.contains("command")
        || low.contains("bash")
        || low.contains("shell")
        || low.contains("exec")
    {
        ToolCategory::Command
    } else {
        ToolCategory::Other
    }
}

pub(super) fn is_tool_group_expanded(view: &UiView<'_>, group_id: &str) -> bool {
    view.expanded_tool_groups
        .get(group_id)
        .copied()
        .unwrap_or(view.show_tool_details)
}

pub(super) fn is_empty_thought_msg(item: &ChatMessage, clean: &str) -> bool {
    if infer_tool_category(item, clean) != ToolCategory::Thought {
        return false;
    }
    let s = clean.trim();
    s.is_empty()
        || s.eq_ignore_ascii_case("thought")
        || s.eq_ignore_ascii_case("мысль")
        || s == "Thought for 0s"
        || s == "Thought for 0с"
}

pub(super) fn tool_group_uses_spinner(
    _tool_style: ToolStyle,
    busy: bool,
    is_active_tail_group: bool,
    group: &[ChatMessage],
) -> bool {
    if !busy {
        return false;
    }
    group.iter().enumerate().any(|(idx, item)| {
        let clean = strip_prefix(&item.content);
        let status = infer_tool_status(item, clean);
        let cat = infer_tool_category(item, clean);
        status == ToolStatus::Running
            || (is_active_tail_group
                && cat == ToolCategory::Thought
                && !is_empty_thought_msg(item, clean)
                && idx + 1 == group.len())
    })
}

pub(super) fn strip_prefix(mut s: &str) -> &str {
    loop {
        if let Some(rest) = s.strip_prefix("agy: ") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix("codex: ") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix("agy $ ") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix("codex $ ") {
            s = rest;
        } else {
            return s;
        }
    }
}

fn tool_status_glyph(status: ToolStatus, spinner_frame: &str, t: &Theme) -> Span<'static> {
    match status {
        ToolStatus::Running => Span::styled(
            format!("{spinner_frame} "),
            Style::default().fg(t.c(&t.warn_color)),
        ),
        ToolStatus::Success => Span::styled("✓ ", Style::default().fg(t.c(&t.ok_color))),
        ToolStatus::Error => Span::styled("✗ ", Style::default().fg(t.c(&t.err_color))),
        ToolStatus::Cancelled => Span::styled("⊘ ", Style::default().fg(t.c(&t.warn_color))),
        ToolStatus::Thought => Span::styled("○ ", Style::default().fg(t.c(&t.muted))),
    }
}

pub(super) fn push_inline_diff_preview(
    out: &mut Vec<Line<'static>>,
    meta_out: &mut Vec<LineWrapMeta>,
    diff: &str,
    content_width: usize,
    t: &Theme,
) {
    let max_preview = 18usize;
    let total = diff.lines().count();
    for raw in diff.lines().take(max_preview) {
        let st = if raw.starts_with("+++") || raw.starts_with("---") || raw.starts_with("diff ") {
            Style::default()
                .fg(t.c(&t.muted))
                .add_modifier(Modifier::BOLD)
        } else if raw.starts_with("@@") {
            Style::default().fg(t.c(&t.accent))
        } else if raw.starts_with('+') {
            Style::default().fg(t.c(&t.ok_color))
        } else if raw.starts_with('-') {
            Style::default().fg(t.c(&t.err_color))
        } else {
            Style::default().fg(t.c(&t.muted))
        };
        out.push(Line::from(Span::styled(
            format!(
                "    {}",
                truncate_chars(raw, content_width.saturating_sub(5))
            ),
            st,
        )));
        meta_out.push(LineWrapMeta::default());
    }
    if total > max_preview {
        out.push(Line::from(Span::styled(
            format!(
                "    … ещё {} строк diff (/diff — все изменения)",
                total - max_preview
            ),
            Style::default().fg(t.c(&t.muted)),
        )));
        meta_out.push(LineWrapMeta::default());
    }
}

impl FeedLines {
    pub(super) fn tools(
        &mut self,
        view: &UiView<'_>,
        content_width: usize,
        group: &[ChatMessage],
        is_active_tail_group: bool,
    ) {
        if group.is_empty() {
            return;
        }
        let t = view.theme;
        let busy = view.busy_label.is_some();
        let spinner_frame = SPINNER_FRAMES[view.spinner_tick % SPINNER_FRAMES.len()];

        let mut real_tools: Vec<(&ChatMessage, &str, ToolStatus)> = Vec::new();
        let mut thoughts: Vec<(&ChatMessage, &str)> = Vec::new();
        for item in group {
            let clean = strip_prefix(&item.content);
            let cat = infer_tool_category(item, clean);
            if cat == ToolCategory::Thought {
                if !is_empty_thought_msg(item, clean) {
                    thoughts.push((item, clean));
                }
            } else {
                real_tools.push((item, clean, infer_tool_status(item, clean)));
            }
        }

        // Pure Thought events are excluded from the tool call count and never show a bogus counter.
        if real_tools.is_empty() {
            if let Some((_, last_thought)) = thoughts.last() {
                let text = truncate_chars(last_thought.trim(), content_width.saturating_sub(2));
                let lead = if busy && is_active_tail_group {
                    Span::styled(
                        format!("{spinner_frame} "),
                        Style::default().fg(t.c(&t.muted)),
                    )
                } else {
                    Span::styled("○ ", Style::default().fg(t.c(&t.muted)))
                };
                self.lines.push(Line::from(vec![
                    lead,
                    Span::styled(text, Style::default().fg(t.c(&t.muted))),
                ]));
                self.line_meta.push(LineWrapMeta::default());
                self.lines.push(Line::from(""));
                self.line_meta.push(LineWrapMeta::default());
            }
            return;
        }

        let group_id = group[0].id.clone();
        let expanded = is_tool_group_expanded(view, &group_id);
        let is_focused = view.focused_tool_group == Some(group_id.as_str());

        let total = real_tools.len();
        let errors = real_tools
            .iter()
            .filter(|(_, _, st)| *st == ToolStatus::Error)
            .count();
        let cancelled = real_tools
            .iter()
            .filter(|(_, _, st)| *st == ToolStatus::Cancelled)
            .count();
        let running_item = if busy {
            real_tools
                .iter()
                .rev()
                .find(|(_, _, st)| *st == ToolStatus::Running)
        } else {
            None
        };

        let chevron = if expanded { "▾" } else { "▸" };
        let lead = if running_item.is_some() {
            spinner_frame
        } else {
            chevron
        };
        let mut suffix_parts: Vec<(String, Style)> = Vec::new();
        if let Some((item, clean, _)) = running_item {
            let active_label = item
                .tool_command
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(clean);
            suffix_parts.push((
                format!(
                    "Выполняется {}",
                    truncate_chars(
                        active_label.trim(),
                        content_width.saturating_sub(28).max(10)
                    )
                ),
                Style::default().fg(t.c(&t.warn_color)),
            ));
        }
        if errors > 0 {
            suffix_parts.push((
                format_error_count(errors),
                Style::default().fg(t.c(&t.err_color)),
            ));
        }
        if cancelled > 0 {
            suffix_parts.push((
                format_cancelled_count(cancelled),
                Style::default().fg(t.c(&t.warn_color)),
            ));
        }

        let base_count = if suffix_parts.is_empty() {
            format_tool_calls_count(total)
        } else {
            format_tool_calls_short(total)
        };
        let header_line_idx = self.lines.len();
        self.tool_group_header = Some((header_line_idx, group_id));

        let focus_bg = is_focused.then(|| t.c(&t.selection_bg));
        let mut hdr_style = if is_focused {
            Style::default()
                .fg(t.c(&t.accent))
                .bg(t.c(&t.selection_bg))
                .add_modifier(Modifier::BOLD)
        } else if running_item.is_some() {
            Style::default().fg(t.c(&t.warn_color))
        } else {
            Style::default().fg(t.c(&t.muted))
        };
        if let Some(bg) = focus_bg {
            hdr_style = hdr_style.bg(bg);
        }

        let mut hdr_spans: Vec<Span<'static>> = Vec::new();
        let lead_style = if running_item.is_some() {
            let st = Style::default().fg(t.c(&t.warn_color));
            match focus_bg {
                Some(bg) => st.bg(bg),
                None => st,
            }
        } else {
            hdr_style
        };
        hdr_spans.push(Span::styled(format!("{lead} "), lead_style));

        let mut used_w = 2usize;
        if running_item.is_some() && !is_focused {
            let base_clip = truncate_chars(&base_count, content_width.saturating_sub(used_w));
            used_w += base_clip.width();
            hdr_spans.extend(shimmer_spans(
                &base_clip,
                view.spinner_tick,
                t.c(&t.muted),
                shimmer_peak_color(t),
                focus_bg,
                false,
            ));
        } else {
            let base_clip = truncate_chars(&base_count, content_width.saturating_sub(used_w));
            used_w += base_clip.width();
            let text_style = if is_focused {
                hdr_style
            } else {
                let st = Style::default().fg(t.c(&t.text));
                match focus_bg {
                    Some(bg) => st.bg(bg),
                    None => st,
                }
            };
            hdr_spans.push(Span::styled(base_clip, text_style));
        }

        let sep_style = match focus_bg {
            Some(bg) => Style::default().fg(t.c(&t.muted)).bg(bg),
            None => Style::default().fg(t.c(&t.muted)),
        };
        for (part, mut p_style) in suffix_parts {
            if used_w + 3 >= content_width {
                break;
            }
            if let Some(bg) = focus_bg {
                p_style = p_style.bg(bg);
            }
            let rem = content_width.saturating_sub(used_w + 3);
            let clipped = truncate_chars(&part, rem);
            if clipped.is_empty() {
                break;
            }
            used_w += 3 + clipped.width();
            hdr_spans.push(Span::styled(" · ", sep_style));
            hdr_spans.push(Span::styled(clipped, p_style));
        }
        if is_focused && used_w < content_width {
            hdr_spans.push(Span::styled(
                " ".repeat(content_width - used_w),
                Style::default().bg(t.c(&t.selection_bg)),
            ));
        }

        self.lines.push(Line::from(hdr_spans));
        self.line_meta.push(LineWrapMeta {
            join_prev: RowWrapJoin::Newline,
            cont_prefix_cols: 0,
            lead_skip_cols: 2,
        });

        if expanded {
            for (item, clean, status) in real_tools {
                let item_line_start = self.lines.len();
                let glyph = tool_status_glyph(status, spinner_frame, t);
                let text_style = match status {
                    ToolStatus::Error => Style::default().fg(t.c(&t.err_color)),
                    ToolStatus::Cancelled => Style::default().fg(t.c(&t.warn_color)),
                    ToolStatus::Thought => Style::default().fg(t.c(&t.muted)),
                    ToolStatus::Running => Style::default().fg(t.c(&t.warn_color)),
                    ToolStatus::Success => Style::default().fg(t.c(&t.tool_color)),
                };
                let head_text = if let Some(ref name) = item.tool_name {
                    let clean_l = clean.to_ascii_lowercase();
                    let name_l = name.to_ascii_lowercase();
                    if clean_l.starts_with(&name_l) || clean.contains(name.as_str()) {
                        clean.to_string()
                    } else {
                        format!("{name} · {clean}")
                    }
                } else {
                    clean.to_string()
                };
                let wrap_w = content_width.saturating_sub(4).max(8);
                for (w_i, (part, join)) in markdown::wrap_plain_with_joins(&head_text, wrap_w)
                    .into_iter()
                    .enumerate()
                {
                    if w_i == 0 {
                        self.lines.push(Line::from(vec![
                            Span::raw("  "),
                            glyph.clone(),
                            Span::styled(part, text_style),
                        ]));
                        self.line_meta.push(LineWrapMeta {
                            join_prev: RowWrapJoin::Newline,
                            cont_prefix_cols: 0,
                            lead_skip_cols: 4,
                        });
                    } else {
                        self.lines.push(Line::from(vec![
                            Span::raw("    "),
                            Span::styled(part, text_style),
                        ]));
                        self.line_meta.push(LineWrapMeta {
                            join_prev: join,
                            cont_prefix_cols: 4,
                            lead_skip_cols: 4,
                        });
                    }
                }

                if let Some(ref cmd) = item.tool_command {
                    let cmd_trim = cmd.trim();
                    if !cmd_trim.is_empty() && !head_text.contains(cmd_trim) {
                        self.lines.push(Line::from(vec![
                            Span::raw("    "),
                            Span::styled("$ ", Style::default().fg(t.c(&t.warn_color))),
                            Span::styled(
                                truncate_chars(cmd_trim, content_width.saturating_sub(6)),
                                Style::default().fg(t.c(&t.muted)),
                            ),
                        ]));
                        self.line_meta.push(LineWrapMeta::default());
                    }
                }

                if !item.tool_files.is_empty() {
                    let files_str = format!("Файлы: {}", item.tool_files.join(", "));
                    self.lines.push(Line::from(vec![
                        Span::raw("    "),
                        Span::styled(
                            truncate_chars(&files_str, content_width.saturating_sub(4)),
                            Style::default().fg(t.c(&t.muted)),
                        ),
                    ]));
                    self.line_meta.push(LineWrapMeta::default());
                }

                if let Some(ref out) = item.tool_output {
                    let out_lines: Vec<&str> = out.lines().collect();
                    let preview_limit = 6usize;
                    for raw in out_lines.iter().take(preview_limit) {
                        self.lines.push(Line::from(vec![
                            Span::raw("    "),
                            Span::styled(
                                truncate_chars(raw, content_width.saturating_sub(4)),
                                Style::default().fg(t.c(&t.muted)),
                            ),
                        ]));
                        self.line_meta.push(LineWrapMeta::default());
                    }
                    if out_lines.len() > preview_limit {
                        self.lines.push(Line::from(Span::styled(
                            format!("    … ещё {} строк вывода", out_lines.len() - preview_limit),
                            Style::default().fg(t.c(&t.muted)),
                        )));
                        self.line_meta.push(LineWrapMeta::default());
                    }
                    self.all_copy_blocks.push(FeedCopyBlock {
                        start_line: item_line_start,
                        end_line: self.lines.len().saturating_sub(1),
                        btn_line: item_line_start,
                        btn_col_start: 0,
                        btn_col_end: 0,
                        text: out.clone(),
                        label: "вывод",
                    });
                }

                if let Some(ref err) = item.tool_error {
                    let err_txt = format!("Ошибка: {err}");
                    for (part, join) in markdown::wrap_plain_with_joins(&err_txt, wrap_w) {
                        self.lines.push(Line::from(vec![
                            Span::raw("    "),
                            Span::styled(part, Style::default().fg(t.c(&t.err_color))),
                        ]));
                        self.line_meta.push(LineWrapMeta {
                            join_prev: join,
                            cont_prefix_cols: 4,
                            lead_skip_cols: 4,
                        });
                    }
                }

                if let Some(ref diff) = item.tool_diff {
                    let diff_start = self.lines.len();
                    push_inline_diff_preview(
                        &mut self.lines,
                        &mut self.line_meta,
                        diff,
                        content_width,
                        t,
                    );
                    self.all_copy_blocks.push(FeedCopyBlock {
                        start_line: diff_start,
                        end_line: self.lines.len().saturating_sub(1),
                        btn_line: diff_start,
                        btn_col_start: 0,
                        btn_col_end: 0,
                        text: diff.clone(),
                        label: "diff",
                    });
                }
            }
        }

        self.lines.push(Line::from(""));
        self.line_meta.push(LineWrapMeta::default());
    }
}
