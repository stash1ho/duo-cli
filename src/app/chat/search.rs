use crate::app::state::{App, SearchState};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

impl SearchState {
    pub(in crate::app) fn open(&mut self, initial_query: Option<&str>) {
        self.active = true;
        if let Some(q) = initial_query {
            let trimmed = q.trim();
            if !trimmed.is_empty() {
                self.query = trimmed.to_string();
                self.typing = false;
                self.current = 0;
                self.pending_jump = true;
                return;
            }
        }
        self.typing = true;
        self.pending_jump = !self.query.is_empty();
    }

    pub(in crate::app) fn close(&mut self) {
        self.active = false;
        self.typing = false;
        self.query.clear();
        self.matches.clear();
        self.current = 0;
        self.pending_jump = false;
    }

    pub(in crate::app) fn clear_query(&mut self) {
        self.query.clear();
        self.matches.clear();
        self.current = 0;
    }

    pub(in crate::app) fn sync_matches(&mut self, matches: Vec<usize>) {
        self.matches = matches;
        if self.matches.is_empty() {
            self.current = 0;
        } else if self.current >= self.matches.len() {
            self.current = self.matches.len() - 1;
        }
    }

    pub(in crate::app) fn active_line(&self) -> Option<usize> {
        self.matches.get(self.current).copied()
    }

    pub(in crate::app) fn advance_next(&mut self) -> bool {
        if self.matches.is_empty() {
            return false;
        }
        self.current = (self.current + 1) % self.matches.len();
        true
    }

    pub(in crate::app) fn advance_prev(&mut self) -> bool {
        if self.matches.is_empty() {
            return false;
        }
        self.current = if self.current == 0 {
            self.matches.len() - 1
        } else {
            self.current - 1
        };
        true
    }

    pub(in crate::app) fn jump_target(&self, feed_height: u16, max_scroll: usize) -> Option<usize> {
        let match_line = self.active_line()?;
        let half = (feed_height as usize) / 2;
        Some(match_line.saturating_sub(half).min(max_scroll))
    }
}

impl App {
    pub(in crate::app) fn open_search(&mut self, initial_query: Option<&str>) {
        self.search.open(initial_query);
    }

    pub(in crate::app) fn close_search(&mut self) {
        self.search.close();
    }

    pub(in crate::app) fn jump_to_current_search_match(&mut self) {
        let Some(target) = self
            .search
            .jump_target(self.viewport.feed_rect.height, self.scroll.max)
        else {
            return;
        };
        self.scroll.anim_target = None;
        self.scroll.anim_pos = None;
        self.scroll.anchor_top = if target >= self.scroll.max {
            None
        } else {
            Some(target)
        };
    }

    pub(in crate::app) fn search_next(&mut self) {
        if !self.search.advance_next() {
            if !self.search.query.is_empty() {
                self.set_notice("Совпадений не найдено");
            }
            return;
        }
        self.jump_to_current_search_match();
    }

    pub(in crate::app) fn search_prev(&mut self) {
        if !self.search.advance_prev() {
            if !self.search.query.is_empty() {
                self.set_notice("Совпадений не найдено");
            }
            return;
        }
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
                        self.search.clear_query();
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
