use crate::app::state::App;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

impl App {
    pub(in crate::app) fn confirmation_key(&mut self, key: KeyEvent) {
        use crate::ui::Destructive;
        if key.kind != KeyEventKind::Press {
            return;
        }
        let Some(mut c) = self.modals.confirmation.take() else {
            return;
        };
        match key.code {
            KeyCode::Esc | KeyCode::Char('n' | 'N' | 'н' | 'Н') => {
                if c.action == Destructive::DeleteChat {
                    self.modals.chat_list.pending_delete = None;
                }
                return;
            }
            KeyCode::Char('c' | 'с') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if c.action == Destructive::DeleteChat {
                    self.modals.chat_list.pending_delete = None;
                }
                return;
            }
            KeyCode::Enter if !c.accept => {
                if c.action == Destructive::DeleteChat {
                    self.modals.chat_list.pending_delete = None;
                }
                return;
            }
            KeyCode::Enter | KeyCode::Char('y' | 'Y' | 'д' | 'Д')
                if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT => {}
            code => {
                if matches!(
                    code,
                    KeyCode::Left | KeyCode::Right | KeyCode::Tab | KeyCode::BackTab
                ) {
                    c.accept = !c.accept;
                }
                self.modals.confirmation = Some(c);
                return;
            }
        }
        match c.action {
            Destructive::ResetKeys => {
                self.base_config.custom_keybinds.clear();
                self.save_keybind_config("Назначения сброшены");
            }
            Destructive::DeleteChat => {
                if let Some(entry) = self.modals.chat_list.pending_delete.take() {
                    let key = crate::store::chat_entry_key(&entry);
                    let old_title = entry.title.clone();
                    let was_active =
                        entry.duo_thread_id.as_deref() == Some(self.thread.id.as_str());
                    let del_res = self.history.delete_chat(
                        key.clone(),
                        entry.duo_thread_id.clone(),
                        entry.agy_id.clone(),
                        entry.codex_id.clone(),
                    );
                    self.modals
                        .chat_list
                        .items
                        .retain(|it| crate::store::chat_entry_key(it) != key);
                    self.modals.chat_list.reindex();
                    let max_idx = self.modals.chat_list.filtered().len().saturating_sub(1);
                    self.modals.chat_list.selected = self.modals.chat_list.selected.min(max_idx);
                    if was_active {
                        self.reset_to_new_chat(false);
                    }
                    match del_res {
                        Ok(()) => self.set_notice(format!("Чат удалён: {old_title}")),
                        Err(e) => self.set_notice(format!("Ошибка сохранения: {e}")),
                    }
                }
            }
            Destructive::ClearChat => {
                if self.agent.is_busy() {
                    self.set_notice("Сначала остановите генерацию");
                    return;
                }
                self.thread.messages.clear();
                self.thread.last_synced_agy_idx = 0;
                self.thread.last_synced_codex_idx = 0;
                self.thread.agy_session_id = None;
                self.thread.codex_session_id = None;
                self.tasks.clear();
                self.agent.queued_prompts.clear();
                self.clear_pending_images();
                self.selection.mouse = None;
                self.clear_tool_group_ui_state();
                self.close_search();
                self.scroll_to_bottom();
                self.viewport.clear_cache();
                self.sync_history_from_thread();
                self.save_or_clear_current_thread();
                self.set_notice("Переписка очищена");
            }
        }
    }
}
