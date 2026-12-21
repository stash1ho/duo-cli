use crate::app::state::{App, SelectionTarget};
use crate::platform::{set_pointer, write_osc8_overlay};
use crate::ui::{
    render_app, ChatSearchView, PermissionOverlayView, PlanConfirmOverlayView, QuestionOverlayView,
    UiView,
};
use ratatui::backend::CrosstermBackend;
use ratatui::style::Style;
use ratatui::Terminal;
use std::collections::HashSet;
use std::io::Stdout;
use unicode_width::UnicodeWidthStr;

impl App {
    fn apply_render_result(&mut self, feed_res: crate::ui::FeedRenderResult) {
        self.viewport.hits = feed_res.hits;
        self.viewport.apply_feed_geometry(
            feed_res.links,
            feed_res.copy_blocks,
            feed_res.dot_anchors,
            feed_res.tool_groups,
            feed_res.all_tool_group_lines,
            feed_res.feed_rect,
            feed_res.feed_rows,
            feed_res.input_rect,
            feed_res.input_rows,
            feed_res.input_row_map,
        );
        if let Some(resolved_anchor) = feed_res.resolved_anchor_top {
            self.scroll.anchor_top = resolved_anchor;
            self.scroll.anim_target = None;
            self.scroll.anim_pos = None;
            self.scroll.pin_tool_group = None;
        }
        self.scroll
            .sync_after_render(feed_res.max_scroll, feed_res.scroll_bottom_bar);
        self.search.sync_matches(feed_res.search_matches);
        if self.search.active && self.search.pending_jump {
            self.search.pending_jump = false;
            if !self.search.matches.is_empty() {
                self.jump_to_current_search_match();
                self.needs_redraw = true;
            }
        }
        self.update_hovered_link();
    }

