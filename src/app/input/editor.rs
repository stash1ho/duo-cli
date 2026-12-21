use crate::app::state::{App, InputState};
use crossterm::event::KeyModifiers;

impl InputState {
    pub(in crate::app) fn insert_str(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        let parts: Vec<&str> = normalized.split('\n').collect();
        if parts.len() == 1 {
            let line = &mut self.lines[self.cursor_row];
            let bidx = Self::char_to_byte_idx(line, self.cursor_col);
            line.insert_str(bidx, parts[0]);
            self.cursor_col += parts[0].chars().count();
        } else {
            let line = &mut self.lines[self.cursor_row];
            let bidx = Self::char_to_byte_idx(line, self.cursor_col);
            let tail = line.split_off(bidx);
            line.push_str(parts[0]);
            for (offset, mid) in parts[1..parts.len() - 1].iter().enumerate() {
                self.lines
                    .insert(self.cursor_row + 1 + offset, (*mid).to_string());
            }
            let last_part = parts[parts.len() - 1];
            let end_row = self.cursor_row + parts.len() - 1;
            self.lines.insert(end_row, format!("{last_part}{tail}"));
            self.cursor_row = end_row;
            self.cursor_col = last_part.chars().count();
        }
        self.reset_history_nav();
    }

    pub(in crate::app) fn insert_char(&mut self, c: char) {
        let line = &mut self.lines[self.cursor_row];
        let bidx = Self::char_to_byte_idx(line, self.cursor_col);
        line.insert(bidx, c);
        self.cursor_col += 1;
        self.reset_history_nav();
    }

    pub(in crate::app) fn insert_newline(&mut self) {
        let line = &mut self.lines[self.cursor_row];
        let bidx = Self::char_to_byte_idx(line, self.cursor_col);
        let tail = line.split_off(bidx);
        self.cursor_row += 1;
        self.cursor_col = 0;
        self.lines.insert(self.cursor_row, tail);
        self.reset_history_nav();
    }

    pub(in crate::app) fn backspace(&mut self) {
        if self.cursor_col > 0 {
            let line = &mut self.lines[self.cursor_row];
            let end_b = Self::char_to_byte_idx(line, self.cursor_col);
            let start_b = Self::char_to_byte_idx(line, self.cursor_col - 1);
            line.replace_range(start_b..end_b, "");
            self.cursor_col -= 1;
        } else if self.cursor_row > 0 {
            let cur = self.lines.remove(self.cursor_row);
            self.cursor_row -= 1;
            let prev = &mut self.lines[self.cursor_row];
            self.cursor_col = prev.chars().count();
            prev.push_str(&cur);
        }
        self.reset_history_nav();
    }

    pub(in crate::app) fn delete_char(&mut self) {
        let line = &mut self.lines[self.cursor_row];
        let len = line.chars().count();
        if self.cursor_col < len {
            let start_b = Self::char_to_byte_idx(line, self.cursor_col);
            let end_b = Self::char_to_byte_idx(line, self.cursor_col + 1);
            line.replace_range(start_b..end_b, "");
        } else if self.cursor_row + 1 < self.lines.len() {
            let next = self.lines.remove(self.cursor_row + 1);
            self.lines[self.cursor_row].push_str(&next);
        }
        self.reset_history_nav();
    }

    pub(in crate::app) fn delete_word_backward(&mut self) {
        if self.cursor_col == 0 {
            self.backspace();
            return;
        }
        let chars: Vec<char> = self.lines[self.cursor_row].chars().collect();
        let orig = self.cursor_col.min(chars.len());
        let mut pos = orig;
        while pos > 0 && !Self::is_word_char(chars[pos - 1]) {
            pos -= 1;
        }
        while pos > 0 && Self::is_word_char(chars[pos - 1]) {
            pos -= 1;
        }
        let line = &mut self.lines[self.cursor_row];
        let start_b = Self::char_to_byte_idx(line, pos);
        let end_b = Self::char_to_byte_idx(line, orig);
        line.replace_range(start_b..end_b, "");
        self.cursor_col = pos;
        self.reset_history_nav();
    }

