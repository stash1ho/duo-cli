use crate::app::state::{App, InputState};
use crate::store::save_input_history;

impl InputState {
    pub(in crate::app) fn reset_history_nav(&mut self) {
        self.history_idx = None;
        self.history_draft = None;
    }

    pub(in crate::app) fn push_history_entry(hist: &mut Vec<String>, entry: &str) {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            return;
        }
        if hist.last().is_some_and(|last| last == entry) {
            return;
        }
        while hist.len() >= 200 {
            hist.remove(0);
        }
        hist.push(entry.to_string());
    }

    fn active_history(&self) -> &[String] {
        if self.bash_mode {
            &self.bash_history
        } else {
            &self.prompt_history
        }
    }

    pub(in crate::app) fn history_up(&mut self) {
        let len = self.active_history().len();
        if len == 0 {
            return;
        }
        let next_idx = match self.history_idx {
            None => {
                self.history_draft = Some(self.lines.clone());
                len - 1
            }
            Some(idx) => idx.saturating_sub(1),
        };
        let entry = self.active_history()[next_idx].clone();
        self.lines = entry.split('\n').map(String::from).collect();
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
        self.history_idx = Some(next_idx);
        self.cursor_row = 0;
        self.cursor_col = self.lines[0].chars().count();
    }

    pub(in crate::app) fn history_down(&mut self) {
        let Some(idx) = self.history_idx else {
            return;
        };
        let len = self.active_history().len();
        if idx + 1 < len {
            let next_idx = idx + 1;
            let entry = self.active_history()[next_idx].clone();
            self.lines = entry.split('\n').map(String::from).collect();
            if self.lines.is_empty() {
                self.lines.push(String::new());
            }
            self.history_idx = Some(next_idx);
        } else {
            let mut restored = self
                .history_draft
                .take()
                .unwrap_or_else(|| vec![String::new()]);
            if restored.is_empty() {
                restored.push(String::new());
            }
            self.lines = restored;
            self.history_idx = None;
        }
        self.cursor_row = self.lines.len() - 1;
        self.cursor_col = self.lines[self.cursor_row].chars().count();
    }
}

impl App {
    pub(in crate::app) fn record_history(&mut self, bash: bool, entry: &str) {
        if bash {
            InputState::push_history_entry(&mut self.input.bash_history, entry);
            InputState::push_history_entry(&mut self.input.global_bash_history, entry);
        } else {
            InputState::push_history_entry(&mut self.input.prompt_history, entry);
            InputState::push_history_entry(&mut self.input.global_prompt_history, entry);
        }
        if self.config.persist_input_history {
            if let Ok(rt) = tokio::runtime::Handle::try_current() {
                let prompt = self.input.global_prompt_history.clone();
                let bash_hist = self.input.global_bash_history.clone();
                rt.spawn(async move {
                    let _ = tokio::task::spawn_blocking(move || {
                        save_input_history(&prompt, &bash_hist)
                    })
                    .await;
                });
            }
        }
    }

    pub(in crate::app) fn reset_history_nav(&mut self) {
        self.input.reset_history_nav();
    }

    pub(in crate::app) fn push_history_entry(hist: &mut Vec<String>, entry: &str) {
        InputState::push_history_entry(hist, entry);
    }

    pub(in crate::app) fn history_up(&mut self) {
        self.input.history_up();
        self.refresh_completion();
    }

    pub(in crate::app) fn history_down(&mut self) {
        self.input.history_down();
        self.refresh_completion();
    }
}
