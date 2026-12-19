use crate::app::state::App;
use crate::theme::{Theme, ThemePreset};
use crate::ui::theme_picker::ThemePickerTab;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};

impl App {
    pub(in crate::app) fn handle_theme_picker_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        let is_press = key.kind == KeyEventKind::Press;
        if self.modals.theme_picker.editing_hex {
            match key.code {
                KeyCode::Esc if is_press => {
                    self.modals.theme_picker.editing_hex = false;
                    self.modals.theme_picker.hex_buf.clear();
                }
                KeyCode::Enter if is_press => {
                    if self.modals.theme_picker.apply_hex(&mut self.theme) {
                        self.set_notice("Цвет применён (Enter ещё раз — сохранить)");
                    } else {
                        self.set_notice("Неверный HEX (пример: #7aa2f7)");
                    }
                }
                KeyCode::Backspace => {
                    self.modals.theme_picker.hex_buf.pop();
                }
                KeyCode::Char(ch)
                    if (ch == '#' || ch.is_ascii_hexdigit())
                        && self.modals.theme_picker.hex_buf.len() < 7 =>
                {
                    self.modals.theme_picker.hex_buf.push(ch);
                }
                _ => {}
            }
            return;
        }

        match key.code {
            KeyCode::Esc if is_press => {
                if let Some(orig) = self.modals.theme_picker.original.take() {
                    self.theme = orig;
                    self.theme.rebuild_cache();
                }
                self.modals.theme_picker.open = false;
                self.set_notice("Изменения темы отменены");
            }
            KeyCode::Enter if is_press => {
                if self.modals.theme_picker.active_tab == ThemePickerTab::Presets {
                    self.modals
                        .theme_picker
                        .cycle_selected(&mut self.theme, true);
                }
                match self.theme.save() {
                    Ok(()) => {
                        self.modals.theme_picker.open = false;
                        self.modals.theme_picker.original = None;
                        self.set_notice(format!(
                            "Тема «{}» сохранена в {}",
                            self.theme.name,
                            Theme::config_path().display()
                        ));
                    }
                    Err(e) => {
                        self.set_notice(format!("Ошибка сохранения темы: {e}"));
                    }
                }
            }
            KeyCode::Tab if is_press => {
                let next = self.modals.theme_picker.active_tab.next();
                self.modals.theme_picker.set_tab(next);
            }
            KeyCode::BackTab if is_press => {
                let prev = self.modals.theme_picker.active_tab.prev();
                self.modals.theme_picker.set_tab(prev);
            }
            KeyCode::Char('1') if is_press => {
                self.modals.theme_picker.set_tab(ThemePickerTab::Presets)
            }
            KeyCode::Char('2') if is_press => {
                self.modals.theme_picker.set_tab(ThemePickerTab::Colors)
            }
            KeyCode::Char('3') if is_press => {
                self.modals.theme_picker.set_tab(ThemePickerTab::Markdown)
            }
            KeyCode::Char('4') if is_press => {
                self.modals.theme_picker.set_tab(ThemePickerTab::Layout)
            }
            KeyCode::Up | KeyCode::Char('k' | 'л') => {
                self.modals.theme_picker.move_up();
                if self.modals.theme_picker.active_tab == ThemePickerTab::Presets {
                    self.modals
                        .theme_picker
                        .cycle_selected(&mut self.theme, true);
                }
            }
            KeyCode::Down | KeyCode::Char('j' | 'о') => {
                self.modals.theme_picker.move_down();
                if self.modals.theme_picker.active_tab == ThemePickerTab::Presets {
                    self.modals
                        .theme_picker
                        .cycle_selected(&mut self.theme, true);
                }
            }
            KeyCode::Right | KeyCode::Char('l' | 'д') | KeyCode::Char(' ') => {
                self.modals
                    .theme_picker
                    .cycle_selected(&mut self.theme, true);
            }
            KeyCode::Left | KeyCode::Char('h' | 'р') => {
                self.modals
                    .theme_picker
                    .cycle_selected(&mut self.theme, false);
            }
            KeyCode::Char('#' | 'e' | 'у')
                if is_press && self.modals.theme_picker.active_tab == ThemePickerTab::Colors =>
            {
                self.modals.theme_picker.editing_hex = true;
                self.modals.theme_picker.hex_buf = self
                    .modals
                    .theme_picker
                    .current_color_value(&self.theme)
                    .unwrap_or("#")
                    .to_string();
            }
            KeyCode::Char('r' | 'к') if is_press => {
                self.theme = Theme::from_preset(ThemePreset::Midnight);
                self.set_notice("Сброс к пресету Midnight");
            }
            _ => {}
        }
    }
}
