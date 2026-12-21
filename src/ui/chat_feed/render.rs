use super::{links, scrolling, search, selection};
use crate::theme::Theme;
use crate::types::{truncate_chars, AgentKind};
use crate::ui::cache::MarkdownRenderCache;
use crate::ui::chat_feed::DotAnchor;
use crate::ui::selection::highlight_mouse_rect_selection;
use crate::ui::view::{FeedRenderResult, ScreenDotAnchor, ScreenToolGroup, UiView};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

pub(in crate::ui) fn render_chat_feed(
    f: &mut Frame,
    area: Rect,
    view: &UiView<'_>,
    border_type: BorderType,
    cache: &mut MarkdownRenderCache,
) -> FeedRenderResult {
    let t = view.theme;
    let inner = Rect::new(
        area.x.saturating_add(1),
        area.y,
        area.width.saturating_sub(2),
        area.height,
    );
    if inner.width < 6 || inner.height == 0 {
        return FeedRenderResult::default();
    }

    let content_width = (inner.width as usize).max(12);

    if view.thread.messages.is_empty() && view.busy_label.is_none() && view.search.is_none() {
        crate::ui::welcome::render_welcome(f, inner, view);
        return FeedRenderResult {
            area: Rect::default(),
            feed_rect: inner,
            ..FeedRenderResult::default()
        };
    }

    let MarkdownRenderCache { md, feed } = cache;
    feed.sync(view, content_width, md);
    let search_matches = feed.search_matches(view);
    let total_lines = feed.total_lines();
    let visible_h = inner.height as usize;
    let all_tool_group_lines = feed.all_tool_group_lines();
    let mut resolved_anchor_top = None;
    let effective_anchor = if let Some((gid, rel_y)) = view.scroll_pin_group {
        if let Some(abs_line) = feed.tool_group_abs_line(gid) {
            let desired = abs_line.saturating_sub(rel_y);
            let max_s = total_lines.saturating_sub(visible_h);
            let clamped = desired.min(max_s);
            let next_opt = (clamped < max_s).then_some(clamped);
            resolved_anchor_top = Some(next_opt);
            next_opt
        } else {
            view.scroll_anchor_top
        }
    } else {
        view.scroll_anchor_top
    };
    let (max_scroll, top_offset, lines_below) =
        scrolling::resolve_feed_scroll(total_lines, visible_h, effective_anchor);
    let visible_end = (top_offset + visible_h).min(total_lines);

    let visible = feed.collect_visible(top_offset, visible_end);
    f.render_widget(Paragraph::new(visible.lines), inner);

    let feed_rows = selection::capture_rows(f, inner, &visible.meta);
    search::highlight(f, view, inner, top_offset, &feed_rows);
    let scroll_bottom_bar = scrolling::bottom_bar(f, inner, lines_below, t);
    // Hover tooltip strictly over the assistant dot `•`
    let modal_open = view.any_modal_open();
    let no_modal = !modal_open && !view.any_overlay_open();
    let screen_dot_anchors: Vec<ScreenDotAnchor> = if no_modal {
        visible
            .dot_anchors
            .iter()
            .map(|(abs_line, _)| ScreenDotAnchor {
                y: inner.y + (*abs_line - top_offset) as u16,
                x_start: inner.x,
                x_end: inner.x.saturating_add(2).min(inner.x + inner.width),
            })
            .collect()
    } else {
        Vec::new()
    };
    let screen_tool_groups: Vec<ScreenToolGroup> = if no_modal {
        visible
            .tool_group_headers
            .iter()
            .map(|(abs_line, gid)| ScreenToolGroup {
                y: inner.y + (*abs_line - top_offset) as u16,
                x_start: inner.x,
                x_end: inner.x + inner.width,
                group_id: (*gid).to_string(),
                abs_line: *abs_line,
            })
            .collect()
    } else {
        Vec::new()
    };
    let mut tooltip_rect: Option<Rect> = None;
    if no_modal {
        if let Some((mx, my)) = view.mouse_pos {
            if my >= inner.y
                && my < inner.y + inner.height
                && mx >= inner.x
                && mx <= inner.x.saturating_add(1)
            {
                if let Some((_, anchor)) = visible
                    .dot_anchors
                    .iter()
                    .find(|(abs_line, _)| inner.y + (*abs_line - top_offset) as u16 == my)
                {
                    tooltip_rect = render_dot_tooltip(
                        f,
                        inner,
                        anchor,
                        my,
                        t,
                        border_type,
                        view.config.show_tokens_per_second,
                    );
                }
            }
        }
    }

    let (screen_links, screen_copy_blocks) = links::Viewport {
        inner,
        top_offset,
        visible_end,
        modal_open,
        scroll_bottom_bar,
        tooltip_rect,
    }
    .project(visible.links, visible.copy_blocks);
    // Visually highlight active mouse text selection.
    if !modal_open {
        if let Some((a, b)) = view.feed_selection {
            highlight_mouse_rect_selection(f.buffer_mut(), inner, a, b, t.c(&t.selection_bg));
        }
    }

    links::hover(f, view, modal_open, &screen_links, &screen_copy_blocks);
    let osc8_runs = links::capture_osc8(f, &screen_links);
    FeedRenderResult {
        hits: Vec::new(),
        max_scroll,
        links: screen_links,
        copy_blocks: screen_copy_blocks,
        dot_anchors: screen_dot_anchors,
        tool_groups: screen_tool_groups,
        all_tool_group_lines,
        resolved_anchor_top,
        scroll_bottom_bar,
        osc8_runs,
        cursor_pos: None,
        area: Rect::default(),
        feed_rect: inner,
        feed_rows,
        input_rect: Rect::default(),
        input_rows: Vec::new(),
        input_row_map: Vec::new(),
        search_matches,
    }
}

