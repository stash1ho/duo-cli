use crate::actions::{
    detect_binding_conflict, format_key_stroke, validate_custom_binding, ActionId,
};
use crate::app::state::App;
use crate::ui::keys_modal::{KeysTab, PendingConflict};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

impl App {
    pub(in crate::app) fn open_keys_modal(&mut self) {
        self.modals.keys_modal.open_with(&self.base_config);
    }

    pub(in crate::app) fn close_keys_modal(&mut self) {
        self.modals.keys_modal.open = false;
        self.modals.keys_modal.searching = false;
        self.modals.keys_modal.capturing = false;
        self.modals.keys_modal.capture_error = None;
        self.modals.keys_modal.pending_conflict = None;
        self.modals.keys_modal.original_profile = None;
        self.modals.keys_modal.original_custom = None;
    }

    fn save_keybind_config(&mut self, ok_msg: impl Into<String>) {
        self.reload_project_config(false);
        match self.base_config.save() {
            Ok(()) => self.set_notice(ok_msg),
            Err(e) => self.set_notice(format!("Ошибка сохранения хоткеев: {e}")),
        }
    }

    fn apply_custom_binding(&mut self, target: ActionId, stroke: crate::actions::KeyStroke) {
        let formatted = format_key_stroke(stroke);
        // Remove the same binding from any other custom override so there is no silent conflict.
        self.base_config.custom_keybinds.retain(|k, v| {
            k == target.config_key() || crate::actions::parse_key_combo(v) != Some(stroke)
        });
        self.base_config
            .custom_keybinds
            .insert(target.config_key().to_string(), formatted.clone());
        let title = target.spec().title;
        self.save_keybind_config(format!("Назначено: {title} → {formatted}"));
    }

    pub(in crate::app) fn handle_keys_modal_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        let is_press = key.kind == KeyEventKind::Press;

        // 1. Conflict confirmation overlay inside /keys
        if let Some(pending) = self.modals.keys_modal.pending_conflict.clone() {
            match key.code {
                KeyCode::Esc if is_press => {
                    self.modals.keys_modal.pending_conflict = None;
                    self.modals.keys_modal.capturing = false;
                    self.modals.keys_modal.capture_error = None;
                }
                KeyCode::Enter if is_press => {
                    self.modals.keys_modal.pending_conflict = None;
                    self.modals.keys_modal.capturing = false;
                    self.modals.keys_modal.capture_error = None;
                    self.apply_custom_binding(pending.target, pending.stroke);
                }
                _ => {}
            }
            return;
        }

        // 2. Live key-capture mode
        if self.modals.keys_modal.capturing {
            if !is_press {
                return;
            }
            if key.code == KeyCode::Esc {
                self.modals.keys_modal.capturing = false;
                self.modals.keys_modal.capture_error = None;
                return;
            }
            let Some(target) = self.modals.keys_modal.selected_action(&self.base_config) else {
                self.modals.keys_modal.capturing = false;
                return;
            };
            if !target.spec().rebindable {
                self.modals.keys_modal.capturing = false;
                self.set_notice("Это действие системное и не переназначается");
                return;
            }
            match validate_custom_binding(key) {
                Err(reason) => {
                    self.modals.keys_modal.capture_error = Some(reason.to_string());
                }
                Ok(stroke) => {
                    if let Some(conflict) = detect_binding_conflict(
                        target,
                        stroke,
                        self.base_config.keymap_profile,
                        &self.base_config.custom_keybinds,
                    ) {
                        self.modals.keys_modal.capture_error = None;
                        self.modals.keys_modal.pending_conflict = Some(PendingConflict {
                            target,
                            stroke,
                            conflict,
                        });
                    } else {
                        self.modals.keys_modal.capturing = false;
                        self.modals.keys_modal.capture_error = None;
                        self.apply_custom_binding(target, stroke);
                    }
                }
            }
            return;
        }

        // 3. Search input mode on Actions tab
        if self.modals.keys_modal.searching && self.modals.keys_modal.active_tab == KeysTab::Actions
        {
            match key.code {
                KeyCode::Esc if is_press => {
                    self.modals.keys_modal.searching = false;
                    self.modals.keys_modal.search_query.clear();
                    self.modals.keys_modal.selected = 0;
                }
                KeyCode::Enter if is_press => {
                    self.modals.keys_modal.searching = false;
                }
                KeyCode::Backspace => {
                    self.modals.keys_modal.search_query.pop();
                    self.modals.keys_modal.selected = 0;
                }
                KeyCode::Up => {
                    let len = self
                        .modals
                        .keys_modal
                        .filtered_actions(&self.base_config)
                        .len();
                    self.modals.keys_modal.move_up(len);
                }
                KeyCode::Down => {
                    let len = self
                        .modals
                        .keys_modal
                        .filtered_actions(&self.base_config)
                        .len();
                    self.modals.keys_modal.move_down(len);
                }
                KeyCode::Char(c)
                    if !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !key.modifiers.contains(KeyModifiers::ALT) =>
                {
                    self.modals.keys_modal.search_query.push(c);
                    self.modals.keys_modal.selected = 0;
                }
                _ => {}
            }
            return;
        }

