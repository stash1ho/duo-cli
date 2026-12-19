use crate::app::state::{ActiveQuestionOverlay, App};
use crate::types::{ChatMessage, MessageRole, QuestionAnswer};
use chrono::Utc;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

impl App {
    pub(in crate::app) fn handle_question_key(&mut self, key: KeyEvent) {
        let is_press = key.kind == KeyEventKind::Press;
        let Some(mut qv) = self.modals.active_question.take() else {
            return;
        };
        let Some(cur_item) = qv.req.questions.get(qv.current_q).cloned() else {
            if let Some(resp) = qv.req.responder {
                let _ = resp.send(None);
            }
            return;
        };

        if qv.typing_custom {
            match key.code {
                KeyCode::Esc if is_press => {
                    qv.typing_custom = false;
                    self.modals.active_question = Some(qv);
                }
                KeyCode::Backspace => {
                    qv.custom_buf.pop();
                    self.modals.active_question = Some(qv);
                }
                KeyCode::Enter if is_press => {
                    let ans = qv.custom_buf.trim().to_string();
                    if ans.is_empty() {
                        qv.typing_custom = false;
                        self.modals.active_question = Some(qv);
                    } else {
                        self.advance_question(qv, vec![ans]);
                    }
                }
                KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    qv.custom_buf.push(c);
                    self.modals.active_question = Some(qv);
                }
                _ => {
                    self.modals.active_question = Some(qv);
                }
            }
            return;
        }

        let max_opt = cur_item.options.len(); // index `max_opt` = "Свой ответ..."
        match key.code {
            KeyCode::Esc if is_press => {
                if let Some(resp) = qv.req.responder {
                    let _ = resp.send(None);
                } else {
                    self.set_notice("Ответ на вопрос отменён");
                }
            }
            KeyCode::Up => {
                qv.selected_opt = qv.selected_opt.saturating_sub(1);
                self.modals.active_question = Some(qv);
            }
            KeyCode::Down => {
                qv.selected_opt = (qv.selected_opt + 1).min(max_opt);
                self.modals.active_question = Some(qv);
            }
            KeyCode::Char(' ')
                if is_press && cur_item.multi_select && qv.selected_opt < max_opt =>
            {
                if let Some(flag) = qv.multi_selected.get_mut(qv.selected_opt) {
                    *flag = !*flag;
                }
                self.modals.active_question = Some(qv);
            }
            KeyCode::Char(c) if is_press => {
                if let Some(d) = c.to_digit(10) {
                    let idx = (d as usize).saturating_sub(1);
                    if idx < max_opt {
                        if cur_item.multi_select {
                            if let Some(flag) = qv.multi_selected.get_mut(idx) {
                                *flag = !*flag;
                            }
                            qv.selected_opt = idx;
                            self.modals.active_question = Some(qv);
                        } else {
                            let label = cur_item.options[idx].label.clone();
                            self.advance_question(qv, vec![label]);
                        }
                        return;
                    } else if idx == max_opt {
                        qv.selected_opt = max_opt;
                        qv.typing_custom = true;
                        qv.custom_buf.clear();
                        self.modals.active_question = Some(qv);
                        return;
                    }
                }
                self.modals.active_question = Some(qv);
            }
            KeyCode::Enter if is_press => {
                if qv.selected_opt == max_opt {
                    qv.typing_custom = true;
                    qv.custom_buf.clear();
                    self.modals.active_question = Some(qv);
                    return;
                }
                let answers = if cur_item.multi_select {
                    let picked: Vec<String> = cur_item
                        .options
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| qv.multi_selected.get(*i).copied().unwrap_or(false))
                        .map(|(_, o)| o.label.clone())
                        .collect();
                    if picked.is_empty() {
                        vec![cur_item.options[qv.selected_opt].label.clone()]
                    } else {
                        picked
                    }
                } else {
                    vec![cur_item.options[qv.selected_opt].label.clone()]
                };
                self.advance_question(qv, answers);
            }
            _ => {
                self.modals.active_question = Some(qv);
            }
        }
    }

    fn advance_question(&mut self, mut qv: ActiveQuestionOverlay, answers: Vec<String>) {
        if let Some(item) = qv.req.questions.get(qv.current_q) {
            qv.collected.push(QuestionAnswer {
                id: item.id.clone(),
                answers,
            });
        }
        qv.current_q += 1;
        if let Some(next_item) = qv.req.questions.get(qv.current_q) {
            qv.selected_opt = 0;
            qv.multi_selected = vec![false; next_item.options.len()];
            qv.typing_custom = false;
            qv.custom_buf.clear();
            self.modals.active_question = Some(qv);
            return;
        }

        // All questions answered: send back via RPC (Codex) or continue conversation (AGY).
        let agent = qv.req.agent;
        let questions = qv.req.questions;
        let collected = qv.collected;
        if let Some(resp) = qv.req.responder {
            let _ = resp.send(Some(collected));
        } else {
            let mut summary = String::from("Ответы на вопросы:\n");
            for (q, a) in questions.iter().zip(collected.iter()) {
                summary.push_str(&format!("- {}: {}\n", q.prompt, a.answers.join(", ")));
            }
            let clean = summary.trim().to_string();
            self.thread
                .messages
                .push(ChatMessage::basic(MessageRole::User, clean.clone()));
            self.thread.updated_at = Utc::now();
            self.scroll_to_bottom();
            if self.agent.busy_label.is_none() {
                self.start_single_agent(agent, clean, Vec::new());
            }
        }
    }
}
