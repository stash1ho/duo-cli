use crate::app::state::{App, SelectionTarget, TextSelection};
use crate::config::LinkClickMode;
use crate::platform::spawn_open_link;
use crate::ui::keys_modal::KeysTab;
use crate::ui::markdown::short_link_label;
use crossterm::event::{KeyModifiers, MouseButton, MouseEventKind};

impl App {
    pub(in crate::app) fn update_hovered_link(&mut self) {
        let modal_open = self.modals.chat_list.open
            || self.modals.model_picker.open
            || self.modals.usage_modal.open
            || self.modals.theme_picker.open
            || self.modals.settings_modal.open
            || self.modals.diff_modal.open
            || self.modals.keys_modal.open
            || self.modals.active_permission.is_some()
            || self.modals.active_question.is_some()
            || self.modals.active_plan_confirm.is_some();
        if modal_open {
            self.hovered_link = None;
            self.hovered_copy_btn = false;
            return;
        }
        let Some((mx, my)) = self.mouse_pos else {
            self.hovered_link = None;
            self.hovered_copy_btn = false;
            return;
        };
        if let Some(bar) = self.scroll.bottom_bar {
            if my == bar.y && mx >= bar.x && mx < bar.x + bar.width {
                self.hovered_link = None;
                self.hovered_copy_btn = false;
                return;
            }
        }
        self.hovered_link = self
            .rendered_links
            .iter()
            .find(|l| my == l.y && mx >= l.x_start && mx < l.x_end)
            .map(|l| l.url.clone());
        self.hovered_copy_btn = self.copy_blocks.iter().any(|b| {
            b.btn_x_start < b.btn_x_end && my == b.btn_y && mx >= b.btn_x_start && mx < b.btn_x_end
        });
    }

    pub(super) fn handle_mouse(&mut self, m: crossterm::event::MouseEvent) {
        self.mouse_pos = Some((m.column, m.row));
        let modal_open = self.modals.chat_list.open
            || self.modals.model_picker.open
            || self.modals.theme_picker.open
            || self.modals.settings_modal.open
            || self.modals.diff_modal.open
            || self.modals.keys_modal.open;
        let overlay_open = self.modals.usage_modal.open
            || self.modals.active_permission.is_some()
            || self.modals.active_question.is_some()
            || self.modals.active_plan_confirm.is_some();
        match m.kind {
            MouseEventKind::Moved => {
                let prev_hover = self.hovered_link.clone();
                let prev_copy_hover = self.hovered_copy_btn;
                self.update_hovered_link();
                let dot_hover = m.column <= 3;
                if self.hovered_link != prev_hover
                    || self.hovered_copy_btn != prev_copy_hover
                    || dot_hover
                    || self.last_dot_hover
                {
                    self.needs_redraw = true;
                }
                self.last_dot_hover = dot_hover;
            }
            MouseEventKind::ScrollUp => {
                let step = self.config.scroll_lines_per_tick.clamp(1, 20);
                if self.modals.diff_modal.open {
                    self.modals.diff_modal.scroll = self.modals.diff_modal.scroll.saturating_sub(3);
                } else if self.modals.keys_modal.open {
                    if self.modals.keys_modal.active_tab == KeysTab::Customize {
                        self.modals.keys_modal.move_up();
                    } else {
                        self.modals.keys_modal.scroll =
                            self.modals.keys_modal.scroll.saturating_sub(2);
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
                } else if self.modals.keys_modal.open {
                    if self.modals.keys_modal.active_tab == KeysTab::Customize {
                        self.modals.keys_modal.move_down();
                    } else {
                        self.modals.keys_modal.scroll =
                            self.modals.keys_modal.scroll.saturating_add(2);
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
        let in_feed = self.feed_rect.width > 0
            && self.feed_rect.height > 0
            && m.column >= self.feed_rect.x
            && m.column < self.feed_rect.x.saturating_add(self.feed_rect.width)
            && m.row >= self.feed_rect.y
            && m.row < self.feed_rect.y.saturating_add(self.feed_rect.height);
        let in_input = self.input_rect.width > 0
            && self.input_rect.height > 0
            && m.column >= self.input_rect.x
            && m.column < self.input_rect.x.saturating_add(self.input_rect.width)
            && m.row >= self.input_rect.y
            && m.row < self.input_rect.y.saturating_add(self.input_rect.height);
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
