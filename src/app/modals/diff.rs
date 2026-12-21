use crate::app::state::{App, AppEvent};
use crate::platform::{run_command_bounded, run_command_bounded_sync, BoundedCmdError};
use crate::ui::diff_modal::DiffEntry;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use std::ffi::OsStr;
use std::path::Path;
use std::time::Duration;

const GIT_DIFF_TIMEOUT: Duration = Duration::from_secs(5);
const GIT_DIFF_MAX_BYTES: usize = 4 * 1024 * 1024;

async fn load_git_diff_entries(workspace: &str) -> (Vec<DiffEntry>, Option<String>) {
    let cwd = Path::new(workspace);
    for args in [&["diff"][..], &["diff", "--cached"][..]] {
        match run_command_bounded(
            OsStr::new("git"),
            args,
            Some(cwd),
            GIT_DIFF_TIMEOUT,
            GIT_DIFF_MAX_BYTES,
            true,
        )
        .await
        {
            Ok(out) if out.truncated => {
                let raw = String::from_utf8_lossy(&out.stdout);
                return (
                    split_git_diff_entries(&raw),
                    Some("git diff обрезан по лимиту 4 МБ".to_string()),
                );
            }
            Ok(out) if out.status.success() => {
                let raw = String::from_utf8_lossy(&out.stdout);
                if !raw.trim().is_empty() {
                    return (split_git_diff_entries(&raw), None);
                }
            }
            Err(BoundedCmdError::TimedOut) => {
                return (
                    Vec::new(),
                    Some("git diff превысил таймаут (5с)".to_string()),
                );
            }
            Ok(_) | Err(_) => {}
        }
    }
    (Vec::new(), None)
}

