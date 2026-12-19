use crate::theme::{ThemePreset, UserMessageStyle};
use crate::types::{truncate_chars, AgentKind, ChatMessage, MessageRole};
use crate::ui::cache::MarkdownRenderCache;
use crate::ui::chat_feed::{DotAnchor, FeedCopyBlock, FeedLines};
use crate::ui::markdown;
use crate::ui::markdown::{CodeBlockSpan, LineWrapMeta, LinkSpan, RowWrapJoin};
use crate::ui::view::UiView;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

fn pad_surface_line(
    mut spans: Vec<Span<'static>>,
    target_w: usize,
    surface_bg: ratatui::style::Color,
) -> Line<'static> {
    let used: usize = spans.iter().map(|s| s.content.width()).sum();
    for s in &mut spans {
        s.style = s.style.bg(surface_bg);
    }
    if used < target_w {
        spans.push(Span::styled(
            " ".repeat(target_w - used),
            Style::default().bg(surface_bg),
        ));
    }
    Line::from(spans)
}

fn push_offset_links(
    links: &[LinkSpan],
    base_line: usize,
    col_offset: usize,
    link_id_base: &mut usize,
    all_links: &mut Vec<LinkSpan>,
) {
    let mut max_local_id = 0usize;
    for l_link in links {
        max_local_id = max_local_id.max(l_link.link_id);
        let mut adjusted = l_link.clone();
        adjusted.line_idx += base_line;
        adjusted.start_col += col_offset;
        adjusted.end_col += col_offset;
        adjusted.link_id += *link_id_base;
        all_links.push(adjusted);
    }
    if max_local_id > 0 {
        *link_id_base += max_local_id + 1;
    }
}

fn push_offset_code_blocks(
    blocks: &[CodeBlockSpan],
    base_line: usize,
    col_offset: usize,
    out: &mut Vec<FeedCopyBlock>,
) {
    for cb in blocks {
        out.push(FeedCopyBlock {
            start_line: cb.start_line + base_line,
            end_line: cb.end_line + base_line,
            btn_line: cb.header_line + base_line,
            btn_col_start: cb.copy_btn_start + col_offset,
            btn_col_end: cb.copy_btn_end + col_offset,
            text: cb.code.clone(),
            label: "код",
        });
    }
}

impl FeedLines {
    pub(super) fn build(
        view: &UiView<'_>,
        content_width: usize,
        cache: &mut MarkdownRenderCache,
    ) -> Self {
        let t = view.theme;
        let mut feed = Self {
            next_link_id_base: 1,
            ..Self::default()
        };
        let msgs = &view.thread.messages;
        let mut msg_idx = 0usize;
        while msg_idx < msgs.len() {
            let msg = &msgs[msg_idx];
            match &msg.role {
                MessageRole::User => feed.user(view, content_width, msg),
                MessageRole::Assistant(agent) => {
                    feed.assistant(view, content_width, msg, agent, cache)
                }
                MessageRole::Tool(_) => {
                    let group_start = msg_idx;
                    while msg_idx < msgs.len() && matches!(msgs[msg_idx].role, MessageRole::Tool(_))
                    {
                        msg_idx += 1;
                    }
                    let group = &msgs[group_start..msg_idx];
                    let is_active_tail_group = view.busy_label.is_some()
                        && msgs[msg_idx..].iter().all(|m| {
                            matches!(m.role, MessageRole::Assistant(_))
                                && m.content.trim().is_empty()
                        });

                    feed.tools(view, content_width, group, is_active_tail_group);
                    continue;
                }
                MessageRole::OrchStep { from, to, phase } => {
                    let text = format!(
                        "── {} Оркестратор: {} → {} · {} ──",
                        t.orch_icon,
                        from.label(),
                        to.label(),
                        phase
                    );
                    for (part, join) in markdown::wrap_plain_with_joins(&text, content_width) {
                        feed.lines.push(Line::from(Span::styled(
                            part,
                            Style::default()
                                .fg(t.c(&t.orch_color))
                                .add_modifier(Modifier::BOLD),
                        )));
                        feed.line_meta.push(LineWrapMeta {
                            join_prev: join,
                            cont_prefix_cols: 0,
                            lead_skip_cols: 0,
                        });
                    }
                }

                MessageRole::Bash { command, exit_code } => {
                    feed.bash(view, content_width, msg, command, *exit_code)
                }
                MessageRole::System => {
                    for (s_i, (part, join)) in markdown::wrap_plain_with_joins(
                        &format!("• {}", msg.content),
                        content_width,
                    )
                    .into_iter()
                    .enumerate()
                    {
                        feed.lines.push(Line::from(Span::styled(
                            part,
                            Style::default().fg(t.c(&t.muted)),
                        )));
                        feed.line_meta.push(LineWrapMeta {
                            join_prev: if s_i == 0 { RowWrapJoin::Newline } else { join },
                            cont_prefix_cols: 0,
                            lead_skip_cols: 0,
                        });
                    }
                }
            }

            msg_idx += 1;
        }
        feed
    }

