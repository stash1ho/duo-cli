use crate::app::state::App;
use crate::config::KeymapProfile;
use crate::ui::keys_modal::KeysTab;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};

impl App {
    pub(in crate::app) fn open_keys_modal(&mut self) {
        self.modals.keys_modal.open_with(&self.base_config);
    }

    pub(in crate::app) fn handle_keys_modal_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        let is_press = key.kind == KeyEventKind::Press;
        match key.code {
            KeyCode::Esc if is_press => {
                if let Some(p) = self.modals.keys_modal.original_profile.take() {
                    self.base_config.keymap_profile = p;
                }
                if let Some(c) = self.modals.keys_modal.original_custom.take() {
                    self.base_config.custom_keybinds = c;
                }
                self.reload_project_config(false);
                self.modals.keys_modal.open = false;
            }
            KeyCode::Enter if is_press => {
                let save_custom = self.modals.keys_modal.active_tab == KeysTab::Customize;
                self.modals.keys_modal.open = false;
                self.modals.keys_modal.original_profile = None;
                self.modals.keys_modal.original_custom = None;
                if save_custom {
                    self.reload_project_config(false);
                    match self.base_config.save() {
                        Ok(()) => self.set_notice("Профиль и хоткеи сохранены"),
                        Err(e) => self.set_notice(format!("Ошибка сохранения хоткеев: {e}")),
                    }
                }
            }
            KeyCode::Tab if is_press => {
                let next = self.modals.keys_modal.active_tab.next();
                self.modals.keys_modal.set_tab(next);
            }
            KeyCode::BackTab if is_press => {
                let prev = self.modals.keys_modal.active_tab.prev();
                self.modals.keys_modal.set_tab(prev);
            }
            KeyCode::Char('1') if is_press => self.modals.keys_modal.set_tab(KeysTab::Shortcuts),
            KeyCode::Char('2') if is_press => self.modals.keys_modal.set_tab(KeysTab::Commands),
            KeyCode::Char('3') if is_press => self.modals.keys_modal.set_tab(KeysTab::Customize),
            KeyCode::Up | KeyCode::Char('k' | 'л') => self.modals.keys_modal.move_up(),
            KeyCode::Down | KeyCode::Char('j' | 'о') => self.modals.keys_modal.move_down(),
            KeyCode::PageUp => {
                if self.modals.keys_modal.active_tab != KeysTab::Customize {
                    self.modals.keys_modal.scroll = self.modals.keys_modal.scroll.saturating_sub(8);
                }
            }
            KeyCode::PageDown => {
                if self.modals.keys_modal.active_tab != KeysTab::Customize {
                    self.modals.keys_modal.scroll = self.modals.keys_modal.scroll.saturating_add(8);
                }
            }
            KeyCode::Left => {
                if self.modals.keys_modal.active_tab == KeysTab::Customize {
                    self.modals
                        .keys_modal
                        .cycle_selected(&mut self.base_config, false);
                    self.reload_project_config(false);
                }
            }
            KeyCode::Right | KeyCode::Char(' ') => {
                if self.modals.keys_modal.active_tab == KeysTab::Customize {
                    self.modals
                        .keys_modal
                        .cycle_selected(&mut self.base_config, true);
                    self.reload_project_config(false);
                }
            }
            KeyCode::Char('r' | 'к') if is_press => {
                if self.modals.keys_modal.active_tab == KeysTab::Customize {
                    self.base_config.keymap_profile = KeymapProfile::Standard;
                    self.base_config.custom_keybinds.clear();
                    self.reload_project_config(false);
                    self.set_notice("Хоткеи сброшены к профилю Standard");
                }
            }
            KeyCode::Char('q' | 'й')
                if is_press && self.modals.keys_modal.active_tab != KeysTab::Customize =>
            {
                if let Some(p) = self.modals.keys_modal.original_profile.take() {
                    self.base_config.keymap_profile = p;
                }
                if let Some(c) = self.modals.keys_modal.original_custom.take() {
                    self.base_config.custom_keybinds = c;
                }
                self.reload_project_config(false);
                self.modals.keys_modal.open = false;
            }
            _ => {}
        }
    }
}
