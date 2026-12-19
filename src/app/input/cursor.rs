use crate::app::state::{App, InputState};

impl InputState {
    pub(in crate::app) fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
        s.char_indices()
            .nth(char_idx)
            .map(|(b, _)| b)
            .unwrap_or(s.len())
    }

    pub(in crate::app) fn is_word_char(c: char) -> bool {
        c.is_alphanumeric() || c == '_'
    }

    #[cfg(test)]
    pub(in crate::app) fn is_empty(&self) -> bool {
        self.lines.len() == 1 && self.lines[0].is_empty()
    }

    pub(in crate::app) fn move_word_left(&mut self) {
        if self.cursor_col == 0 {
            if self.cursor_row > 0 {
                self.cursor_row -= 1;
                self.cursor_col = self.lines[self.cursor_row].chars().count();
            }
            return;
        }
        let chars: Vec<char> = self.lines[self.cursor_row].chars().collect();
        let mut pos = self.cursor_col.min(chars.len());
        while pos > 0 && !Self::is_word_char(chars[pos - 1]) {
            pos -= 1;
        }
        while pos > 0 && Self::is_word_char(chars[pos - 1]) {
            pos -= 1;
        }
        self.cursor_col = pos;
    }

    pub(in crate::app) fn move_word_right(&mut self) {
        let chars: Vec<char> = self.lines[self.cursor_row].chars().collect();
        if self.cursor_col >= chars.len() {
            if self.cursor_row + 1 < self.lines.len() {
                self.cursor_row += 1;
                self.cursor_col = 0;
            }
            return;
        }
        let mut pos = self.cursor_col;
        while pos < chars.len() && !Self::is_word_char(chars[pos]) {
            pos += 1;
        }
        while pos < chars.len() && Self::is_word_char(chars[pos]) {
            pos += 1;
        }
        self.cursor_col = pos;
    }

    pub(in crate::app) fn move_left(&mut self) {
        if self.cursor_col > 0 {
            self.cursor_col -= 1;
        } else if self.cursor_row > 0 {
            self.cursor_row -= 1;
            self.cursor_col = self.lines[self.cursor_row].chars().count();
        }
    }

    pub(in crate::app) fn move_right(&mut self) {
        let len = self.lines[self.cursor_row].chars().count();
        if self.cursor_col < len {
            self.cursor_col += 1;
        } else if self.cursor_row + 1 < self.lines.len() {
            self.cursor_row += 1;
            self.cursor_col = 0;
        }
    }

    pub(in crate::app) fn move_up(&mut self) {
        if self.cursor_row > 0 {
            self.cursor_row -= 1;
            let len = self.lines[self.cursor_row].chars().count();
            self.cursor_col = self.cursor_col.min(len);
        }
    }

    pub(in crate::app) fn move_down(&mut self) {
        if self.cursor_row + 1 < self.lines.len() {
            self.cursor_row += 1;
            let len = self.lines[self.cursor_row].chars().count();
            self.cursor_col = self.cursor_col.min(len);
        }
    }
}

impl App {
    pub(super) fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
        InputState::char_to_byte_idx(s, char_idx)
    }

    pub(in crate::app) fn move_word_left(&mut self) {
        self.input.move_word_left();
        self.refresh_completion();
    }

    pub(in crate::app) fn move_word_right(&mut self) {
        self.input.move_word_right();
        self.refresh_completion();
    }

    pub(in crate::app) fn move_left(&mut self) {
        self.input.move_left();
        self.refresh_completion();
    }

    pub(in crate::app) fn move_right(&mut self) {
        self.input.move_right();
        self.refresh_completion();
    }

    pub(in crate::app) fn move_up(&mut self) {
        self.input.move_up();
        self.refresh_completion();
    }

    pub(in crate::app) fn move_down(&mut self) {
        self.input.move_down();
        self.refresh_completion();
    }
}
