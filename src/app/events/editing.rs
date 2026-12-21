use crate::app::state::App;
use crate::config::KeymapProfile;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

impl App {
    pub(super) fn control_key(&mut self, key: KeyEvent) -> bool {
        // Readline editing & scroll shortcuts (EN + RU layouts)
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char(c) => {
                    let lc = c.to_lowercase().next().unwrap_or(c);
                    match lc {
                        'a' | 'ф' => {
                            self.selection.input_anchor = None;
                            self.input.cursor_col = 0;
                            self.refresh_completion();
                            return true;
                        }
                        'e' | 'у' => {
                            self.selection.input_anchor = None;
                            self.input.cursor_col =
                                self.input.lines[self.input.cursor_row].chars().count();
                            self.refresh_completion();
                            return true;
                        }
                        'b' | 'и' => {
                            self.selection.input_anchor = None;
                            self.move_left();
                            return true;
                        }
                        'f' | 'а' if self.config.keymap_profile == KeymapProfile::Readline => {
                            self.selection.input_anchor = None;
                            self.move_right();
                            return true;
                        }
                        'd' | 'в' if self.config.keymap_profile == KeymapProfile::Readline => {
                            self.delete_char();
                            return true;
                        }
                        'w' | 'ц' => {
                            self.delete_word_backward();
                            return true;
                        }
                        'u' | 'г' => {
                            self.delete_to_line_start();
                            return true;
                        }
                        'k' | 'л' => {
                            self.delete_to_line_end();
                            return true;
                        }
                        'j' | 'о' => {
                            self.insert_newline();
                            return true;
                        }
                        _ => {}
                    }
                }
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
                KeyCode::Up => {
                    self.scroll_up(5);
                    return true;
                }
                KeyCode::Down => {
                    self.scroll_down(5);
                    return true;
                }
                _ => {}
            }
        }

        false
    }

    pub(super) fn editor_key(&mut self, key: KeyEvent) {
        let is_press = key.kind == KeyEventKind::Press;
        if let Some(gid) = self.focused_tool_group.clone() {
            if is_press {
                match key.code {
                    KeyCode::Enter | KeyCode::Char(' ') if key.modifiers.is_empty() => {
                        self.toggle_tool_group(&gid, None);
                        return;
                    }
                    KeyCode::Esc => {
                        self.focused_tool_group = None;
                        self.tool_groups_ui_rev = self.tool_groups_ui_rev.wrapping_add(1);
                        self.needs_redraw = true;
                        return;
                    }
                    _ => {
                        self.focused_tool_group = None;
                        self.tool_groups_ui_rev = self.tool_groups_ui_rev.wrapping_add(1);
                    }
                }
            }
        }
        match key.code {
            KeyCode::Esc if is_press => {
                if self.selection.mouse.is_some() || self.selection.input_anchor.is_some() {
                    self.selection.mouse = None;
                    self.selection.input_anchor = None;
                } else if self.input.completion.active {
                    self.input.completion.dismiss();
                } else if self.search.active {
                    self.close_search();
                } else if self.agent.busy_label.is_some() {
                    self.cancel_active();
                    if !self.agent.queued_prompts.is_empty() && self.pop_queued_to_input() {
                        self.set_notice("Остановлено · запрос из очереди возвращён в поле ввода");
                    }
                } else if self.input.bash_mode {
                    self.set_bash_mode(false);
                    self.clear_notice();
                } else if !self.agent.queued_prompts.is_empty()
                    && self.input.lines.len() == 1
                    && self.input.lines[0].is_empty()
                {
                    if self.pop_queued_to_input() {
                        self.set_notice("Запрос из очереди возвращён в поле ввода");
                    }
                } else if self.is_scrolled_up() {
                    self.scroll_to_bottom();
                } else {
                    self.clear_notice();
                }
            }
            KeyCode::Tab if is_press => {
                if self.input.completion.active {
                    self.apply_completion();
                }
            }
            KeyCode::PageUp => {
                self.scroll_up(10);
            }
            KeyCode::PageDown => {
                self.scroll_down(10);
            }
            KeyCode::Enter => {
                self.handle_enter_key(key.modifiers, is_press);
            }
            KeyCode::Backspace => {
                if self.delete_input_selection() {
                    return;
                }
                if self.input.bash_mode
                    && self.input.lines.len() == 1
                    && self.input.lines[0].is_empty()
                {
                    if is_press {
                        self.set_bash_mode(false);
                        self.clear_notice();
                    }
                    return;
                }
                self.backspace();
            }
            KeyCode::Delete => {
                if !self.delete_input_selection() {
                    self.delete_char();
                }
            }
            KeyCode::Left => {
                if key.modifiers.contains(KeyModifiers::SHIFT) {
                    self.selection
                        .input_anchor
                        .get_or_insert((self.input.cursor_row, self.input.cursor_col));
                } else {
                    self.selection.input_anchor = None;
                }
                self.move_left();
            }
            KeyCode::Right => {
                if key.modifiers.contains(KeyModifiers::SHIFT) {
                    self.selection
                        .input_anchor
                        .get_or_insert((self.input.cursor_row, self.input.cursor_col));
                } else {
                    self.selection.input_anchor = None;
                }
                self.move_right();
            }
            KeyCode::Up => {
                if key.modifiers.contains(KeyModifiers::ALT)
                    && !self.agent.queued_prompts.is_empty()
                {
                    if self.pop_queued_to_input() {
                        self.set_notice("Запрос из очереди возвращён в поле ввода");
                    } else {
                        self.set_notice("Очистите поле ввода перед возвратом из очереди");
                    }
                } else if key.modifiers.contains(KeyModifiers::SHIFT) {
                    self.selection
                        .input_anchor
                        .get_or_insert((self.input.cursor_row, self.input.cursor_col));
                    self.move_up();
                } else if self.input.completion.active {
                    self.input.completion.move_up();
                } else {
                    self.selection.input_anchor = None;
                    if self.input.cursor_row > 0 {
                        self.move_up();
                    } else {
                        self.history_up();
                    }
                }
            }
            KeyCode::Down => {
                if key.modifiers.contains(KeyModifiers::SHIFT) {
                    self.selection
                        .input_anchor
                        .get_or_insert((self.input.cursor_row, self.input.cursor_col));
                    self.move_down();
                } else if self.input.completion.active {
                    self.input.completion.move_down();
                } else {
                    self.selection.input_anchor = None;
                    if self.input.cursor_row + 1 < self.input.lines.len() {
                        self.move_down();
                    } else {
                        self.history_down();
                    }
                }
            }
            KeyCode::Home => {
                if key.modifiers.contains(KeyModifiers::SHIFT) {
                    self.selection
                        .input_anchor
                        .get_or_insert((self.input.cursor_row, self.input.cursor_col));
                } else {
                    self.selection.input_anchor = None;
                }
                self.input.cursor_col = 0;
                self.refresh_completion();
            }
            KeyCode::End => {
                if key.modifiers.contains(KeyModifiers::SHIFT) {
                    self.selection
                        .input_anchor
                        .get_or_insert((self.input.cursor_row, self.input.cursor_col));
                    self.input.cursor_col = self.input.lines[self.input.cursor_row].chars().count();
                    self.refresh_completion();
                } else {
                    self.selection.input_anchor = None;
                    if self.input.lines.len() == 1
                        && self.input.lines[0].is_empty()
                        && self.is_scrolled_up()
                    {
                        self.scroll_to_bottom();
                    } else {
                        self.input.cursor_col =
                            self.input.lines[self.input.cursor_row].chars().count();
                        self.refresh_completion();
                    }
                }
            }
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                if is_press
                    && self.search.active
                    && !self.search.typing
                    && self.input.lines.len() == 1
                    && self.input.lines[0].is_empty()
                {
                    match c {
                        'n' | 'т' => {
                            self.search_next();
                            return;
                        }
                        'N' | 'Т' => {
                            self.search_prev();
                            return;
                        }
                        '/' => {
                            self.search.typing = true;
                            return;
                        }
                        _ => {}
                    }
                }
                if is_press
                    && c == '?'
                    && !self.input.bash_mode
                    && !self.input.completion.active
                    && self.input.lines.len() == 1
                    && self.input.lines[0].is_empty()
                {
                    self.open_keys_modal();
                    return;
                }
                if is_press
                    && c == '!'
                    && !self.input.bash_mode
                    && self.input.lines.len() == 1
                    && self.input.lines[0].is_empty()
                {
                    self.set_bash_mode(true);
                    self.set_notice("Режим BASH (!) — Enter выполнить, Esc / Backspace выйти");
                    return;
                }
                self.insert_char(c);
            }
            _ => {}
        }
    }
}
