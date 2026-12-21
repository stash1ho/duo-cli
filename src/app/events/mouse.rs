use crate::app::state::{App, SelectionTarget, TextSelection};
use crate::config::LinkClickMode;
use crate::platform::spawn_open_link;
use crate::ui::components::Hit;
use crate::ui::keys_modal::KeysTab;
use crate::ui::markdown::short_link_label;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEventKind};

impl App {
    pub(in crate::app) fn update_hovered_link(&mut self) {
        self.viewport
            .update_hover(self.modals.any_interactive_open(), self.scroll.bottom_bar);
    }

    pub(super) fn handle_mouse(&mut self, m: crossterm::event::MouseEvent) {
        self.viewport.mouse_pos = Some((m.column, m.row));
        let modal_open = self.modals.any_modal_open();
        if self.modals.confirmation.is_some()
            || self.modals.chat_list.open
            || self.modals.model_picker.open
            || self.modals.settings_modal.open
        {
            let down = match m.kind {
                MouseEventKind::ScrollUp => Some(false),
                MouseEventKind::ScrollDown => Some(true),
                _ => None,
            };
            if let Some(down) = down {
                let key = if down { KeyCode::Down } else { KeyCode::Up };
                self.handle_key(KeyEvent::from(key));
                self.needs_redraw = true;
            } else if matches!(
                m.kind,
                MouseEventKind::Down(MouseButton::Left | MouseButton::Right)
            ) {
                let right = m.kind == MouseEventKind::Down(MouseButton::Right);
                let target = self
                    .viewport
                    .hits
                    .iter()
                    .rev()
                    .find(|(rect, _)| rect.contains((m.column, m.row).into()))
                    .map(|(_, hit)| *hit);
                if let Some(hit) = target {
                    if !right || matches!(hit, Hit::Chat(_)) {
                        self.modal_click(hit, right);
                        self.needs_redraw = true;
                    }
                }
            }
            return;
        }
        let overlay_open = self.modals.usage_modal.open || self.modals.any_prompt_overlay_open();
        match m.kind {
            MouseEventKind::Moved => {
                let prev_hover = self.viewport.hovered_link.clone();
                let prev_copy_hover = self.viewport.hovered_copy_btn;
                let prev_dot_hover = self.viewport.hovered_dot;
                let prev_tg_hover = self.viewport.hovered_tool_group.clone();
                self.update_hovered_link();
                if self.viewport.hovered_link != prev_hover
                    || self.viewport.hovered_copy_btn != prev_copy_hover
                    || self.viewport.hovered_dot != prev_dot_hover
                    || self.viewport.hovered_tool_group != prev_tg_hover
                {
                    self.needs_redraw = true;
                }
            }
            MouseEventKind::ScrollUp => {
                let step = self.config.scroll_lines_per_tick.clamp(1, 20);
                if self.modals.diff_modal.open {
                    self.modals.diff_modal.scroll = self.modals.diff_modal.scroll.saturating_sub(3);
                } else if self.modals.command_palette.open {
                    let ctx = self.action_context_snapshot();
                    let len = self
                        .modals
                        .command_palette
                        .filtered(&self.config, &self.recent_actions, &ctx)
                        .len();
                    self.modals.command_palette.move_up(len);
                } else if self.modals.keys_modal.open {
                    if self.modals.keys_modal.active_tab == KeysTab::Actions {
                        let len = self
                            .modals
                            .keys_modal
                            .filtered_actions(&self.base_config)
                            .len();
                        self.modals.keys_modal.move_up(len);
                    } else {
                        self.modals.keys_modal.scroll_up(2);
                    }
                } else if self.modals.usage_modal.open {
                    self.modals.usage_modal.scroll =
                        self.modals.usage_modal.scroll.saturating_sub(2);
                } else if !modal_open {
                    self.selection.mouse = None;
                    self.scroll_up(step);
                }
                self.needs_redraw = true;
            }
            MouseEventKind::ScrollDown => {
                let step = self.config.scroll_lines_per_tick.clamp(1, 20);
                if self.modals.diff_modal.open {
                    self.modals.diff_modal.scroll = self.modals.diff_modal.scroll.saturating_add(3);
                } else if self.modals.command_palette.open {
                    let ctx = self.action_context_snapshot();
                    let len = self
                        .modals
                        .command_palette
                        .filtered(&self.config, &self.recent_actions, &ctx)
                        .len();
                    self.modals.command_palette.move_down(len);
                } else if self.modals.keys_modal.open {
                    if self.modals.keys_modal.active_tab == KeysTab::Actions {
                        let len = self
                            .modals
                            .keys_modal
                            .filtered_actions(&self.base_config)
                            .len();
                        self.modals.keys_modal.move_down(len);
                    } else {
                        self.modals.keys_modal.scroll_down(2);
                    }
                } else if self.modals.usage_modal.open {
                    self.modals.usage_modal.scroll =
                        self.modals.usage_modal.scroll.saturating_add(2);
                } else if !modal_open {
                    self.selection.mouse = None;
                    self.scroll_down(step);
                }
                self.needs_redraw = true;
            }
            MouseEventKind::Down(MouseButton::Left) if !modal_open && !overlay_open => {
                self.mouse_down(m);
            }
            MouseEventKind::Drag(MouseButton::Left) if !modal_open && !overlay_open => {
                if let Some(ref mut sel) = self.selection.mouse {
                    if sel.active {
                        sel.end = (m.column, m.row);
                        self.needs_redraw = true;
                    }
                }
            }
            MouseEventKind::Up(MouseButton::Left) => {
                if let Some(mut sel) = self.selection.mouse {
                    if sel.start == sel.end {
                        self.selection.mouse = None;
                    } else if self.config.auto_copy_selection {
                        let txt = self.extract_current_mouse_selection(sel);
                        if !txt.is_empty() {
                            self.copy_text_to_clipboard(txt, "Выделенный текст скопирован");
                        }
                        self.selection.mouse = None;
                    } else {
                        sel.active = false;
                        self.selection.mouse = Some(sel);
                    }
                    self.needs_redraw = true;
                }
            }
            _ => {}
        }
    }

