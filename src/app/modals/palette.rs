use crate::actions::action_availability;
use crate::app::state::App;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

impl App {
    pub(in crate::app) fn open_command_palette(&mut self) {
        self.modals.command_palette.open();
    }

    pub(in crate::app) fn handle_command_palette_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        let is_press = key.kind == KeyEventKind::Press;
        let ctx = self.action_context_snapshot();
        let items = self
            .modals
            .command_palette
            .filtered(&self.config, &self.recent_actions, &ctx);
        let len = items.len();

        match key.code {
            KeyCode::Esc if is_press => {
                self.modals.command_palette.close();
            }
            KeyCode::Up => {
                self.modals.command_palette.move_up(len);
            }
            KeyCode::Down => {
                self.modals.command_palette.move_down(len);
            }
            KeyCode::PageUp => {
                for _ in 0..5 {
                    self.modals.command_palette.move_up(len);
                }
            }
            KeyCode::PageDown => {
                for _ in 0..5 {
                    self.modals.command_palette.move_down(len);
                }
            }
            KeyCode::Enter if is_press => {
                let selected = self.modals.command_palette.current_action(
                    &self.config,
                    &self.recent_actions,
                    &ctx,
                );
                if let Some(id) = selected {
                    let snap = self.action_context_snapshot();
                    if let Some(reason) = action_availability(id, &snap).disabled_reason() {
                        self.set_notice(format!("Недоступно: {reason}"));
                    } else {
                        self.modals.command_palette.close();
                        self.execute_action(id);
                    }
                }
            }
            KeyCode::Backspace => {
                self.modals.command_palette.query.pop();
                self.modals.command_palette.selected = 0;
            }
            KeyCode::Char('u' | 'г') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.modals.command_palette.query.clear();
                self.modals.command_palette.selected = 0;
            }
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                self.modals.command_palette.query.push(c);
                self.modals.command_palette.selected = 0;
            }
            _ => {}
        }
    }
}
