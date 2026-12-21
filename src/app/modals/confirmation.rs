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
            KeyCode::Esc | KeyCode::Char('n' | 'N' | 'н' | 'Н') => return,
            KeyCode::Char('c' | 'с') if key.modifiers.contains(KeyModifiers::CONTROL) => return,
            KeyCode::Enter if !c.accept => return,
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
