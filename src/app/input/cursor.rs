use crate::app::state::App;

impl App {
    pub(super) fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
        s.char_indices()
            .nth(char_idx)
            .map(|(b, _)| b)
            .unwrap_or(s.len())
    }

    pub(super) fn is_word_char(c: char) -> bool {
        c.is_alphanumeric() || c == '_'
    }

    pub(in crate::app) fn move_word_left(&mut self) {
        if self.input.cursor_col == 0 {
            if self.input.cursor_row > 0 {
                self.input.cursor_row -= 1;
                self.input.cursor_col = self.input.lines[self.input.cursor_row].chars().count();
            }
            self.refresh_completion();
            return;
        }
        let chars: Vec<char> = self.input.lines[self.input.cursor_row].chars().collect();
        let mut pos = self.input.cursor_col.min(chars.len());
        while pos > 0 && !Self::is_word_char(chars[pos - 1]) {
            pos -= 1;
        }
        while pos > 0 && Self::is_word_char(chars[pos - 1]) {
            pos -= 1;
        }
        self.input.cursor_col = pos;
        self.refresh_completion();
    }

    pub(in crate::app) fn move_word_right(&mut self) {
        let chars: Vec<char> = self.input.lines[self.input.cursor_row].chars().collect();
        if self.input.cursor_col >= chars.len() {
            if self.input.cursor_row + 1 < self.input.lines.len() {
                self.input.cursor_row += 1;
                self.input.cursor_col = 0;
            }
            self.refresh_completion();
            return;
        }
        let mut pos = self.input.cursor_col;
        while pos < chars.len() && !Self::is_word_char(chars[pos]) {
            pos += 1;
        }
        while pos < chars.len() && Self::is_word_char(chars[pos]) {
            pos += 1;
        }
        self.input.cursor_col = pos;
        self.refresh_completion();
    }

    pub(in crate::app) fn move_left(&mut self) {
        if self.input.cursor_col > 0 {
            self.input.cursor_col -= 1;
        } else if self.input.cursor_row > 0 {
            self.input.cursor_row -= 1;
            self.input.cursor_col = self.input.lines[self.input.cursor_row].chars().count();
        }
        self.refresh_completion();
    }

    pub(in crate::app) fn move_right(&mut self) {
        let len = self.input.lines[self.input.cursor_row].chars().count();
        if self.input.cursor_col < len {
            self.input.cursor_col += 1;
        } else if self.input.cursor_row + 1 < self.input.lines.len() {
            self.input.cursor_row += 1;
            self.input.cursor_col = 0;
        }
        self.refresh_completion();
    }

    pub(in crate::app) fn move_up(&mut self) {
        if self.input.cursor_row > 0 {
            self.input.cursor_row -= 1;
            let len = self.input.lines[self.input.cursor_row].chars().count();
            self.input.cursor_col = self.input.cursor_col.min(len);
        }
        self.refresh_completion();
    }

    pub(in crate::app) fn move_down(&mut self) {
        if self.input.cursor_row + 1 < self.input.lines.len() {
            self.input.cursor_row += 1;
            let len = self.input.lines[self.input.cursor_row].chars().count();
            self.input.cursor_col = self.input.cursor_col.min(len);
        }
        self.refresh_completion();
    }
}
