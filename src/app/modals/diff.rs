use crate::app::state::App;
use crate::ui::diff_modal::DiffEntry;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use std::process::Command as StdCommand;

impl App {
    pub(in crate::app) fn open_diff_modal(&mut self) {
        let mut entries = Vec::new();
        for m in &self.thread.messages {
            if let Some(ref d) = m.tool_diff {
                if !d.trim().is_empty() {
                    let title = m
                        .tool_target
                        .clone()
                        .filter(|t| !t.trim().is_empty())
                        .unwrap_or_else(|| m.content.clone());
                    entries.push(DiffEntry {
                        title,
                        diff: d.clone(),
                    });
                }
            }
        }
        if entries.is_empty() {
            for args in [&["diff"][..], &["diff", "--cached"][..]] {
                if let Ok(out) = StdCommand::new("git")
                    .arg("-C")
                    .arg(&self.thread.workspace)
                    .args(args)
                    .output()
                {
                    if out.status.success() {
                        let raw = String::from_utf8_lossy(&out.stdout).to_string();
                        if !raw.trim().is_empty() {
                            entries.extend(Self::split_git_diff_entries(&raw));
                            break;
                        }
                    }
                }
            }
        }
        self.modals.diff_modal.open_with(entries);
    }

    fn split_git_diff_entries(raw: &str) -> Vec<DiffEntry> {
        let mut entries = Vec::new();
        let mut cur_title = "git diff".to_string();
        let mut cur_lines: Vec<&str> = Vec::new();
        for line in raw.lines() {
            if line.starts_with("diff --git ") {
                if !cur_lines.is_empty() {
                    entries.push(DiffEntry {
                        title: cur_title.clone(),
                        diff: cur_lines.join("\n"),
                    });
                    cur_lines.clear();
                }
                cur_title = line
                    .split_whitespace()
                    .nth(3)
                    .map(|s| s.strip_prefix("b/").unwrap_or(s).to_string())
                    .unwrap_or_else(|| "git diff".to_string());
            }
            cur_lines.push(line);
        }
        if !cur_lines.is_empty() {
            entries.push(DiffEntry {
                title: cur_title,
                diff: cur_lines.join("\n"),
            });
        }
        entries
    }

    pub(in crate::app) fn handle_diff_modal_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        let is_press = key.kind == KeyEventKind::Press;
        match key.code {
            KeyCode::Esc | KeyCode::Char('q' | 'й') if is_press => {
                self.modals.diff_modal.open = false
            }
            KeyCode::Char('c' | 'C' | 'с' | 'С') if is_press => {
                if let Some(entry) = self.modals.diff_modal.current_entry() {
                    let text = entry.diff.clone();
                    self.copy_text_to_clipboard(text, "Diff скопирован");
                } else {
                    self.set_notice("Нет diff для копирования");
                }
            }
            KeyCode::Left | KeyCode::BackTab if is_press => self.modals.diff_modal.prev_entry(),
            KeyCode::Right | KeyCode::Tab if is_press => self.modals.diff_modal.next_entry(),
            KeyCode::Up | KeyCode::Char('k' | 'л') => {
                self.modals.diff_modal.scroll = self.modals.diff_modal.scroll.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j' | 'о') => {
                self.modals.diff_modal.scroll = self.modals.diff_modal.scroll.saturating_add(1);
            }
            KeyCode::PageUp => {
                self.modals.diff_modal.scroll = self.modals.diff_modal.scroll.saturating_sub(10);
            }
            KeyCode::PageDown => {
                self.modals.diff_modal.scroll = self.modals.diff_modal.scroll.saturating_add(10);
            }
            KeyCode::Home => {
                self.modals.diff_modal.scroll = 0;
            }
            _ => {}
        }
    }
}