    fn user(&mut self, view: &UiView<'_>, content_width: usize, msg: &ChatMessage) {
        let t = view.theme;
        let agy_flush = t.preset == ThemePreset::Agy;
        let strip = t.user_msg_style == UserMessageStyle::Strip;
        let msg_bg = if strip { t.c(&t.surface) } else { t.c(&t.bg) };
        let chevron = Span::styled(
            if strip { "› " } else { "> " },
            Style::default()
                .fg(if strip {
                    t.c(&t.muted)
                } else {
                    t.c(&t.user_color)
                })
                .bg(msg_bg)
                .add_modifier(Modifier::BOLD),
        );
        let user_w = content_width.saturating_sub(2).max(8);
        let text_style = Style::default().fg(if agy_flush {
            t.c(&t.user_color)
        } else {
            t.c(&t.text)
        });
        let push_row = |out: &mut Vec<Line<'static>>,
                        meta_out: &mut Vec<LineWrapMeta>,
                        row_spans: Vec<Span<'static>>,
                        meta: LineWrapMeta| {
            if strip {
                out.push(pad_surface_line(row_spans, content_width, msg_bg));
            } else {
                out.push(Line::from(row_spans));
            }
            meta_out.push(meta);
        };
        if msg.content.trim().is_empty() {
            push_row(
                &mut self.lines,
                &mut self.line_meta,
                vec![chevron],
                LineWrapMeta {
                    join_prev: RowWrapJoin::Newline,
                    cont_prefix_cols: 0,
                    lead_skip_cols: 2,
                },
            );
        } else {
            let mut first_visual = true;
            for raw_line in msg.content.split('\n') {
                for (seg_i, (part, join)) in markdown::wrap_plain_with_joins(raw_line, user_w)
                    .into_iter()
                    .enumerate()
                {
                    let prefix = if first_visual {
                        chevron.clone()
                    } else {
                        Span::styled("  ", Style::default().bg(msg_bg))
                    };
                    first_visual = false;
                    let meta = LineWrapMeta {
                        join_prev: if seg_i == 0 {
                            RowWrapJoin::Newline
                        } else {
                            join
                        },
                        cont_prefix_cols: if seg_i == 0 { 0 } else { 2 },
                        lead_skip_cols: 2,
                    };
                    push_row(
                        &mut self.lines,
                        &mut self.line_meta,
                        vec![prefix, Span::styled(part, text_style.bg(msg_bg))],
                        meta,
                    );
                }
            }
        }
        if !msg.images.is_empty() {
            let names: Vec<String> = msg
                .images
                .iter()
                .map(|p| {
                    std::path::Path::new(p)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(p)
                        .to_string()
                })
                .collect();
            for part in markdown::wrap_plain(&format!("  🖼 {}", names.join(" · ")), content_width)
            {
                push_row(
                    &mut self.lines,
                    &mut self.line_meta,
                    vec![Span::styled(part, Style::default().fg(t.c(&t.accent)))],
                    LineWrapMeta::default(),
                );
            }
        }
        self.lines.push(Line::from(""));
        self.line_meta.push(LineWrapMeta::default());
    }

    fn assistant(
        &mut self,
        view: &UiView<'_>,
        content_width: usize,
        msg: &ChatMessage,
        agent: &AgentKind,
        cache: &mut MarkdownRenderCache,
    ) {
        let t = view.theme;
        let reply_width = content_width.saturating_sub(2).max(10);
        let agy_flush = t.preset == ThemePreset::Agy;
        let dot_color = match agent {
            AgentKind::Gemini => t.c(&t.gemini_color),
            AgentKind::Gpt => t.c(&t.gpt_color),
        };
        let dot_span = Span::styled(
            "• ",
            Style::default().fg(dot_color).add_modifier(Modifier::BOLD),
        );
        let line_idx = self.lines.len();
        let time_str = msg
            .timestamp
            .with_timezone(&chrono::Local)
            .format("%H:%M")
            .to_string();

        self.dot_anchors.push(DotAnchor {
            line_idx,
            agent: *agent,
            model: msg.model.clone(),
            time_str: time_str.clone(),
            response_secs: msg.response_secs,
            tokens_per_sec: msg.tokens_per_sec,
        });

        let asst_width = if agy_flush {
            content_width
        } else {
            reply_width
        };
        let asst_col_off = if agy_flush { 0 } else { 2 };
        let rich = cache.get_or_render(&msg.id, &msg.content, asst_width, t);
        let base_line = self.lines.len();
        push_offset_links(
            &rich.links,
            base_line,
            asst_col_off,
            &mut self.next_link_id_base,
            &mut self.all_links,
        );
        push_offset_code_blocks(
            &rich.code_blocks,
            base_line,
            asst_col_off,
            &mut self.all_copy_blocks,
        );
        if rich.lines.is_empty() {
            if !agy_flush {
                self.lines.push(Line::from(vec![dot_span]));
                self.line_meta.push(LineWrapMeta {
                    join_prev: RowWrapJoin::Newline,
                    cont_prefix_cols: 0,
                    lead_skip_cols: 2,
                });
            }
        } else if agy_flush {
            for (i, l) in rich.lines.iter().enumerate() {
                self.lines.push(l.clone());
                self.line_meta
                    .push(rich.line_meta.get(i).copied().unwrap_or_default());
            }
        } else {
            for (idx, l) in rich.lines.iter().enumerate() {
                let mut row_spans = if idx == 0 {
                    vec![dot_span.clone()]
                } else {
                    vec![Span::raw("  ")]
                };
                row_spans.extend(l.spans.iter().cloned());
                self.lines.push(Line::from(row_spans));
                let mut meta = rich.line_meta.get(idx).copied().unwrap_or_default();
                meta.lead_skip_cols = 2;
                if idx > 0 {
                    meta.cont_prefix_cols += 2;
                }
                self.line_meta.push(meta);
            }
        }

        if view.config.show_response_stats
            && (!msg.content.trim().is_empty()
                || msg.response_secs.is_some()
                || msg.tokens_per_sec.is_some())
        {
            let lead = if agy_flush { "" } else { "  " };
            let mut stats = format!("{lead}{time_str}");
            if let Some(secs) = msg.response_secs {
                stats.push_str(&format!(" · {secs:.1}s"));
            }
            if let Some(tps) = msg.tokens_per_sec {
                stats.push_str(&format!(" · {tps:.1} tok/s"));
            }
            self.lines.push(Line::from(Span::styled(
                stats,
                Style::default().fg(t.c(&t.muted)),
            )));
            self.line_meta.push(LineWrapMeta::default());
        }
        self.lines.push(Line::from(""));
        self.line_meta.push(LineWrapMeta::default());
    }