fn render_dot_tooltip(
    f: &mut Frame,
    inner: Rect,
    anchor: &DotAnchor,
    screen_y: u16,
    theme: &Theme,
    border_type: BorderType,
    show_tps: bool,
) -> Option<Rect> {
    if inner.width < 12 || inner.height < 4 {
        return None;
    }
    let dot_color = match anchor.agent {
        AgentKind::Gemini => theme.c(&theme.gemini_color),
        AgentKind::Gpt => theme.c(&theme.gpt_color),
    };
    let model_name = anchor.model.as_deref().unwrap_or("default");
    let title_str = format!(" • {} · {} ", anchor.agent.label(), model_name);
    let mut meta_str = format!(" {} ", anchor.time_str);
    if let Some(secs) = anchor.response_secs {
        meta_str.push_str(&format!("· {} ", crate::format::format_duration_f32(secs)));
    }
    if show_tps {
        if let Some(tps) = anchor.tokens_per_sec {
            meta_str.push_str(&format!("· {tps:.1} tok/s "));
        }
    }

    let content_w = title_str.width().max(meta_str.width()) as u16 + 2;
    let avail_w = inner.width.saturating_sub(3);
    let box_w = content_w.min(avail_w).max(10).min(inner.width);
    let box_h = 4u16.min(inner.height);
    let x = (inner.x + 3).min(inner.x + inner.width.saturating_sub(box_w));
    let y = screen_y.min(inner.y + inner.height.saturating_sub(box_h));
    let rect = Rect::new(x, y, box_w, box_h);

    f.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(Style::default().fg(dot_color))
        .style(Style::default().bg(theme.c(&theme.surface)));

    let lines = vec![
        Line::from(Span::styled(
            truncate_chars(title_str.trim(), box_w.saturating_sub(2) as usize),
            Style::default().fg(dot_color).add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            truncate_chars(meta_str.trim(), box_w.saturating_sub(2) as usize),
            Style::default().fg(theme.c(&theme.muted)),
        )),
    ];
    f.render_widget(Paragraph::new(lines).block(block), rect);
    Some(rect)
}
