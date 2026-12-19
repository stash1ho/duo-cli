use super::tools::*;
use super::*;
impl FeedLines {
    pub(super) fn agy_tools(
        &mut self,
        view: &UiView<'_>,
        content_width: usize,
        group: &[ChatMessage],
        is_active_tail_group: bool,
    ) {
        let t = view.theme;
        struct AgyFeedRow {
            status: ToolStatus,
            cat: ToolCategory,
            count: usize,
            rows: Vec<(Line<'static>, LineWrapMeta)>,
        }
        let mut agy_rows: Vec<AgyFeedRow> = Vec::new();
        let spinner_frame = SPINNER_FRAMES[view.spinner_tick % SPINNER_FRAMES.len()];
        let peak_color = shimmer_peak_color(t);
        let mut idx = 0usize;
        while idx < group.len() {
            let item = &group[idx];
            let clean = strip_prefix(&item.content);
            let status = infer_tool_status(item, clean);
            let cat = infer_tool_category(item, clean);
            let groupable = matches!(
                cat,
                ToolCategory::Explore | ToolCategory::Command | ToolCategory::Edit
            ) && status != ToolStatus::Error
                && !view.show_tool_details;

            if groupable {
                let run_start = idx;
                let mut run_status = status;
                while idx < group.len() {
                    let next = &group[idx];
                    let nc = strip_prefix(&next.content);
                    let nst = infer_tool_status(next, nc);
                    let ncat = infer_tool_category(next, nc);
                    if ncat != cat || nst == ToolStatus::Error {
                        break;
                    }
                    if nst == ToolStatus::Running {
                        run_status = ToolStatus::Running;
                    }
                    idx += 1;
                }
                let run = &group[run_start..idx];
                let count = run.len();
                let verb = match (cat, run_status == ToolStatus::Running) {
                    (ToolCategory::Explore, true) => "Exploring",
                    (ToolCategory::Explore, false) => "Explored",
                    (ToolCategory::Command, true) => "Running",
                    (ToolCategory::Command, false) => "Ran",
                    (ToolCategory::Edit, true) => "Editing",
                    (ToolCategory::Edit, false) => "Edited",
                    (_, true) => "Running",
                    (_, false) => "Actions",
                };
                let unit = match cat {
                    ToolCategory::Explore => {
                        if count == 1 {
                            "file"
                        } else {
                            "files"
                        }
                    }
                    ToolCategory::Command => {
                        if count == 1 {
                            "command"
                        } else {
                            "commands"
                        }
                    }
                    ToolCategory::Edit => {
                        if count == 1 {
                            "file"
                        } else {
                            "files"
                        }
                    }
                    _ => "",
                };
                let mut targets: Vec<String> = Vec::new();
                for r in run {
                    let rc = strip_prefix(&r.content);
                    let raw_t = r
                        .tool_target
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(rc);
                    let short_t = std::path::Path::new(raw_t)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .filter(|_| raw_t.contains('/') && !raw_t.contains(' '))
                        .unwrap_or(raw_t);
                    let clipped = truncate_chars(short_t, 28);
                    if !clipped.is_empty() && !targets.contains(&clipped) {
                        targets.push(clipped);
                    }
                    if targets.len() >= 3 {
                        break;
                    }
                }
                let count_noun = if unit.is_empty() {
                    format!(" {count}")
                } else {
                    format!(" {count} {unit}")
                };
                let tail = if targets.is_empty() {
                    String::new()
                } else {
                    let extra = count.saturating_sub(targets.len());
                    if extra > 0 && cat == ToolCategory::Command {
                        format!(" (+{extra} · {})", targets.join(", "))
                    } else {
                        format!(" ({})", targets.join(", "))
                    }
                };
                let budget = content_width.saturating_sub(2);
                let head_w = verb.width() + count_noun.width();
                let tail_budget = budget.saturating_sub(head_w);
                let clipped_tail = if tail_budget > 3 && !tail.is_empty() {
                    truncate_chars(&tail, tail_budget)
                } else {
                    String::new()
                };

                let mut spans = if run_status == ToolStatus::Running && view.busy_label.is_some() {
                    let mut out_s = vec![Span::styled(
                        format!("{spinner_frame} "),
                        Style::default().fg(t.c(&t.warn_color)),
                    )];
                    let full = format!("{verb}{count_noun}{clipped_tail}");
                    out_s.extend(shimmer_spans(
                        &truncate_chars(&full, budget),
                        view.spinner_tick,
                        t.c(&t.muted),
                        peak_color,
                        None,
                        false,
                    ));
                    out_s
                } else {
                    let dot = tool_dot_span(run_status, t);
                    let mut out_s = vec![
                        dot,
                        Span::styled(verb, Style::default().fg(t.c(&t.warn_color))),
                        Span::styled(count_noun, Style::default().fg(t.c(&t.text))),
                    ];
                    if !clipped_tail.is_empty() {
                        out_s.push(Span::styled(
                            clipped_tail,
                            Style::default().fg(t.c(&t.muted)),
                        ));
                    }
                    out_s
                };
                if spans.is_empty() {
                    spans.push(Span::raw(""));
                }
                agy_rows.push(AgyFeedRow {
                    status: run_status,
                    cat,
                    count,
                    rows: vec![(
                        Line::from(spans),
                        LineWrapMeta {
                            join_prev: RowWrapJoin::Newline,
                            cont_prefix_cols: 0,
                            lead_skip_cols: 2,
                        },
                    )],
                });
            } else {
                let is_active_item = is_active_tail_group
                    && (status == ToolStatus::Running
                        || (cat == ToolCategory::Thought && idx + 1 == group.len()));
                let dot = if is_active_item {
                    Span::styled(
                        format!("{spinner_frame} "),
                        Style::default().fg(t.c(&t.warn_color)),
                    )
                } else {
                    tool_dot_span(status, t)
                };
                let text_style = match status {
                    ToolStatus::Error => Style::default().fg(t.c(&t.err_color)),
                    ToolStatus::Thought => Style::default().fg(t.c(&t.muted)),
                    ToolStatus::Running => Style::default().fg(t.c(&t.warn_color)),
                    ToolStatus::Success => Style::default().fg(t.c(&t.tool_color)),
                };
                let mut row_items: Vec<(Line<'static>, LineWrapMeta)> = Vec::new();
                if view.show_tool_details {
                    for (w_i, (part, join)) in
                        markdown::wrap_plain_with_joins(clean, content_width.saturating_sub(2))
                            .into_iter()
                            .enumerate()
                    {
                        let prefix = if w_i == 0 {
                            dot.clone()
                        } else {
                            Span::raw("  ")
                        };
                        let mut spans = vec![prefix];
                        if is_active_item {
                            spans.extend(shimmer_spans(
                                &part,
                                view.spinner_tick,
                                t.c(&t.muted),
                                peak_color,
                                None,
                                false,
                            ));
                        } else {
                            spans.push(Span::styled(part, text_style));
                        }
                        row_items.push((
                            Line::from(spans),
                            LineWrapMeta {
                                join_prev: if w_i == 0 { RowWrapJoin::Newline } else { join },
                                cont_prefix_cols: if w_i == 0 { 0 } else { 2 },
                                lead_skip_cols: 2,
                            },
                        ));
                    }
                    if let Some(ref diff) = item.tool_diff {
                        let mut d_lines = Vec::new();
                        let mut d_meta = Vec::new();
                        push_inline_diff_preview(&mut d_lines, &mut d_meta, diff, content_width, t);
                        for (dl, dm) in d_lines.into_iter().zip(d_meta) {
                            row_items.push((dl, dm));
                        }
                    }
                } else {
                    let err_hint = if status == ToolStatus::Error {
                        " (Ctrl+T — детали)"
                    } else {
                        ""
                    };
                    let budget = content_width.saturating_sub(2 + err_hint.width()).max(8);
                    let trunc = truncate_chars(clean, budget);
                    let mut spans = vec![dot];
                    if is_active_item {
                        spans.extend(shimmer_spans(
                            &trunc,
                            view.spinner_tick,
                            t.c(&t.muted),
                            peak_color,
                            None,
                            false,
                        ));
                    } else {
                        spans.push(Span::styled(trunc, text_style));
                    }
                    if !err_hint.is_empty() {
                        spans.push(Span::styled(err_hint, Style::default().fg(t.c(&t.muted))));
                    }
                    row_items.push((
                        Line::from(spans),
                        LineWrapMeta {
                            join_prev: RowWrapJoin::Newline,
                            cont_prefix_cols: 0,
                            lead_skip_cols: 2,
                        },
                    ));
                }
                agy_rows.push(AgyFeedRow {
                    status,
                    cat,
                    count: 1,
                    rows: row_items,
                });
                idx += 1;
            }
        }

        if view.show_tool_details || agy_rows.len() <= 5 {
            for r in agy_rows {
                for (line, meta) in r.rows {
                    self.lines.push(line);
                    self.line_meta.push(meta);
                }
            }
        } else {
            for r in &agy_rows[..2] {
                for (line, meta) in &r.rows {
                    self.lines.push(line.clone());
                    self.line_meta.push(*meta);
                }
            }
            let len = agy_rows.len();
            let mut total_hidden = 0usize;
            let mut reads = 0usize;
            let mut edits = 0usize;
            let mut commands = 0usize;
            let mut other = 0usize;
            let mut failed = 0usize;
            for r in &agy_rows[2..len - 2] {
                total_hidden += r.count;
                if r.status == ToolStatus::Error {
                    failed += r.count;
                } else {
                    match r.cat {
                        ToolCategory::Explore => reads += r.count,
                        ToolCategory::Edit => edits += r.count,
                        ToolCategory::Command => commands += r.count,
                        ToolCategory::Thought | ToolCategory::Other => other += r.count,
                    }
                }
            }
            let mut parts = Vec::new();
            if reads > 0 {
                parts.push(format!("{reads} reads"));
            }
            if edits > 0 {
                parts.push(format!("{edits} edits"));
            }
            if commands > 0 {
                parts.push(format!("{commands} commands"));
            }
            if other > 0 {
                parts.push(format!("{other} tools"));
            }
            if failed > 0 {
                parts.push(format!("{failed} failed"));
            }
            let summary = if parts.is_empty() {
                format!("… {total_hidden} more actions … (Ctrl+T)")
            } else {
                format!(
                    "… {total_hidden} more actions ({}) … (Ctrl+T)",
                    parts.join(", ")
                )
            };
            self.lines.push(Line::from(Span::styled(
                truncate_chars(&summary, content_width),
                Style::default().fg(t.c(&t.muted)),
            )));
            self.line_meta.push(LineWrapMeta::default());
            for r in &agy_rows[len - 2..] {
                for (line, meta) in &r.rows {
                    self.lines.push(line.clone());
                    self.line_meta.push(*meta);
                }
            }
        }
        self.lines.push(Line::from(""));
        self.line_meta.push(LineWrapMeta::default());
    }
}