    fn modal_click(&mut self, hit: Hit, right: bool) {
        let key = match hit {
            Hit::Chat(i) => {
                let s = &mut self.modals.chat_list;
                let repeat = i == s.selected;
                s.selected = i;
                if right {
                    Some(KeyCode::F(3))
                } else if repeat {
                    Some(KeyCode::Enter)
                } else {
                    None
                }
            }
            Hit::Menu(i) => {
                self.modals.chat_list.menu = Some(i);
                Some(KeyCode::Enter)
            }
            Hit::Filter(kind) => {
                let s = &mut self.modals.chat_list;
                s.kind_filter = kind;
                s.selected = 0;
                s.reindex();
                None
            }
            Hit::More => Some(KeyCode::F(3)),
            Hit::Scope => Some(KeyCode::Tab),
            Hit::Provider(agent) => {
                self.modals.model_picker.switch(agent);
                None
            }
            Hit::Model(i) => {
                self.modals.model_picker.select(i);
                None
            }
            Hit::Effort(i) => {
                let s = &mut self.modals.model_picker;
                if s.active_tab == crate::types::AgentKind::Gemini {
                    s.agy_effort_idx = i
                } else {
                    s.codex_effort_idx = i
                }
                None
            }
            Hit::Role(field) => {
                let s = &mut self.modals.model_picker;
                s.orch_focus = field;
                s.cycle_focused_orchestrator(true);
                None
            }
            Hit::Tab(tab) => {
                self.modals.settings_modal.set_tab(tab);
                None
            }
            Hit::Setting(i) => {
                let s = &mut self.modals.settings_modal;
                let repeat = s.selected == i;
                s.selected = i;
                if !repeat {
                    None
                } else if s.selected_action().is_some() {
                    Some(KeyCode::Enter)
                } else {
                    Some(KeyCode::Right)
                }
            }
            Hit::Apply => Some(KeyCode::Enter),
            Hit::Cancel => Some(KeyCode::Esc),
            Hit::Confirm(yes) => Some(if yes {
                KeyCode::Char('y')
            } else {
                KeyCode::Esc
            }),
        };
        self.viewport.hits.clear();
        if let Some(code) = key {
            self.handle_key(KeyEvent::from(code));
        }
    }

