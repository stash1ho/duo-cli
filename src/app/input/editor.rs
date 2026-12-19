use crate::app::state::App;
use crossterm::event::KeyModifiers;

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
        let bidx = Self::char_to_byte_idx(line, self.input.cursor_col);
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
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        let parts: Vec<&str> = normalized.split('\n').collect();
        if parts.len() == 1 {
            let line = &mut self.input.lines[self.input.cursor_row];
            let bidx = Self::char_to_byte_idx(line, self.input.cursor_col);
            line.insert_str(bidx, parts[0]);
            self.input.cursor_col += parts[0].chars().count();
        } else {
            let line = &mut self.input.lines[self.input.cursor_row];
            let bidx = Self::char_to_byte_idx(line, self.input.cursor_col);
            let tail = line.split_off(bidx);
            line.push_str(parts[0]);
            for (offset, mid) in parts[1..parts.len() - 1].iter().enumerate() {
                self.input
                    .lines
                    .insert(self.input.cursor_row + 1 + offset, (*mid).to_string());
            }
            let last_part = parts[parts.len() - 1];
            let end_row = self.input.cursor_row + parts.len() - 1;
            self.input
                .lines
                .insert(end_row, format!("{last_part}{tail}"));
            self.input.cursor_row = end_row;
            self.input.cursor_col = last_part.chars().count();
        }
        self.reset_history_nav();
        self.refresh_completion();
    }

    // ---- UTF-8 safe multi-line editor helpers ----

    pub(in crate::app) fn insert_char(&mut self, c: char) {
        if self.selection.input_anchor.is_some() {
            self.delete_input_selection();
        }
        let line = &mut self.input.lines[self.input.cursor_row];
        let bidx = Self::char_to_byte_idx(line, self.input.cursor_col);
        line.insert(bidx, c);
        self.input.cursor_col += 1;
        self.reset_history_nav();
        self.refresh_completion();
    }

    pub(in crate::app) fn insert_newline(&mut self) {
        if self.selection.input_anchor.is_some() {
            self.delete_input_selection();
        }
        let line = &mut self.input.lines[self.input.cursor_row];
        let bidx = Self::char_to_byte_idx(line, self.input.cursor_col);
        let tail = line.split_off(bidx);
        self.input.cursor_row += 1;
        self.input.cursor_col = 0;
        self.input.lines.insert(self.input.cursor_row, tail);
        self.reset_history_nav();
        self.refresh_completion();
    }

    pub(in crate::app) fn backspace(&mut self) {
        if self.input.cursor_col > 0 {
            let line = &mut self.input.lines[self.input.cursor_row];
            let end_b = Self::char_to_byte_idx(line, self.input.cursor_col);
            let start_b = Self::char_to_byte_idx(line, self.input.cursor_col - 1);
            line.replace_range(start_b..end_b, "");
            self.input.cursor_col -= 1;
        } else if self.input.cursor_row > 0 {
            let cur = self.input.lines.remove(self.input.cursor_row);
            self.input.cursor_row -= 1;
            let prev = &mut self.input.lines[self.input.cursor_row];
            self.input.cursor_col = prev.chars().count();
            prev.push_str(&cur);
        }
        self.reset_history_nav();
        self.refresh_completion();
    }

    pub(in crate::app) fn delete_char(&mut self) {
        let line = &mut self.input.lines[self.input.cursor_row];
        let len = line.chars().count();
        if self.input.cursor_col < len {
            let start_b = Self::char_to_byte_idx(line, self.input.cursor_col);
            let end_b = Self::char_to_byte_idx(line, self.input.cursor_col + 1);
            line.replace_range(start_b..end_b, "");
        } else if self.input.cursor_row + 1 < self.input.lines.len() {
            let next = self.input.lines.remove(self.input.cursor_row + 1);
            self.input.lines[self.input.cursor_row].push_str(&next);
        }
        self.reset_history_nav();
        self.refresh_completion();
    }

    pub(in crate::app) fn delete_word_backward(&mut self) {
        if self.input.cursor_col == 0 {
            self.backspace();
            return;
        }
        let chars: Vec<char> = self.input.lines[self.input.cursor_row].chars().collect();
        let orig = self.input.cursor_col.min(chars.len());
        let mut pos = orig;
        while pos > 0 && !Self::is_word_char(chars[pos - 1]) {
            pos -= 1;
        }
        while pos > 0 && Self::is_word_char(chars[pos - 1]) {
            pos -= 1;
        }
        let line = &mut self.input.lines[self.input.cursor_row];
        let start_b = Self::char_to_byte_idx(line, pos);
        let end_b = Self::char_to_byte_idx(line, orig);
        line.replace_range(start_b..end_b, "");
        self.input.cursor_col = pos;
        self.reset_history_nav();
        self.refresh_completion();
    }

    pub(in crate::app) fn delete_word_forward(&mut self) {
        let chars: Vec<char> = self.input.lines[self.input.cursor_row].chars().collect();
        if self.input.cursor_col >= chars.len() {
            self.delete_char();
            return;
        }
        let orig = self.input.cursor_col;
        let mut pos = orig;
        while pos < chars.len() && !Self::is_word_char(chars[pos]) {
            pos += 1;
        }
        while pos < chars.len() && Self::is_word_char(chars[pos]) {
            pos += 1;
        }
        let line = &mut self.input.lines[self.input.cursor_row];
        let start_b = Self::char_to_byte_idx(line, orig);
        let end_b = Self::char_to_byte_idx(line, pos);
        line.replace_range(start_b..end_b, "");
        self.reset_history_nav();
        self.refresh_completion();
    }

    pub(in crate::app) fn delete_to_line_start(&mut self) {
        if self.input.cursor_col > 0 {
            let line = &mut self.input.lines[self.input.cursor_row];
            let end_b = Self::char_to_byte_idx(line, self.input.cursor_col);
            line.replace_range(0..end_b, "");
            self.input.cursor_col = 0;
        }
        self.reset_history_nav();
        self.refresh_completion();
    }

    pub(in crate::app) fn delete_to_line_end(&mut self) {
        let line = &mut self.input.lines[self.input.cursor_row];
        let start_b = Self::char_to_byte_idx(line, self.input.cursor_col);
        if start_b < line.len() {
            line.truncate(start_b);
        }
        self.reset_history_nav();
        self.refresh_completion();
    }

    pub(in crate::app) fn take_input_text(&mut self) -> String {
        let joined = self.input.lines.join("\n");
        self.input.lines = vec![String::new()];
        self.input.cursor_row = 0;
        self.input.cursor_col = 0;
        self.selection.input_anchor = None;
        self.reset_history_nav();
        self.input.completion.dismissed_token = None;
        self.input.completion.clear();
        joined
    }
}
