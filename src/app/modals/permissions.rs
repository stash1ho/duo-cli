use crate::app::state::App;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};

impl App {
    pub(in crate::app) fn handle_permission_key(&mut self, key: KeyEvent) {
        let is_press = key.kind == KeyEventKind::Press;
        let Some(mut overlay) = self.modals.active_permission.take() else {
            return;
        };
        let len = overlay.req.options.len();
        if len == 0 {
            let _ = overlay.req.responder.send(None);
            return;
        }
        match key.code {
            KeyCode::Up => {
                overlay.selected = overlay.selected.saturating_sub(1);
                self.modals.active_permission = Some(overlay);
            }
            KeyCode::Down => {
                overlay.selected = (overlay.selected + 1).min(len - 1);
                self.modals.active_permission = Some(overlay);
            }
            KeyCode::Enter if is_press => {
                let choice = overlay
                    .req
                    .options
                    .get(overlay.selected)
                    .map(|o| o.id.clone());
                let _ = overlay.req.responder.send(choice);
            }
            KeyCode::Esc if is_press => {
                let _ = overlay.req.responder.send(None);
            }
            KeyCode::Char(c) if is_press => {
                let lc = c.to_lowercase().next().unwrap_or(c);
                if let Some(d) = lc.to_digit(10) {
                    let idx = (d as usize).saturating_sub(1);
                    if let Some(opt) = overlay.req.options.get(idx) {
                        let _ = overlay.req.responder.send(Some(opt.id.clone()));
                        return;
                    }
                }
                if matches!(lc, 'y' | 'д') {
                    let allow = overlay
                        .req
                        .options
                        .iter()
                        .find(|o| o.is_allow)
                        .map(|o| o.id.clone());
                    let _ = overlay.req.responder.send(allow);
                } else if matches!(lc, 'n' | 'н') {
                    let deny = overlay
                        .req
                        .options
                        .iter()
                        .find(|o| !o.is_allow)
                        .map(|o| o.id.clone());
                    let _ = overlay.req.responder.send(deny);
                } else {
                    self.modals.active_permission = Some(overlay);
                }
            }
            _ => {
                self.modals.active_permission = Some(overlay);
            }
        }
    }
}