    fn mouse_down(&mut self, m: crossterm::event::MouseEvent) {
        if let Some(bar) = self.scroll.bottom_bar {
            if m.column >= bar.x && m.column < bar.x + bar.width && m.row == bar.y {
                self.selection.mouse = None;
                self.scroll_to_bottom();
                self.needs_redraw = true;
                return;
            }
        }
        if let Some(cb) = self
            .viewport
            .copy_blocks
            .iter()
            .find(|b| {
                b.btn_x_start < b.btn_x_end
                    && m.row == b.btn_y
                    && m.column >= b.btn_x_start
                    && m.column < b.btn_x_end
            })
            .cloned()
        {
            self.selection.mouse = None;
            self.copy_text_to_clipboard(cb.text, &format!("Скопирован блок ({})", cb.label));
            self.needs_redraw = true;
            return;
        }
        let link_trigger = m.modifiers.contains(KeyModifiers::CONTROL)
            || self.config.link_click_mode == LinkClickMode::PlainClick;
        if link_trigger {
            if let Some(link) = self
                .viewport
                .rendered_links
                .iter()
                .find(|l| m.row == l.y && m.column >= l.x_start && m.column < l.x_end)
            {
                let url = link.url.clone();
                spawn_open_link(&url);
                self.set_notice(format!("Открываю {}", short_link_label(&url)));
                self.needs_redraw = true;
                return;
            }
        }
        if m.modifiers.contains(KeyModifiers::CONTROL) {
            if let Some(cb) = self
                .viewport
                .copy_blocks
                .iter()
                .find(|b| m.row >= b.y_start && m.row <= b.y_end)
                .cloned()
            {
                self.selection.mouse = None;
                self.copy_text_to_clipboard(cb.text, &format!("Скопирован блок ({})", cb.label));
                self.needs_redraw = true;
                return;
            }
        }
        if let Some(tg) = self
            .viewport
            .tool_groups
            .iter()
            .find(|g| m.row == g.y && m.column >= g.x_start && m.column < g.x_end)
            .cloned()
        {
            self.selection.mouse = None;
            let rel_y = m.row.saturating_sub(self.viewport.feed_rect.y) as usize;
            self.focused_tool_group = Some(tg.group_id.clone());
            self.toggle_tool_group(&tg.group_id, Some(rel_y));
            return;
        }
        let in_feed = self.viewport.contains_feed(m.column, m.row);
        let in_input = self.viewport.contains_input(m.column, m.row);
        if in_feed {
            self.selection.input_anchor = None;
            self.selection.mouse = Some(TextSelection {
                target: SelectionTarget::Feed,
                start: (m.column, m.row),
                end: (m.column, m.row),
                active: true,
            });
        } else if in_input {
            self.selection.input_anchor = None;
            let is_empty_input = self.input.lines.len() == 1 && self.input.lines[0].is_empty();
            if !is_empty_input {
                self.set_cursor_from_input_click(m.column, m.row);
                self.selection.mouse = Some(TextSelection {
                    target: SelectionTarget::Input,
                    start: (m.column, m.row),
                    end: (m.column, m.row),
                    active: true,
                });
            } else {
                self.selection.mouse = None;
            }
        } else {
            self.selection.mouse = None;
        }
        self.needs_redraw = true;
    }
}