    pub(super) fn draw(
        &mut self,
        terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    ) -> std::io::Result<()> {
        let mut feed_res = crate::ui::FeedRenderResult::default();
        let mut clear_cells: Vec<(u16, u16, String, Style)> = Vec::new();
        let mut osc8_dirty = false;
        let busy_elapsed_secs = self.agent.metrics.elapsed_secs_u64();
        let hovered_link_owned = self.viewport.hovered_link.clone();
        terminal.draw(|f| {
            feed_res = self.render_ui_frame(f, busy_elapsed_secs, hovered_link_owned.as_deref());
            osc8_dirty = feed_res.osc8_runs != self.viewport.last_osc8_runs
                || feed_res.area != self.viewport.last_osc8_area;
            if osc8_dirty && !self.viewport.last_osc8_runs.is_empty() {
                let mut new_covered: HashSet<(u16, u16)> = HashSet::new();
                for run in &feed_res.osc8_runs {
                    let mut x = run.x_start;
                    for cell in &run.cells {
                        let w = cell.symbol.width().max(1) as u16;
                        for dx in 0..w {
                            new_covered.insert((x + dx, run.y));
                        }
                        x = x.saturating_add(w);
                    }
                }
                let area = f.area();
                let buf = f.buffer_mut();
                for old_run in &self.viewport.last_osc8_runs {
                    let mut x = old_run.x_start;
                    for old_cell in &old_run.cells {
                        let w = old_cell.symbol.width().max(1) as u16;
                        if !new_covered.contains(&(x, old_run.y))
                            && x < area.x.saturating_add(area.width)
                            && old_run.y < area.y.saturating_add(area.height)
                        {
                            if let Some(cur) = buf.cell((x, old_run.y)) {
                                clear_cells.push((
                                    x,
                                    old_run.y,
                                    cur.symbol().to_string(),
                                    cur.style(),
                                ));
                            }
                        }
                        x = x.saturating_add(w);
                    }
                }
            }
        })?;
        let osc8_runs = std::mem::take(&mut feed_res.osc8_runs);
        let osc8_area = feed_res.area;
        let cursor_pos = feed_res.cursor_pos;
        self.apply_render_result(feed_res);

        if osc8_dirty {
            write_osc8_overlay(terminal.backend_mut(), &clear_cells, &osc8_runs, cursor_pos)?;
            self.viewport.last_osc8_runs = osc8_runs;
            self.viewport.last_osc8_area = osc8_area;
        }

        let want_pointer = self.viewport.want_pointer();
        if want_pointer != self.viewport.pointer_cursor_active {
            set_pointer(terminal.backend_mut(), want_pointer);
            self.viewport.pointer_cursor_active = want_pointer;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn draw_test_frame(
        &mut self,
        terminal: &mut Terminal<ratatui::backend::TestBackend>,
    ) -> std::io::Result<()> {
        let mut feed_res = crate::ui::FeedRenderResult::default();
        let busy_elapsed_secs = self.agent.metrics.elapsed_secs_u64();
        let hovered_link_owned = self.viewport.hovered_link.clone();
        terminal.draw(|f| {
            feed_res = self.render_ui_frame(f, busy_elapsed_secs, hovered_link_owned.as_deref());
        })?;
        self.apply_render_result(feed_res);
        Ok(())
    }

    fn render_ui_frame(
        &mut self,
        f: &mut ratatui::Frame<'_>,
        busy_elapsed_secs: Option<u64>,
        hovered_link: Option<&str>,
    ) -> crate::ui::FeedRenderResult {
        let active_permission =
            self.modals
                .active_permission
                .as_ref()
                .map(|p| PermissionOverlayView {
                    agent: p.req.agent,
                    title: &p.req.title,
                    detail: &p.req.detail,
                    options: &p.req.options,
                    selected: p.selected,
                });
        let active_question = self.modals.active_question.as_ref().and_then(|q| {
            let item = q.req.questions.get(q.current_q)?;
            Some(QuestionOverlayView {
                agent: q.req.agent,
                question: item,
                index: q.current_q,
                total: q.req.questions.len(),
                selected_opt: q.selected_opt,
                multi_selected: &q.multi_selected,
                typing_custom: q.typing_custom,
                custom_buf: &q.custom_buf,
            })
        });
        let active_plan_confirm =
            self.modals
                .active_plan_confirm
                .as_ref()
                .map(|pv| PlanConfirmOverlayView {
                    selected: pv.selected,
                    typing_revision: pv.typing_revision,
                    revision_buf: &pv.revision_buf,
                });
        let queued_preview = self
            .agent
            .queued_prompts
            .front()
            .map(|q| (self.agent.queued_prompts.len(), q.text.as_str()));
        let search = if self.search.active {
            let active_line = self.search.matches.get(self.search.current).copied();
            Some(ChatSearchView {
                query: &self.search.query,
                typing: self.search.typing,
                current: self.search.current,
                total: self.search.matches.len(),
                active_line,
            })
        } else {
            None
        };
        let ui_config = if self.modals.settings_modal.open || self.modals.keys_modal.open {
            &self.base_config
        } else {
            &self.config
        };
        let feed_selection = self
            .selection
            .mouse
            .filter(|s| s.target == SelectionTarget::Feed)
            .map(|s| (s.start, s.end));
        let input_mouse_selection = self
            .selection
            .mouse
            .filter(|s| s.target == SelectionTarget::Input)
            .map(|s| (s.start, s.end));
        let input_key_selection = self.input_selected_bounds();
        let view = UiView {
            confirmation: self.modals.confirmation,
            thread: &self.thread,
            thread_rev: Some(self.thread.rev()),
            mode: self.mode,
            bash_mode: self.input.bash_mode,
            orch_dir: self.orch_dir,
            safety: self.safety,
            config: ui_config,
            theme: &self.theme,
            quota: &self.quota,
            input_lines: &self.input.lines,
            cursor_row: self.input.cursor_row,
            cursor_col: self.input.cursor_col,
            busy_label: self.agent.busy_label.as_deref(),
            busy_elapsed_secs,
            live_tps: self.agent.metrics.live_tps,
            spinner_tick: self.spinner_tick,
            active_plan_confirm,
            active_permission,
            active_question,
            show_tool_details: self.show_tool_details,
            expanded_tool_groups: &self.expanded_tool_groups,
            tool_groups_ui_rev: self.tool_groups_ui_rev,
            focused_tool_group: self.focused_tool_group.as_deref(),
            scroll_pin_group: self
                .scroll
                .pin_tool_group
                .as_ref()
                .map(|(gid, rel)| (gid.as_str(), *rel)),
            tasks: &self.tasks,
            tasks_expanded: self.tasks_expanded,
            queued_preview,
            scroll_anchor_top: self.scroll.anchor_top,
            chat_list: &self.modals.chat_list,
            model_picker: &self.modals.model_picker,
            usage_modal: &self.modals.usage_modal,
            theme_picker: &self.modals.theme_picker,
            settings_modal: &self.modals.settings_modal,
            diff_modal: &self.modals.diff_modal,
            keys_modal: &self.modals.keys_modal,
            command_palette: &self.modals.command_palette,
            recent_actions: &self.recent_actions,
            action_ctx: self.action_context_snapshot(),
            compact_ui: self.config.compact_ui,
            search,
            project_config_active: self.active_project_config.is_some(),
            completion: &self.input.completion,
            pending_images: &self.input.pending_images,
            mouse_pos: self.viewport.mouse_pos,
            hovered_link,
            feed_selection,
            input_mouse_selection,
            input_key_selection,
            notice: self.notice.as_deref(),
        };
        render_app(f, &view, &mut self.viewport.md_cache)
    }
}
