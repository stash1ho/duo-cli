use crate::app::state::App;
use crate::types::ChatMode;

impl App {
    pub(in crate::app) fn set_mode(&mut self, mode: ChatMode) {
        self.mode = mode;
        if self.base_config.remember_last_mode && self.base_config.last_used_mode != mode {
            self.base_config.last_used_mode = mode;
            self.config.last_used_mode = mode;
            self.spawn_save_config();
        }
    }

    fn spawn_save_config(&self) {
        let cfg = self.base_config.clone();
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                let _ = tokio::task::spawn_blocking(move || cfg.save()).await;
            });
        }
    }

    pub(in crate::app) fn trigger_named_action(&mut self, action: &str) -> bool {
        match action {
            "search" => self.open_search(None),
            "diff" => self.open_diff_modal(),
            "chats" => self.open_chat_list(),
            "models" => self.open_model_picker(),
            "settings" => self.modals.settings_modal.open_with(&self.base_config),
            "tasks" => {
                self.tasks_expanded = !self.tasks_expanded;
                self.set_notice(if self.tasks_expanded {
                    "Панель шагов развёрнута"
                } else {
                    "Панель шагов свёрнута"
                });
            }
            "tools" => {
                self.show_tool_details = !self.show_tool_details;
                self.set_notice(if self.show_tool_details {
                    "Показаны все шаги инструментов"
                } else {
                    "Шаги инструментов свёрнуты"
                });
            }
            "new_chat" => self.new_chat(),
            "keys" => self.open_keys_modal(),
            _ => return false,
        }
        true
    }
}
