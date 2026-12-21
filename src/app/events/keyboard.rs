use crate::actions::{match_action, ActionId};
use crate::app::state::App;
use crate::config::KeymapProfile;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::time::{Duration, Instant};

const CTRL_C_QUIT_WINDOW: Duration = Duration::from_millis(2500);

impl App {
    pub(in crate::app) fn handle_key(&mut self, key: KeyEvent) {
        self.viewport.hits.clear();
        if self.modals.confirmation.is_some()
            && key.code != KeyCode::F(10)
            && !(key.modifiers == KeyModifiers::CONTROL
                && matches!(key.code, KeyCode::Char(c) if matches!(c.to_lowercase().next().unwrap_or(c), 'q' | 'й')))
        {
            self.ctrl_c_armed_at = None;
            self.confirmation_key(key);
            return;
        }
        // Key-capture mode inside /keys intercepts every key, including Ctrl+Q/Ctrl+C/F1,
        // so the user cannot accidentally quit while recording a shortcut.
        if self.modals.keys_modal.open && self.modals.keys_modal.is_capturing() {
            self.ctrl_c_armed_at = None;
            self.handle_keys_modal_key(key);
            return;
        }

        let is_ctrl_c = key.kind == KeyEventKind::Press
            && key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char(c) if matches!(c.to_lowercase().next().unwrap_or(c), 'c' | 'с'));
        if !is_ctrl_c {
            self.ctrl_c_armed_at = None;
        }

        // Priority: global quit/safe-Ctrl+C -> open modal/overlay -> unified actions -> editor.
        if self.global_key(key)
            || self.modal_key(key)
            || self.shortcut_key(key)
            || self.control_key(key)
        {
            return;
        }
        self.editor_key(key);
    }

    fn has_unsent_draft(&self) -> bool {
        !self.input.pending_images.is_empty() || self.input.lines.iter().any(|l| !l.is_empty())
    }

    fn cancel_top_modal_or_overlay_on_ctrl_c(&mut self) -> bool {
        if self.modals.command_palette.open {
            self.modals.command_palette.close();
            return true;
        }
        if self.modals.chat_list.open {
            self.handle_chat_list_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            return true;
        }
        if self.modals.model_picker.open {
            self.modals.model_picker.open = false;
            return true;
        }
        if self.modals.usage_modal.open {
            self.modals.usage_modal.open = false;
            return true;
        }
        if self.modals.theme_picker.open {
            self.handle_theme_picker_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            return true;
        }
        if self.modals.settings_modal.open {
            self.handle_settings_modal_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            return true;
        }
        if self.modals.diff_modal.open {
            self.handle_diff_modal_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            return true;
        }
        if self.modals.keys_modal.open {
            self.handle_keys_modal_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            return true;
        }
        if self.modals.active_permission.is_some() {
            self.handle_permission_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            return true;
        }
        if self.modals.active_question.is_some() {
            self.handle_question_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            return true;
        }
        if self.modals.active_plan_confirm.is_some() {
            self.handle_plan_confirm_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            return true;
        }
        false
    }

    fn global_key(&mut self, key: KeyEvent) -> bool {
        let is_press = key.kind == KeyEventKind::Press;
        if !is_press {
            return false;
        }

        // Intentional immediate exit: F10 or Ctrl+Q (EN/RU)
        if key.code == KeyCode::F(10) && key.modifiers.is_empty() {
            self.should_quit = true;
            return true;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            if let KeyCode::Char(c) = key.code {
                let lc = c.to_lowercase().next().unwrap_or(c);
                if key.modifiers == KeyModifiers::CONTROL && matches!(lc, 'q' | 'й') {
                    self.should_quit = true;
                    return true;
                }
                if !key.modifiers.contains(KeyModifiers::ALT) && matches!(lc, 'c' | 'с') {
                    let is_shift =
                        key.modifiers.contains(KeyModifiers::SHIFT) || matches!(c, 'C' | 'С');
                    if let Some(sel) = self.selection.mouse.take() {
                        self.ctrl_c_armed_at = None;
                        let txt = self.extract_current_mouse_selection(sel);
                        if !txt.is_empty() {
                            self.copy_text_to_clipboard(txt, "Выделенный текст скопирован");
                            return true;
                        }
                        if is_shift {
                            return false;
                        }
                        return true;
                    }
                    if let Some(txt) = self.extract_input_selection() {
                        self.ctrl_c_armed_at = None;
                        self.copy_text_to_clipboard(txt, "Выделенный текст скопирован");
                        self.selection.input_anchor = None;
                        return true;
                    }
                    if is_shift {
                        return false;
                    }
                    // Safe cascade: never lose modal edits, active generation, or user draft on first Ctrl+C.
                    if self.cancel_top_modal_or_overlay_on_ctrl_c() {
                        self.ctrl_c_armed_at = None;
                        return true;
                    }
                    if self.search.active {
                        self.ctrl_c_armed_at = None;
                        self.close_search();
                        return true;
                    }
                    if self.agent.is_busy() {
                        self.ctrl_c_armed_at = None;
                        self.cancel_active();
                        self.set_notice(
                            "Генерация остановлена · Для выхода нажмите Ctrl+C дважды за 2,5 с",
                        );
                        return true;
                    }
                    if self
                        .ctrl_c_armed_at
                        .is_some_and(|t| t.elapsed() < CTRL_C_QUIT_WINDOW)
                    {
                        self.should_quit = true;
                        return true;
                    }
                    self.ctrl_c_armed_at = Some(Instant::now());
                    if self.has_unsent_draft() {
                        self.set_notice(
                            "Черновик не отправлен · Ctrl+C ещё раз для выхода (или Ctrl+Q / F10)",
                        );
                    } else {
                        self.set_notice("Нажмите Ctrl+C ещё раз для выхода (или Ctrl+Q / F10)");
                    }
                    return true;
                }
            }
        }

        false
    }

    fn modal_key(&mut self, key: KeyEvent) -> bool {
        if self.modals.command_palette.open {
            self.handle_command_palette_key(key);
            return true;
        }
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

        // Preserve Ctrl+X cut-selection priority when input text is selected.
        if is_press && key.modifiers == KeyModifiers::CONTROL {
            if let KeyCode::Char(c) = key.code {
                if matches!(c.to_lowercase().next().unwrap_or(c), 'x' | 'ч') {
                    if let Some(txt) = self.extract_input_selection() {
                        self.copy_text_to_clipboard(txt, "Выделенный текст вырезан");
                        self.delete_input_selection();
                        return true;
                    }
                }
            }
        }

        // Unified Action Registry dispatch (custom overrides + profile defaults + EN/RU).
        if is_press {
            if let Some(action) = match_action(
                key,
                self.config.keymap_profile,
                &self.config.custom_keybinds,
            ) {
                if action == ActionId::CycleChatMode && self.agent.is_busy() {
                    return true;
                }
                self.execute_action(action);
                return true;
            }
        }

        // Search navigation (F3 / Shift+F3) while search bar is active.
        if is_press && key.code == KeyCode::F(3) && self.search.active {
            if key.modifiers.contains(KeyModifiers::SHIFT) {
                self.search_prev();
            } else {
                self.search_next();
            }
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