fn load_git_diff_entries_sync(workspace: &str) -> (Vec<DiffEntry>, Option<String>) {
    for args in [
        &["-C", workspace, "diff"][..],
        &["-C", workspace, "diff", "--cached"][..],
    ] {
        match run_command_bounded_sync(
            OsStr::new("git"),
            args,
            GIT_DIFF_TIMEOUT,
            GIT_DIFF_MAX_BYTES,
        ) {
            Ok(out) if out.truncated => {
                let raw = String::from_utf8_lossy(&out.stdout);
                return (
                    split_git_diff_entries(&raw),
                    Some("git diff обрезан по лимиту 4 МБ".to_string()),
                );
            }
            Ok(out) if out.status.success() => {
                let raw = String::from_utf8_lossy(&out.stdout);
                if !raw.trim().is_empty() {
                    return (split_git_diff_entries(&raw), None);
                }
            }
            Err(BoundedCmdError::TimedOut) => {
                return (
                    Vec::new(),
                    Some("git diff превысил таймаут (5с)".to_string()),
                );
            }
            Ok(_) | Err(_) => {}
        }
    }
    (Vec::new(), None)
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
        if !entries.is_empty() {
            self.modals.diff_req_id = self.modals.diff_req_id.wrapping_add(1);
            self.modals.diff_modal.open_with(entries);
            return;
        }

        self.modals.diff_req_id = self.modals.diff_req_id.wrapping_add(1);
        let req_id = self.modals.diff_req_id;
        let workspace = self.thread.workspace.clone();

        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            self.modals.diff_modal.open_loading();
            let tx = self.tx.clone();
            let handle = rt.spawn(async move {
                let (entries, notice) = load_git_diff_entries(&workspace).await;
                let _ = tx.send(AppEvent::DiffLoaded {
                    req_id,
                    entries,
                    notice,
                });
            });
            self.track_bg_task(handle);
        } else {
            let (entries, notice) = load_git_diff_entries_sync(&workspace);
            self.modals.diff_modal.open_with(entries);
            if let Some(msg) = notice {
                self.set_notice(msg);
            }
        }
    }

    pub(in crate::app) fn handle_diff_modal_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        let is_press = key.kind == KeyEventKind::Press;
        match key.code {
            KeyCode::Esc | KeyCode::Char('q' | 'й') if is_press => {
                self.modals.diff_modal.open = false;
                self.modals.diff_modal.loading = false;
                self.modals.diff_req_id = self.modals.diff_req_id.wrapping_add(1);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::state::{
        AgentRuntimeState, InputState, ModalState, NoticeState, ScrollState, SearchState,
        SelectionState, TrackedThread, ViewportState,
    };
    use crate::complete::CompletionState;
    use crate::config::AppConfig;
    use crate::store::{HistoryStore, StorePaths};
    use crate::theme::Theme;
    use crate::types::{ChatMode, DuoThread, OrchDirection, QuotaInfo, SafetyMode};
    use crate::ui::chat_list::ChatListState;
    use crate::ui::diff_modal::DiffModalState;
    use crate::ui::keys_modal::KeysModalState;
    use crate::ui::model_picker::ModelPickerState;
    use crate::ui::settings_modal::SettingsModalState;
    use crate::ui::theme_picker::ThemePickerState;
    use crate::ui::usage_modal::UsageModalState;
    use crossterm::event::KeyModifiers;
    use std::fs;
    use std::path::PathBuf;
    use tokio::sync::mpsc;

    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn make_diff_test_app() -> (App, Fixture) {
        let dir = std::env::temp_dir().join(format!("duo-diff-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let fixture = Fixture(dir.clone());
        let (tx, _rx) = mpsc::unbounded_channel();
        let app = App {
            config: AppConfig::default(),
            base_config: AppConfig::default(),
            active_project_config: None,
            theme: Theme::default(),
            thread: TrackedThread::new(DuoThread::new("/tmp".to_string())),
            mode: ChatMode::Gemini,
            orch_dir: OrchDirection::GeminiToGpt,
            safety: SafetyMode::Safe,
            quota: QuotaInfo::default(),
            input: InputState {
                lines: vec![String::new()],
                cursor_row: 0,
                cursor_col: 0,
                prompt_history: Vec::new(),
                bash_history: Vec::new(),
                global_prompt_history: Vec::new(),
                global_bash_history: Vec::new(),
                history_idx: None,
                history_draft: None,
                completion: CompletionState::default(),
                completion_req_id: 0,
                paste_req_id: 0,
                input_epoch: 0,
                pending_images: Vec::new(),
                draft_attachments: std::collections::HashSet::new(),
                bash_mode: false,
            },
            scroll: ScrollState::default(),
            agent: AgentRuntimeState::default(),
            spinner_tick: 0,
            modals: ModalState {
                confirmation: None,
                active_plan_confirm: None,
                active_permission: None,
                active_question: None,
                chat_list: ChatListState::default(),
                model_picker: ModelPickerState::default(),
                usage_modal: UsageModalState::default(),
                theme_picker: ThemePickerState::default(),
                settings_modal: SettingsModalState::default(),
                diff_modal: DiffModalState::default(),
                diff_req_id: 0,
                keys_modal: KeysModalState::default(),
                command_palette: crate::ui::command_palette::CommandPaletteState::default(),
            },
            prev_workspace: None,
            show_tool_details: false,
            expanded_tool_groups: std::collections::HashMap::new(),
            tool_groups_ui_rev: 0,
            focused_tool_group: None,
            tasks: Vec::new(),
            tasks_expanded: true,
            viewport: ViewportState::default(),
            selection: SelectionState::default(),
            search: SearchState::default(),
            skills: Vec::new(),
            notice: NoticeState::default(),
            recent_actions: std::collections::VecDeque::new(),
            ctrl_c_armed_at: None,
            explicit_mode: None,
            user_interacted_before_continue: false,
            needs_redraw: true,
            should_quit: false,
            tx,
            history: HistoryStore::new_sync(StorePaths::in_dir(&dir)),
            bg_tasks: Vec::new(),
        };
        (app, fixture)
    }

    #[test]
    fn diff_modal_ignores_stale_diff_loaded_after_close_or_reopen() {
        let (mut app, _fixture) = make_diff_test_app();

        app.modals.diff_modal.open_loading();
        app.modals.diff_req_id = 1;

        app.handle_diff_modal_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(!app.modals.diff_modal.open);
        assert!(!app.modals.diff_modal.loading);
        assert_eq!(app.modals.diff_req_id, 2);

        app.handle_app_event(AppEvent::DiffLoaded {
            req_id: 1,
            entries: vec![DiffEntry {
                title: "stale.rs".into(),
                diff: "+stale".into(),
            }],
            notice: Some("stale notice".into()),
        });
        assert!(!app.modals.diff_modal.open);
        assert!(app.modals.diff_modal.entries.is_empty());
        assert_eq!(app.notice.as_deref(), None);

        app.modals.diff_modal.open_loading();
        app.modals.diff_req_id = 3;

        app.handle_app_event(AppEvent::DiffLoaded {
            req_id: 2,
            entries: vec![DiffEntry {
                title: "stale2.rs".into(),
                diff: "+stale2".into(),
            }],
            notice: Some("stale notice 2".into()),
        });
        assert!(app.modals.diff_modal.open);
        assert!(app.modals.diff_modal.loading);
        assert!(app.modals.diff_modal.entries.is_empty());
        assert_eq!(app.notice.as_deref(), None);

        app.handle_app_event(AppEvent::DiffLoaded {
            req_id: 3,
            entries: vec![DiffEntry {
                title: "fresh.rs".into(),
                diff: "+fresh".into(),
            }],
            notice: Some("diff loaded".into()),
        });
        assert!(app.modals.diff_modal.open);
        assert!(!app.modals.diff_modal.loading);
        assert_eq!(app.modals.diff_modal.entries.len(), 1);
        assert_eq!(app.modals.diff_modal.entries[0].title, "fresh.rs");
        assert_eq!(app.notice.as_deref(), Some("diff loaded"));
    }
}
