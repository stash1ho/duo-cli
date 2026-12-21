use crate::actions::{action_availability, ActionId};
use crate::app::state::App;
use crate::config::DisplayMode;
use crate::store::save_thread_export;
use crate::types::ChatMode;

impl App {
    pub(in crate::app) fn set_display_mode(&mut self, mode: DisplayMode) {
        self.base_config.set_display_mode(mode);
        self.config.set_display_mode(mode);
        match self.base_config.save() {
            Ok(()) => self.set_notice(format!("Интерфейс · {}", mode.label())),
            Err(e) => self.set_notice(format!("Ошибка сохранения режима: {e}")),
        }
    }
    pub(in crate::app) fn set_mode(&mut self, mode: ChatMode) {
        self.mode = mode;
        if self.base_config.remember_last_mode && self.base_config.last_used_mode != mode {
            self.base_config.last_used_mode = mode;
            self.config.last_used_mode = mode;
            self.spawn_save_config();
        }
    }

    pub(in crate::app) fn spawn_save_config(&self) {
        let cfg = self.base_config.clone();
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                let _ = tokio::task::spawn_blocking(move || cfg.save()).await;
            });
        }
    }

    pub(in crate::app) fn toggle_compact_ui(&mut self) {
        self.set_display_mode(self.base_config.display_mode().next());
    }

    pub(in crate::app) fn execute_action(&mut self, id: ActionId) -> bool {
        let snap = self.action_context_snapshot();
        if let Some(reason) = action_availability(id, &snap).disabled_reason() {
            self.set_notice(format!("Недоступно: {reason}"));
            return false;
        }
        self.record_recent_action(id);
        match id {
            ActionId::CommandPalette => self.open_command_palette(),
            ActionId::OpenChats => self.open_chat_list(),
            ActionId::OpenSearch => self.open_search(None),
            ActionId::ScrollToBottom => self.scroll_to_bottom(),
            ActionId::NewChat => self.new_chat(),
            ActionId::ClearChat => self.handle_slash_command("/clear"),
            ActionId::ForkChat => self.handle_slash_command("/fork"),
            ActionId::ExportChat => match save_thread_export(&self.thread, None) {
                Ok(path) => {
                    let msg = format!("Диалог экспортирован в {}", path.display());
                    self.push_system_message(msg.clone());
                    self.set_notice(msg);
                }
                Err(e) => self.push_system_message(format!("Ошибка экспорта: {e}")),
            },
            ActionId::PasteClipboard => self.paste_from_clipboard(),
            ActionId::CopyLastReply => self.copy_last_reply_to_clipboard(),
            ActionId::ClearAttachments => {
                self.clear_pending_images();
                self.set_notice("Вложения очищены");
            }
            ActionId::OpenModels => self.open_model_picker(),
            ActionId::CycleChatMode => {
                self.set_bash_mode(false);
                let next = self.mode.next();
                self.set_mode(next);
                self.set_notice(format!("Режим: {}", next.label()));
            }
            ActionId::ModeGemini => {
                self.set_bash_mode(false);
                self.set_mode(ChatMode::Gemini);
                self.set_notice("Режим: Gemini (agy)");
            }
            ActionId::ModeGpt => {
                self.set_bash_mode(false);
                self.set_mode(ChatMode::Gpt);
                self.set_notice("Режим: GPT (codex)");
            }
            ActionId::ModeOrch => {
                self.set_bash_mode(false);
                self.set_mode(ChatMode::Orch);
                self.set_notice(format!("Режим: Orch ({})", self.orch_dir.label()));
            }
            ActionId::ToggleOrchDir => {
                self.orch_dir = self.orch_dir.toggle();
                self.set_notice(format!("Направление: {}", self.orch_dir.label()));
            }
            ActionId::CycleSafety => {
                self.safety = self.safety.next();
                self.set_notice(format!("Защита: {}", self.safety.label()));
            }
            ActionId::ToggleSendMode => self.toggle_busy_send_mode(),
            ActionId::OpenDiff => self.open_diff_modal(),
            ActionId::ToggleBash => {
                let next = !self.input.bash_mode;
                self.set_bash_mode(next);
                self.set_notice(if next {
                    "Режим BASH (!) — Enter выполнить, Esc / Backspace выйти"
                } else {
                    "Выход из режима BASH"
                });
            }
            ActionId::ToggleTasks => {
                self.tasks_expanded = !self.tasks_expanded;
                self.set_notice(if self.tasks_expanded {
                    "Панель шагов развёрнута"
                } else {
                    "Панель шагов свёрнута"
                });
            }
            ActionId::ToggleTools => {
                self.show_tool_details = !self.show_tool_details;
                self.set_notice(if self.show_tool_details {
                    "Показаны все шаги инструментов"
                } else {
                    "Шаги инструментов свёрнуты"
                });
            }
            ActionId::OpenUsage => {
                self.spawn_quota_refresh();
                self.spawn_agy_usage_fetch();
                self.modals.usage_modal.scroll = 0;
                self.modals.usage_modal.open = true;
            }
            ActionId::OpenTheme => self.modals.theme_picker.open_with(&self.theme),
            ActionId::DisplayStandard => self.set_display_mode(DisplayMode::Standard),
            ActionId::DisplayMinimal => self.set_display_mode(DisplayMode::Minimal),
            ActionId::DisplayFocus => self.set_display_mode(DisplayMode::Focus),
            ActionId::ToggleCompactUi => self.toggle_compact_ui(),
            ActionId::OpenSettings => self.modals.settings_modal.open_with(&self.base_config),
            ActionId::OpenKeys => self.open_keys_modal(),
            ActionId::CancelOrStop => self.cancel_active(),
            ActionId::Quit => self.should_quit = true,
        }
        true
    }

    #[allow(dead_code)]
    pub(in crate::app) fn trigger_named_action(&mut self, action: &str) -> bool {
        let Some(id) = ActionId::from_config_key(action) else {
            return false;
        };
        self.execute_action(id)
    }
}
