use crate::app::state::App;
use crate::config::KeymapProfile;
use crate::ui::keys_modal::match_custom_action;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

impl App {
    pub(in crate::app) fn handle_key(&mut self, key: KeyEvent) {
        // A handled shortcut consumes the event, including while a modal is open.
        if self.global_key(key)
            || self.modal_key(key)
            || self.shortcut_key(key)
            || self.control_key(key)
        {
            return;
        }
        self.editor_key(key);
    }

    fn global_key(&mut self, key: KeyEvent) -> bool {
        let is_press = key.kind == KeyEventKind::Press;
        // Global quit / clipboard copy shortcuts (works in both EN and RU layouts)
        if is_press && key.modifiers.contains(KeyModifiers::CONTROL) {
            if let KeyCode::Char(c) = key.code {
                let lc = c.to_lowercase().next().unwrap_or(c);
                if matches!(lc, 'q' | 'й') {
                    self.should_quit = true;
                    return true;
                }
                if matches!(lc, 'c' | 'с') {
                    let is_shift =
                        key.modifiers.contains(KeyModifiers::SHIFT) || matches!(c, 'C' | 'С');
                    if let Some(sel) = self.selection.mouse.take() {
                        let txt = self.extract_current_mouse_selection(sel);
                        if !txt.is_empty() {
                            self.copy_text_to_clipboard(txt, "Выделенный текст скопирован");
                        } else if is_shift {
                            self.copy_last_reply_to_clipboard();
                        }
                        return true;
                    }
                    if let Some(txt) = self.extract_input_selection() {
                        self.copy_text_to_clipboard(txt, "Выделенный текст скопирован");
                        self.selection.input_anchor = None;
                        return true;
                    }
                    if is_shift {
                        self.copy_last_reply_to_clipboard();
                        return true;
                    }
                    self.should_quit = true;
                    return true;
                }
            }
        }

        false
    }

    fn modal_key(&mut self, key: KeyEvent) -> bool {
        // Modals capture input first
        if self.modals.chat_list.open {
            self.handle_chat_list_key(key);
            return true;
        }
        if self.modals.model_picker.open {
            self.handle_model_picker_key(key);
            return true;
        }
        if self.modals.usage_modal.open {
            self.handle_usage_modal_key(key);
            return true;
        }
        if self.modals.theme_picker.open {
            self.handle_theme_picker_key(key);
            return true;
        }
        if self.modals.settings_modal.open {
            self.handle_settings_modal_key(key);
            return true;
        }
        if self.modals.diff_modal.open {
            self.handle_diff_modal_key(key);
            return true;
        }
        if self.modals.keys_modal.open {
            self.handle_keys_modal_key(key);
            return true;
        }
        if self.modals.active_permission.is_some() {
            self.handle_permission_key(key);
            return true;
        }
        if self.modals.active_question.is_some() {
            self.handle_question_key(key);
            return true;
        }
        if self.modals.active_plan_confirm.is_some() {
            self.handle_plan_confirm_key(key);
            return true;
        }
        if self.search.active && self.search.typing {
            self.handle_search_key(key);
            return true;
        }

        false
    }

    fn shortcut_key(&mut self, key: KeyEvent) -> bool {
        let is_press = key.kind == KeyEventKind::Press;
        if is_press {
            if let Some(action) = match_custom_action(key, &self.config.custom_keybinds) {
                if self.trigger_named_action(action) {
                    return true;
                }
            }
        }

        // F1 opens /keys; F2 / Alt+M opens model picker; F3 navigates search; F4 opens /settings.
        if is_press && key.code == KeyCode::F(1) {
            self.open_keys_modal();
            return true;
        }
        if is_press && key.code == KeyCode::F(2) {
            self.open_model_picker();
            return true;
        }
        if is_press && key.code == KeyCode::F(3) && self.search.active {
            if key.modifiers.contains(KeyModifiers::SHIFT) {
                self.search_prev();
            } else {
                self.search_next();
            }
            return true;
        }
        if is_press && key.code == KeyCode::F(4) {
            self.modals.settings_modal.open_with(&self.base_config);
            return true;
        }
        if key.modifiers.contains(KeyModifiers::ALT) {
            match key.code {
                KeyCode::Left => {
                    if key.modifiers.contains(KeyModifiers::SHIFT) {
                        self.selection
                            .input_anchor
                            .get_or_insert((self.input.cursor_row, self.input.cursor_col));
                    } else {
                        self.selection.input_anchor = None;
                    }
                    self.move_word_left();
                    return true;
                }
                KeyCode::Right => {
                    if key.modifiers.contains(KeyModifiers::SHIFT) {
                        self.selection
                            .input_anchor
                            .get_or_insert((self.input.cursor_row, self.input.cursor_col));
                    } else {
                        self.selection.input_anchor = None;
                    }
                    self.move_word_right();
                    return true;
                }
                KeyCode::Backspace => {
                    self.delete_word_backward();
                    return true;
                }
                KeyCode::Char(c) => {
                    let lc = c.to_lowercase().next().unwrap_or(c);
                    match lc {
                        'j' | 'о' if self.config.keymap_profile == KeymapProfile::VimLite => {
                            self.scroll_down(3);
                            return true;
                        }
                        'k' | 'л' if self.config.keymap_profile == KeymapProfile::VimLite => {
                            self.scroll_up(3);
                            return true;
                        }
                        'g' | 'п' if self.config.keymap_profile == KeymapProfile::VimLite => {
                            if key.modifiers.contains(KeyModifiers::SHIFT) {
                                self.scroll_to_bottom();
                            } else {
                                self.scroll_up(self.scroll.max.max(1));
                            }
                            return true;
                        }
                        'a' | 'ф' if is_press => {
                            if !(self.input.lines.len() == 1 && self.input.lines[0].is_empty()) {
                                self.selection.mouse = None;
                                self.selection.input_anchor = Some((0, 0));
                                let last_r = self.input.lines.len().saturating_sub(1);
                                let last_c = self.input.lines[last_r].chars().count();
                                self.input.cursor_row = last_r;
                                self.input.cursor_col = last_c;
                                self.refresh_completion();
                            }
                            return true;
                        }
                        'm' | 'ь' if is_press => {
                            self.open_model_picker();
                            return true;
                        }
                        'i' | 'ш' if is_press => {
                            self.toggle_busy_send_mode();
                            return true;
                        }
                        'b' | 'и' => {
                            self.move_word_left();
                            return true;
                        }
                        'f' | 'а' => {
                            self.move_word_right();
                            return true;
                        }
                        'd' | 'в' => {
                            self.delete_word_forward();
                            return true;
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }

        false
    }
}