    fn bash(
        &mut self,
        view: &UiView<'_>,
        content_width: usize,
        msg: &ChatMessage,
        command: &str,
        exit_code: Option<i32>,
    ) {
        let t = view.theme;
        let bash_line_start = self.lines.len();
        let (badge, badge_color) = match exit_code {
            Some(0) => (" ✓ 0".to_string(), t.c(&t.ok_color)),
            Some(code) => (format!(" ✗ {code}"), t.c(&t.err_color)),
            None => (" …".to_string(), t.c(&t.muted)),
        };
        let time_part = msg
            .response_secs
            .map(|s| format!(" · {s:.1}s"))
            .unwrap_or_default();
        let copy_btn = "[Копировать]";
        let cmd_budget = content_width
            .saturating_sub(2 + badge.width() + time_part.width() + 1 + copy_btn.width())
            .max(8);
        let trunc_cmd = truncate_chars(command, cmd_budget);
        let btn_col_start = 2 + trunc_cmd.width() + badge.width() + time_part.width() + 1;
        let btn_col_end = btn_col_start + copy_btn.width();
        let mut header = vec![
            Span::styled(
                "$ ",
                Style::default()
                    .fg(t.c(&t.warn_color))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                trunc_cmd,
                Style::default()
                    .fg(t.c(&t.text))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(badge, Style::default().fg(badge_color)),
        ];
        if !time_part.is_empty() {
            header.push(Span::styled(time_part, Style::default().fg(t.c(&t.muted))));
        }
        header.push(Span::raw(" "));
        header.push(Span::styled(
            copy_btn,
            Style::default()
                .fg(t.c(&t.accent))
                .add_modifier(Modifier::BOLD),
        ));
        self.lines.push(Line::from(header));
        self.line_meta.push(LineWrapMeta::default());

        if !msg.content.trim().is_empty() {
            let out_border = Style::default().fg(t.c(&t.code_border));
            let out_style = Style::default().fg(t.c(&t.code_fg)).bg(t.c(&t.code_bg));
            for raw_line in msg.content.lines() {
                for (w_i, (wrapped, join)) in
                    markdown::wrap_plain_with_joins(raw_line, content_width.saturating_sub(3))
                        .into_iter()
                        .enumerate()
                {
                    self.lines.push(Line::from(vec![
                        Span::styled("│ ", out_border),
                        Span::styled(wrapped, out_style),
                    ]));
                    self.line_meta.push(LineWrapMeta {
                        join_prev: if w_i == 0 { RowWrapJoin::Newline } else { join },
                        cont_prefix_cols: if w_i == 0 { 0 } else { 2 },
                        lead_skip_cols: 0,
                    });
                }
            }
        }
        let bash_line_end = self.lines.len().saturating_sub(1);
        let copy_payload = if msg.content.trim().is_empty() {
            command.to_owned()
        } else {
            format!("$ {command}\n{}", msg.content.trim_end())
        };
        self.all_copy_blocks.push(FeedCopyBlock {
            start_line: bash_line_start,
            end_line: bash_line_end,
            btn_line: bash_line_start,
            btn_col_start,
            btn_col_end,
            text: copy_payload,
            label: "bash",
        });
        self.lines.push(Line::from(""));
        self.line_meta.push(LineWrapMeta::default());
    }
}
