use crate::app::state::App;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

impl App {
    pub(in crate::app) fn open_search(&mut self, initial_query: Option<&str>) {
        self.search.active = true;
        if let Some(q) = initial_query {
            let trimmed = q.trim();
            if !trimmed.is_empty() {
                self.search.query = trimmed.to_string();
                self.search.typing = false;
                self.search.current = 0;
                self.search.pending_jump = true;
                return;
            }
        }
        self.search.typing = true;
        self.search.pending_jump = !self.search.query.is_empty();
    }

    pub(in crate::app) fn close_search(&mut self) {
        self.search.active = false;
        self.search.typing = false;
        self.search.query.clear();
        self.search.matches.clear();
        self.search.current = 0;
        self.search.pending_jump = false;
    }

    pub(in crate::app) fn jump_to_current_search_match(&mut self) {
        let Some(&match_line) = self.search.matches.get(self.search.current) else {
            return;
        };
        let half = (self.feed_rect.height as usize) / 2;
        let target = match_line.saturating_sub(half).min(self.scroll.max);
        self.scroll.anim_target = None;
        self.scroll.anim_pos = None;
        self.scroll.anchor_top = if target >= self.scroll.max {
            None
        } else {
            Some(target)
        };
    }

    pub(in crate::app) fn search_next(&mut self) {
        if self.search.matches.is_empty() {
            if !self.search.query.is_empty() {
                self.set_notice("Совпадений не найдено");
            }
            return;
        }
        self.search.current = (self.search.current + 1) % self.search.matches.len();
        self.jump_to_current_search_match();
    }

    pub(in crate::app) fn search_prev(&mut self) {
        if self.search.matches.is_empty() {
            if !self.search.query.is_empty() {
                self.set_notice("Совпадений не найдено");
            }
            return;
        }
        self.search.current = if self.search.current == 0 {
            self.search.matches.len() - 1
        } else {
            self.search.current - 1
        };
        self.jump_to_current_search_match();
    }

    pub(in crate::app) fn handle_search_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        let is_press = key.kind == KeyEventKind::Press;
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            if let KeyCode::Char(c) = key.code {
                let lc = c.to_lowercase().next().unwrap_or(c);
                match lc {
                    'n' | 'т' => {
                        self.search_next();
                        return;
                    }
                    'p' | 'з' => {
                        self.search_prev();
                        return;
                    }
                    'w' | 'ц' => {
                        self.search.query.clear();
                        self.search.matches.clear();
                        self.search.current = 0;
                        return;
                    }
                    _ => {}
                }
            }
        }
        match key.code {
            KeyCode::Esc if is_press => self.close_search(),
            KeyCode::Enter | KeyCode::Tab if is_press => {
                self.search.typing = false;
                if self.search.matches.is_empty() {
                    self.search.pending_jump = !self.search.query.is_empty();
                } else {
                    self.jump_to_current_search_match();
                }
            }
            KeyCode::Down => self.search_next(),
            KeyCode::Up => self.search_prev(),
            KeyCode::F(3) if is_press => {
                if key.modifiers.contains(KeyModifiers::SHIFT) {
                    self.search_prev();
                } else {
                    self.search_next();
                }
            }
            KeyCode::Backspace => {
                self.search.query.pop();
                self.search.current = 0;
                self.search.pending_jump = !self.search.query.is_empty();
            }
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                self.search.query.push(c);
                self.search.current = 0;
                self.search.pending_jump = true;
            }
            _ => {}
        }
    }
}
