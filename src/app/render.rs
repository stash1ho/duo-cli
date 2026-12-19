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
    pub(super) fn draw(
        &mut self,
        terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    ) -> std::io::Result<()> {
        let mut feed_res = crate::ui::FeedRenderResult::default();
        let mut clear_cells: Vec<(u16, u16, String, Style)> = Vec::new();
        let mut osc8_dirty = false;
        let busy_elapsed_secs = self.agent.turn_started_at.map(|t| t.elapsed().as_secs());
        let hovered_link_owned = self.hovered_link.clone();
        terminal.draw(|f| {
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
                thread: &self.thread,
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
                live_tps: self.agent.live_tps,
                spinner_tick: self.spinner_tick,
                active_plan_confirm,
                active_permission,
                active_question,
                show_tool_details: self.show_tool_details,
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
                search,
                project_config_active: self.active_project_config.is_some(),
                completion: &self.input.completion,
                pending_images: &self.input.pending_images,
                mouse_pos: self.mouse_pos,
                hovered_link: hovered_link_owned.as_deref(),
                feed_selection,
                input_mouse_selection,
                input_key_selection,
                notice: self.notice.as_deref(),
            };
            feed_res = render_app(f, &view, &mut self.md_cache);
            osc8_dirty =
                feed_res.osc8_runs != self.last_osc8_runs || feed_res.area != self.last_osc8_area;
            if osc8_dirty && !self.last_osc8_runs.is_empty() {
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
                for old_run in &self.last_osc8_runs {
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
        self.scroll.max = feed_res.max_scroll;
        self.rendered_links = feed_res.links;
        self.copy_blocks = feed_res.copy_blocks;
        self.feed_rect = feed_res.feed_rect;
        self.feed_rows = feed_res.feed_rows;
        self.input_rect = feed_res.input_rect;
        self.input_rows = feed_res.input_rows;
        self.input_row_map = feed_res.input_row_map;
        self.scroll.bottom_bar = feed_res.scroll_bottom_bar;
        if self.scroll.anim_target.is_none()
            && self
                .scroll
                .anchor_top
                .is_some_and(|top| top >= self.scroll.max)
        {
            self.scroll.anchor_top = None;
        }
        self.search.matches = feed_res.search_matches;
        if self.search.matches.is_empty() {
            self.search.current = 0;
        } else if self.search.current >= self.search.matches.len() {
            self.search.current = self.search.matches.len() - 1;
        }
        if self.search.active && self.search.pending_jump {
            self.search.pending_jump = false;
            if !self.search.matches.is_empty() {
                self.jump_to_current_search_match();
                self.needs_redraw = true;
            }
        }
        self.update_hovered_link();

        if osc8_dirty {
            write_osc8_overlay(
                terminal.backend_mut(),
                &clear_cells,
                &feed_res.osc8_runs,
                feed_res.cursor_pos,
            )?;
            self.last_osc8_runs = feed_res.osc8_runs;
            self.last_osc8_area = feed_res.area;
        }

        let want_pointer = self.hovered_link.is_some() || self.hovered_copy_btn;
        if want_pointer != self.pointer_cursor_active {
            set_pointer(terminal.backend_mut(), want_pointer);
            self.pointer_cursor_active = want_pointer;
        }
        Ok(())
    }
}
