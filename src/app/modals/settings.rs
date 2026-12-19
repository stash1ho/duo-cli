use crate::app::state::App;
use crate::config::{find_project_config, AppConfig, TasksPanelBehavior};
use crate::ui::settings_modal::{SettingsAction, SettingsTab};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

impl App {
    pub(in crate::app) fn handle_settings_modal_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        let is_press = key.kind == KeyEventKind::Press;
        if self.modals.settings_modal.editing_text {
            match key.code {
                KeyCode::Esc if is_press => {
                    self.modals.settings_modal.editing_text = false;
                    self.modals.settings_modal.text_buf.clear();
                }
                KeyCode::Enter if is_press => {
                    if self
                        .modals
                        .settings_modal
                        .apply_text_edit(&mut self.base_config)
                    {
                        self.reload_project_config(false);
                        self.set_notice("Значение применено (Enter — сохранить)");
                    } else {
                        self.set_notice("Значение не может быть пустым");
                    }
                }
                KeyCode::Backspace => {
                    self.modals.settings_modal.text_buf.pop();
                }
                KeyCode::Char(ch)
                    if !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !key.modifiers.contains(KeyModifiers::ALT) =>
                {
                    self.modals.settings_modal.text_buf.push(ch);
                }
                _ => {}
            }
            return;
        }

        match key.code {
            KeyCode::Esc if is_press => {
                if let Some(orig) = self.modals.settings_modal.original.take() {
                    self.base_config = orig;
                    self.reload_project_config(false);
                }
                self.modals.settings_modal.open = false;
                self.set_notice("Изменения настроек отменены");
            }
            KeyCode::Enter if is_press => {
                match self.modals.settings_modal.selected_action() {
                    Some(SettingsAction::OpenModelPicker) => {
                        if let Err(e) = self.base_config.save() {
                            self.set_notice(format!("Ошибка сохранения настроек: {e}"));
                        }
                        self.reload_project_config(false);
                        self.modals.settings_modal.open = false;
                        self.modals.settings_modal.original = None;
                        self.open_model_picker();
                        return;
                    }
                    Some(SettingsAction::OpenThemePicker) => {
                        if let Err(e) = self.base_config.save() {
                            self.set_notice(format!("Ошибка сохранения настроек: {e}"));
                        }
                        self.reload_project_config(false);
                        self.modals.settings_modal.open = false;
                        self.modals.settings_modal.original = None;
                        self.modals.theme_picker.open_with(&self.theme);
                        return;
                    }
                    Some(SettingsAction::EditText) => {
                        self.modals
                            .settings_modal
                            .start_text_edit(&self.base_config);
                        return;
                    }
                    None => {}
                }
                self.reload_project_config(false);
                self.show_tool_details = self.config.default_show_tool_details;
                self.tasks_expanded = self.config.tasks_behavior == TasksPanelBehavior::Expanded;
                if self.config.tasks_behavior == TasksPanelBehavior::AutoHideAfterTurn
                    && self.agent.busy_label.is_none()
                {
                    self.tasks.clear();
                }
                match self.base_config.save() {
                    Ok(()) => {
                        self.modals.settings_modal.open = false;
                        self.modals.settings_modal.original = None;
                        self.set_notice(format!(
                            "Настройки сохранены в {}",
                            AppConfig::config_path().display()
                        ));
                    }
                    Err(e) => {
                        self.set_notice(format!("Ошибка сохранения настроек: {e}"));
                    }
                }
            }
            KeyCode::Tab if is_press => {
                let next = self.modals.settings_modal.active_tab.next();
                self.modals.settings_modal.set_tab(next);
            }
            KeyCode::BackTab if is_press => {
                let prev = self.modals.settings_modal.active_tab.prev();
                self.modals.settings_modal.set_tab(prev);
            }
            KeyCode::Char('1') if is_press => {
                self.modals.settings_modal.set_tab(SettingsTab::Startup)
            }
            KeyCode::Char('2') if is_press => self
                .modals
                .settings_modal
                .set_tab(SettingsTab::Orchestrator),
            KeyCode::Char('3') if is_press => {
                self.modals.settings_modal.set_tab(SettingsTab::Interface)
            }
            KeyCode::Char('4') if is_press => {
                self.modals.settings_modal.set_tab(SettingsTab::System)
            }
            KeyCode::Up | KeyCode::Char('k' | 'л') => self.modals.settings_modal.move_up(),
            KeyCode::Down | KeyCode::Char('j' | 'о') => self.modals.settings_modal.move_down(),
            KeyCode::Right | KeyCode::Char('l' | 'д') | KeyCode::Char(' ') => {
                self.modals
                    .settings_modal
                    .cycle_selected(&mut self.base_config, true);
                self.reload_project_config(false);
            }
            KeyCode::Left | KeyCode::Char('h' | 'р') => {
                self.modals
                    .settings_modal
                    .cycle_selected(&mut self.base_config, false);
                self.reload_project_config(false);
            }
            KeyCode::Char('e' | 'у') if is_press => {
                self.modals
                    .settings_modal
                    .start_text_edit(&self.base_config);
            }
            KeyCode::Char('r' | 'к') if is_press => {
                self.base_config = AppConfig::default();
                self.reload_project_config(false);
                self.set_notice("Настройки сброшены к значениям по умолчанию");
            }
            _ => {}
        }
    }

    pub(in crate::app) fn reload_project_config(&mut self, apply_runtime_defaults: bool) {
        match find_project_config(&self.thread.workspace) {
            Some((path, proj)) => {
                self.config = self.base_config.with_project_overrides(&proj);
                self.active_project_config = Some(path);
                if apply_runtime_defaults {
                    if let Some(safety) = proj.default_safety_mode {
                        self.safety = safety;
                    }
                    if let Some(dir) = proj.default_orch_direction {
                        self.orch_dir = dir;
                    }
                    if let Some(mode) = proj.default_mode {
                        if self.explicit_mode.is_none() {
                            self.mode = mode;
                        }
                    }
                }
            }
            None => {
                self.config = self.base_config.clone();
                self.active_project_config = None;
            }
        }
    }
}