        // 4. Normal /keys navigation & editing
        let action_len = self
            .modals
            .keys_modal
            .filtered_actions(&self.base_config)
            .len();

        match key.code {
            KeyCode::Esc if is_press => {
                if !self.modals.keys_modal.search_query.is_empty() {
                    self.modals.keys_modal.search_query.clear();
                    self.modals.keys_modal.selected = 0;
                } else {
                    self.close_keys_modal();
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
            KeyCode::Char('1') if is_press => self.modals.keys_modal.set_tab(KeysTab::Actions),
            KeyCode::Char('2') if is_press => self.modals.keys_modal.set_tab(KeysTab::Commands),
            KeyCode::Char('3') if is_press => self.modals.keys_modal.set_tab(KeysTab::Guide),
            KeyCode::Char('/')
                if is_press && self.modals.keys_modal.active_tab == KeysTab::Actions =>
            {
                self.modals.keys_modal.searching = true;
            }
            KeyCode::Enter if is_press => {
                if self.modals.keys_modal.active_tab == KeysTab::Actions {
                    if let Some(target) = self.modals.keys_modal.selected_action(&self.base_config)
                    {
                        if target.spec().rebindable {
                            self.modals.keys_modal.capturing = true;
                            self.modals.keys_modal.capture_error = None;
                        } else {
                            self.set_notice("Это действие системное и не переназначается");
                        }
                    }
                } else {
                    self.close_keys_modal();
                }
            }
            KeyCode::Up | KeyCode::Char('k' | 'л') => {
                self.modals.keys_modal.move_up(action_len);
            }
            KeyCode::Down | KeyCode::Char('j' | 'о') => {
                self.modals.keys_modal.move_down(action_len);
            }
            KeyCode::PageUp => {
                if self.modals.keys_modal.active_tab == KeysTab::Actions {
                    for _ in 0..6 {
                        self.modals.keys_modal.move_up(action_len);
                    }
                } else {
                    self.modals.keys_modal.scroll_up(8);
                }
            }
            KeyCode::PageDown => {
                if self.modals.keys_modal.active_tab == KeysTab::Actions {
                    for _ in 0..6 {
                        self.modals.keys_modal.move_down(action_len);
                    }
                } else {
                    self.modals.keys_modal.scroll_down(8);
                }
            }
            KeyCode::Delete | KeyCode::Backspace
                if is_press && self.modals.keys_modal.active_tab == KeysTab::Actions =>
            {
                if let Some(target) = self.modals.keys_modal.selected_action(&self.base_config) {
                    if self
                        .base_config
                        .custom_keybinds
                        .remove(target.config_key())
                        .is_some()
                    {
                        let title = target.spec().title;
                        self.save_keybind_config(format!(
                            "Сброшено к значению по умолчанию: {title}"
                        ));
                    } else {
                        self.set_notice("Уже используется значение по умолчанию");
                    }
                }
            }
            KeyCode::Char('p' | 'з') | KeyCode::Right
                if is_press && self.modals.keys_modal.active_tab == KeysTab::Actions =>
            {
                self.base_config.keymap_profile = self.base_config.keymap_profile.cycle(true);
                let label = self.base_config.keymap_profile.short_label();
                self.save_keybind_config(format!("Профиль хоткеев: {label}"));
            }
            KeyCode::Left if is_press && self.modals.keys_modal.active_tab == KeysTab::Actions => {
                self.base_config.keymap_profile = self.base_config.keymap_profile.cycle(false);
                let label = self.base_config.keymap_profile.short_label();
                self.save_keybind_config(format!("Профиль хоткеев: {label}"));
            }
            KeyCode::Char('r' | 'к')
                if is_press && self.modals.keys_modal.active_tab == KeysTab::Actions =>
            {
                self.base_config.custom_keybinds.clear();
                let label = self.base_config.keymap_profile.short_label();
                self.save_keybind_config(format!(
                    "Все пользовательские бинды сброшены (профиль {label})"
                ));
            }
            KeyCode::Char('q' | 'й')
                if is_press && self.modals.keys_modal.active_tab != KeysTab::Actions =>
            {
                self.close_keys_modal();
            }
            _ => {}
        }
    }
}
