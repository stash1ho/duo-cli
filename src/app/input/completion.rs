use crate::app::state::{App, AppEvent};
use crate::complete::{complete_commands, complete_files, detect_token_at_cursor, CompletionKind};

impl App {
    pub(in crate::app) fn is_skill_invocation(&self, trimmed: &str) -> bool {
        let first = trimmed.split_whitespace().next().unwrap_or("");
        self.skills.iter().any(|(s, _)| s == first)
    }

    pub(in crate::app) fn refresh_completion(&mut self) {
        let line = &self.input.lines[self.input.cursor_row];
        let Some((kind, start_col, query)) =
            detect_token_at_cursor(line, self.input.cursor_col, self.input.cursor_row)
        else {
            self.input.completion_req_id = self.input.completion_req_id.wrapping_add(1);
            self.input.completion.dismissed_token = None;
            self.input.completion.clear();
            return;
        };

        let prefix = match kind {
            CompletionKind::Command => "/",
            CompletionKind::File => "@",
        };
        let full_token = format!("{prefix}{query}");
        if self.input.completion.dismissed_token.as_ref() == Some(&(start_col, full_token)) {
            self.input.completion_req_id = self.input.completion_req_id.wrapping_add(1);
            self.input.completion.clear();
            return;
        }
        self.input.completion.dismissed_token = None;

        self.input.completion.kind = kind;
        self.input.completion.token_start_col = start_col;
        self.input.completion.query = query.clone();

        match kind {
            CompletionKind::Command => {
                self.input.completion_req_id = self.input.completion_req_id.wrapping_add(1);
                self.input.completion.items = complete_commands(&query, &self.skills);
                self.input.completion.active = !self.input.completion.items.is_empty();
                if self.input.completion.selected >= self.input.completion.items.len() {
                    self.input.completion.selected = 0;
                }
            }
            CompletionKind::File => {
                self.input.completion_req_id = self.input.completion_req_id.wrapping_add(1);
                let req_id = self.input.completion_req_id;
                let ws = self.thread.workspace.clone();
                if let Ok(handle) = tokio::runtime::Handle::try_current() {
                    let tx = self.tx.clone();
                    handle.spawn(async move {
                        if let Ok(items) =
                            tokio::task::spawn_blocking(move || complete_files(&ws, &query)).await
                        {
                            let _ = tx.send(AppEvent::FilesCompleted { req_id, items });
                        }
                    });
                } else {
                    self.input.completion.items = complete_files(&ws, &query);
                    self.input.completion.active = !self.input.completion.items.is_empty();
                    if self.input.completion.selected >= self.input.completion.items.len() {
                        self.input.completion.selected = 0;
                    }
                }
            }
        }
    }

    pub(in crate::app) fn apply_completion(&mut self) {
        let Some(item) = self.input.completion.current().cloned() else {
            self.input.completion.clear();
            return;
        };
        let start_col = self.input.completion.token_start_col;
        let line = &mut self.input.lines[self.input.cursor_row];
        let start_b = Self::char_to_byte_idx(line, start_col);
        let end_b = Self::char_to_byte_idx(line, self.input.cursor_col);

        let mut replacement = item.insert.clone();
        if !item.is_dir {
            replacement.push(' ');
        }
        line.replace_range(start_b..end_b, &replacement);
        self.input.cursor_col = start_col + replacement.chars().count();
        self.reset_history_nav();

        if item.is_dir {
            self.refresh_completion();
        } else {
            self.input.completion.clear();
        }
    }
}
