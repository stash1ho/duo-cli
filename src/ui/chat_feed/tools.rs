use crate::theme::{Theme, ToolStyle};
use crate::types::{truncate_chars, ChatMessage, ToolCategory, ToolStatus};
use crate::ui::chat_feed::FeedLines;
use crate::ui::markdown;
use crate::ui::markdown::{LineWrapMeta, RowWrapJoin};
use crate::ui::view::UiView;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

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

pub(super) fn tool_dot_span(status: ToolStatus, t: &Theme) -> Span<'static> {
    match status {
        ToolStatus::Running => Span::styled("● ", Style::default().fg(t.c(&t.warn_color))),
        ToolStatus::Success => Span::styled("● ", Style::default().fg(t.c(&t.ok_color))),
        ToolStatus::Error => Span::styled("● ", Style::default().fg(t.c(&t.err_color))),
        ToolStatus::Thought => Span::styled("○ ", Style::default().fg(t.c(&t.muted))),
    }
}

pub(super) fn tool_group_uses_spinner(
    tool_style: ToolStyle,
    busy: bool,
    is_active_tail_group: bool,
    group: &[ChatMessage],
) -> bool {
    if tool_style != ToolStyle::Agy || !busy {
        return false;
    }
    group.iter().enumerate().any(|(idx, item)| {
        let clean = strip_prefix(&item.content);
        let status = infer_tool_status(item, clean);
        let cat = infer_tool_category(item, clean);
        status == ToolStatus::Running
            || (is_active_tail_group && cat == ToolCategory::Thought && idx + 1 == group.len())
    })
}

pub(super) fn strip_prefix(mut s: &str) -> &str {
    loop {
        if let Some(rest) = s.strip_prefix("agy: ") {
            s = rest;
        } else if let Some(rest) = s.strip_prefix("codex: ") {
            s = rest;
        } else {
            return s;
        }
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
                "    … ещё {} строк diff (/diff или Ctrl+D — весь diff)",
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
        active: bool,
    ) {
        match view.theme.tool_style {
            ToolStyle::Agy => self.agy_tools(view, content_width, group, active),
            ToolStyle::Tree => self.tree_tools(view, content_width, group),
            ToolStyle::Detailed => self.detailed_tools(view, content_width, group),
        }
    }

    fn tree_tools(&mut self, view: &UiView<'_>, content_width: usize, group: &[ChatMessage]) {
        let t = view.theme;
        let only_explore = group
            .iter()
            .all(|m| infer_tool_category(m, strip_prefix(&m.content)) == ToolCategory::Explore);
        let header = if only_explore {
            format!("• Изучено ({})", group.len())
        } else {
            format!("• Действия ({})", group.len())
        };
        self.lines.push(Line::from(Span::styled(
            header,
            Style::default()
                .fg(t.c(&t.muted))
                .add_modifier(Modifier::BOLD),
        )));
        self.line_meta.push(LineWrapMeta::default());

        let show_all = view.show_tool_details || group.len() <= 3;
        let render_item =
            |out: &mut Vec<Line<'static>>, meta_out: &mut Vec<LineWrapMeta>, item: &ChatMessage| {
                let clean_item = strip_prefix(&item.content);
                let status = infer_tool_status(item, clean_item);
                let st = match status {
                    ToolStatus::Error => Style::default().fg(t.c(&t.err_color)),
                    ToolStatus::Thought => Style::default().fg(t.c(&t.muted)),
                    ToolStatus::Running => Style::default().fg(t.c(&t.warn_color)),
                    ToolStatus::Success => Style::default().fg(t.c(&t.tool_color)),
                };
                let dot = tool_dot_span(status, t);
                for (i, (part, join)) in
                    markdown::wrap_plain_with_joins(clean_item, content_width.saturating_sub(6))
                        .into_iter()
                        .enumerate()
                {
                    if i == 0 {
                        out.push(Line::from(vec![
                            Span::styled("  └ ", Style::default().fg(t.c(&t.muted))),
                            dot.clone(),
                            Span::styled(part, st),
                        ]));
                        meta_out.push(LineWrapMeta {
                            join_prev: RowWrapJoin::Newline,
                            cont_prefix_cols: 0,
                            lead_skip_cols: 6,
                        });
                    } else {
                        out.push(Line::from(vec![
                            Span::styled("      ", Style::default().fg(t.c(&t.muted))),
                            Span::styled(part, st),
                        ]));
                        meta_out.push(LineWrapMeta {
                            join_prev: join,
                            cont_prefix_cols: 6,
                            lead_skip_cols: 6,
                        });
                    }
                }
                if let Some(ref diff) = item.tool_diff {
                    if view.show_tool_details {
                        push_inline_diff_preview(out, meta_out, diff, content_width, t);
                    }
                }
            };

        if show_all {
            for item in group {
                render_item(&mut self.lines, &mut self.line_meta, item);
            }
        } else {
            render_item(&mut self.lines, &mut self.line_meta, &group[0]);
            render_item(&mut self.lines, &mut self.line_meta, &group[1]);
            let hidden = group.len() - 3;
            self.lines.push(Line::from(Span::styled(
                format!("    … ещё {hidden} (Ctrl+T — показать все)"),
                Style::default().fg(t.c(&t.muted)),
            )));
            self.line_meta.push(LineWrapMeta::default());
            render_item(
                &mut self.lines,
                &mut self.line_meta,
                &group[group.len() - 1],
            );
        }
        self.lines.push(Line::from(""));
        self.line_meta.push(LineWrapMeta::default());
    }

    fn detailed_tools(&mut self, view: &UiView<'_>, content_width: usize, group: &[ChatMessage]) {
        let t = view.theme;
        for item in group {
            let clean_item = strip_prefix(&item.content);
            let status = infer_tool_status(item, clean_item);
            let cat = infer_tool_category(item, clean_item);
            let tag = match cat {
                ToolCategory::Thought => "[thought] ",
                ToolCategory::Explore => "[explore] ",
                ToolCategory::Command => "[run] ",
                ToolCategory::Edit => "[edit] ",
                ToolCategory::Other => "[tool] ",
            };
            let st = match status {
                ToolStatus::Error => Style::default().fg(t.c(&t.err_color)),
                ToolStatus::Thought => Style::default().fg(t.c(&t.muted)),
                ToolStatus::Running => Style::default().fg(t.c(&t.warn_color)),
                ToolStatus::Success => Style::default().fg(t.c(&t.tool_color)),
            };
            let dot = tool_dot_span(status, t);
            let full_text = format!("{tag}{clean_item}");
            for (i, (part, join)) in
                markdown::wrap_plain_with_joins(&full_text, content_width.saturating_sub(2))
                    .into_iter()
                    .enumerate()
            {
                let prefix = if i == 0 { dot.clone() } else { Span::raw("  ") };
                self.lines
                    .push(Line::from(vec![prefix, Span::styled(part, st)]));
                self.line_meta.push(LineWrapMeta {
                    join_prev: if i == 0 { RowWrapJoin::Newline } else { join },
                    cont_prefix_cols: if i == 0 { 0 } else { 2 },
                    lead_skip_cols: 2,
                });
            }
            if let Some(ref diff) = item.tool_diff {
                push_inline_diff_preview(
                    &mut self.lines,
                    &mut self.line_meta,
                    diff,
                    content_width,
                    t,
                );
            }
        }
        self.lines.push(Line::from(""));
        self.line_meta.push(LineWrapMeta::default());
    }
}
