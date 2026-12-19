use crate::app::state::App;
use crossterm::event::{Event, KeyEventKind};

impl App {
    pub(in crate::app) fn handle_term_event(&mut self, ev: Event) {
        match ev {
            Event::Key(key) if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) => {
                self.handle_key(key);
                self.needs_redraw = true;
            }
            Event::Paste(text) => {
                self.handle_paste(&text);
                self.needs_redraw = true;
            }
            Event::Resize(_, _) => {
                self.needs_redraw = true;
            }
            Event::Mouse(m) => self.handle_mouse(m),
            _ => {}
        }
    }
}