    pub(in crate::app) fn delete_word_forward(&mut self) {
        let chars: Vec<char> = self.lines[self.cursor_row].chars().collect();
        if self.cursor_col >= chars.len() {
            self.delete_char();
            return;
        }
        let orig = self.cursor_col;
        let mut pos = orig;
        while pos < chars.len() && !Self::is_word_char(chars[pos]) {
            pos += 1;
        }
        while pos < chars.len() && Self::is_word_char(chars[pos]) {
            pos += 1;
        }
        let line = &mut self.lines[self.cursor_row];
        let start_b = Self::char_to_byte_idx(line, orig);
        let end_b = Self::char_to_byte_idx(line, pos);
        line.replace_range(start_b..end_b, "");
        self.reset_history_nav();
    }

    pub(in crate::app) fn delete_to_line_start(&mut self) {
        if self.cursor_col > 0 {
            let line = &mut self.lines[self.cursor_row];
            let end_b = Self::char_to_byte_idx(line, self.cursor_col);
            line.replace_range(0..end_b, "");
            self.cursor_col = 0;
        }
        self.reset_history_nav();
    }

    pub(in crate::app) fn delete_to_line_end(&mut self) {
        let line = &mut self.lines[self.cursor_row];
        let start_b = Self::char_to_byte_idx(line, self.cursor_col);
        if start_b < line.len() {
            line.truncate(start_b);
        }
        self.reset_history_nav();
    }

    pub(in crate::app) fn take_text(&mut self) -> String {
        let joined = self.lines.join("\n");
        self.lines = vec![String::new()];
        self.cursor_row = 0;
        self.cursor_col = 0;
        self.reset_history_nav();
        self.completion.dismissed_token = None;
        self.completion.clear();
        joined
    }
}

impl App {
    pub(in crate::app) fn handle_enter_key(&mut self, modifiers: KeyModifiers, is_press: bool) {
        if modifiers.contains(KeyModifiers::SHIFT) || modifiers.contains(KeyModifiers::ALT) {
            self.insert_newline();
            return;
        }
        if !is_press {
            return;
        }
        let line = &self.input.lines[self.input.cursor_row];
        let bidx = InputState::char_to_byte_idx(line, self.input.cursor_col);
        let bs_count = line[..bidx]
            .chars()
            .rev()
            .take_while(|&c| c == '\\')
            .count();
        if bs_count % 2 == 1 {
            self.backspace();
            self.insert_newline();
        } else if bs_count >= 2 {
            self.backspace();
            self.submit_input();
        } else {
            self.submit_input();
        }
    }

    pub(in crate::app) fn insert_str(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if self.selection.input_anchor.is_some() {
            self.delete_input_selection();
        }
        self.input.insert_str(text);
        self.refresh_completion();
    }

    pub(in crate::app) fn insert_char(&mut self, c: char) {
        if self.selection.input_anchor.is_some() {
            self.delete_input_selection();
        }
        self.input.insert_char(c);
        self.refresh_completion();
    }

    pub(in crate::app) fn insert_newline(&mut self) {
        if self.selection.input_anchor.is_some() {
            self.delete_input_selection();
        }
        self.input.insert_newline();
        self.refresh_completion();
    }

    pub(in crate::app) fn backspace(&mut self) {
        self.input.backspace();
        self.refresh_completion();
    }

    pub(in crate::app) fn delete_char(&mut self) {
        self.input.delete_char();
        self.refresh_completion();
    }

    pub(in crate::app) fn delete_word_backward(&mut self) {
        self.input.delete_word_backward();
        self.refresh_completion();
    }

    pub(in crate::app) fn delete_word_forward(&mut self) {
        self.input.delete_word_forward();
        self.refresh_completion();
    }

    pub(in crate::app) fn delete_to_line_start(&mut self) {
        self.input.delete_to_line_start();
        self.refresh_completion();
    }

    pub(in crate::app) fn delete_to_line_end(&mut self) {
        self.input.delete_to_line_end();
        self.refresh_completion();
    }

    pub(in crate::app) fn take_input_text(&mut self) -> String {
        self.selection.input_anchor = None;
        self.invalidate_pending_paste();
        self.input.take_text()
    }
}
