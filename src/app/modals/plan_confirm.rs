use crate::app::state::App;
use crate::orchestrator::PlanDecision;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

impl App {
    pub(in crate::app) fn handle_plan_confirm_key(&mut self, key: KeyEvent) {
        let is_press = key.kind == KeyEventKind::Press;
        let Some(mut pv) = self.modals.active_plan_confirm.take() else {
            return;
        };
        if pv.typing_revision {
            match key.code {
                KeyCode::Esc if is_press => {
                    pv.typing_revision = false;
                    self.modals.active_plan_confirm = Some(pv);
                }
                KeyCode::Backspace => {
                    pv.revision_buf.pop();
                    self.modals.active_plan_confirm = Some(pv);
                }
                KeyCode::Enter if is_press => {
                    let note = pv.revision_buf.trim().to_string();
                    if note.is_empty() {
                        pv.typing_revision = false;
                        self.modals.active_plan_confirm = Some(pv);
                    } else {
                        self.push_system_message(format!("Правка плана: {note}"));
                        let _ = pv.responder.send(PlanDecision::Revise(note));
                        self.agent.busy_label = Some("Оркестратор обновляет план...".into());
                    }
                }
                KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    pv.revision_buf.push(c);
                    self.modals.active_plan_confirm = Some(pv);
                }
                _ => {
                    self.modals.active_plan_confirm = Some(pv);
                }
            }
            return;
        }

        match key.code {
            KeyCode::Up => {
                pv.selected = pv.selected.saturating_sub(1);
                self.modals.active_plan_confirm = Some(pv);
            }
            KeyCode::Down => {
                pv.selected = (pv.selected + 1).min(2);
                self.modals.active_plan_confirm = Some(pv);
            }
            KeyCode::Esc if is_press => {
                let _ = pv.responder.send(PlanDecision::Cancel);
                self.agent.busy_label = None;
                self.set_notice("План отменён");
            }
            KeyCode::Enter if is_press => match pv.selected {
                0 => {
                    let _ = pv.responder.send(PlanDecision::Approve);
                    self.agent.busy_label = Some("Запускаю исполнителя...".into());
                }
                1 => {
                    pv.typing_revision = true;
                    pv.revision_buf.clear();
                    self.modals.active_plan_confirm = Some(pv);
                }
                _ => {
                    let _ = pv.responder.send(PlanDecision::Cancel);
                    self.agent.busy_label = None;
                    self.set_notice("План отменён");
                }
            },
            KeyCode::Char(c) if is_press => {
                let lc = c.to_lowercase().next().unwrap_or(c);
                match lc {
                    '1' | 'y' | 'д' => {
                        let _ = pv.responder.send(PlanDecision::Approve);
                        self.agent.busy_label = Some("Запускаю исполнителя...".into());
                    }
                    '2' => {
                        pv.typing_revision = true;
                        pv.revision_buf.clear();
                        self.modals.active_plan_confirm = Some(pv);
                    }
                    '3' | 'n' | 'н' => {
                        let _ = pv.responder.send(PlanDecision::Cancel);
                        self.agent.busy_label = None;
                        self.set_notice("План отменён");
                    }
                    _ => {
                        self.modals.active_plan_confirm = Some(pv);
                    }
                }
            }
            _ => {
                self.modals.active_plan_confirm = Some(pv);
            }
        }
    }
}
