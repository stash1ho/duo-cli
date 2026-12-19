use crate::app::state::App;
use crate::config::BusySendMode;
use crate::types::{truncate_chars, AgentKind, ChatMessage, ChatMode, MessageRole, SteerMessage};
use chrono::Utc;

impl App {
    pub(in crate::app) fn toggle_busy_send_mode(&mut self) {
        let next = self.config.busy_send_mode.toggle();
        self.set_busy_send_mode(next);
    }

    pub(in crate::app) fn set_busy_send_mode(&mut self, mode: BusySendMode) {
        self.base_config.busy_send_mode = mode;
        self.config.busy_send_mode = mode;
        #[cfg(not(test))]
        let _ = self.base_config.save();
        self.set_notice(format!("Режим отправки: {}", mode.label()));
        if mode == BusySendMode::SendImmediately && self.agent.busy_label.is_some() {
            if let Some(next) = self.agent.queued_prompts.pop_front() {
                if next.bash {
                    self.cancel_active();
                    self.start_bash_command(next.text);
                } else {
                    self.send_immediately_while_busy(next.text, next.images);
                }
            }
        }
    }

    pub(super) fn send_immediately_while_busy(
        &mut self,
        prompt_text: String,
        attached_images: Vec<String>,
    ) {
        let target_agent = match self.mode {
            ChatMode::Gemini => Some(AgentKind::Gemini),
            ChatMode::Gpt => Some(AgentKind::Gpt),
            ChatMode::Orch => None,
        };

        if let (Some(agent), Some(active_agent)) = (target_agent, self.agent.active_agent) {
            if agent == active_agent {
                if let Some(ref stx) = self.agent.steer_tx {
                    let steer = SteerMessage {
                        prompt: prompt_text.clone(),
                        images: attached_images.clone(),
                    };
                    if stx.send(steer).is_ok() {
                        // Dismiss any blocking permission/question prompt so backend steering proceeds.
                        if let Some(perm) = self.modals.active_permission.take() {
                            let _ = perm.req.responder.send(None);
                        }
                        if let Some(q) = self.modals.active_question.take() {
                            if let Some(resp) = q.req.responder {
                                let _ = resp.send(None);
                            }
                        }

                        // Finalize partial assistant output or drop empty trailing placeholder.
                        if let Some(idx) = self.agent.streaming_msg_idx {
                            let is_empty_tail = idx + 1 == self.thread.messages.len()
                                && self.thread.messages.get(idx).is_some_and(|m| {
                                    matches!(m.role, MessageRole::Assistant(_))
                                        && m.content.trim().is_empty()
                                });
                            if is_empty_tail {
                                self.thread.messages.pop();
                            } else if let Some(msg) = self.thread.messages.get_mut(idx) {
                                if msg.response_secs.is_none() {
                                    msg.response_secs = self
                                        .agent
                                        .turn_started_at
                                        .map(|t| t.elapsed().as_secs_f32());
                                }
                                if msg.tokens_per_sec.is_none() {
                                    msg.tokens_per_sec = self.agent.live_tps;
                                }
                            }
                        }

                        if self.thread.messages.is_empty() || self.thread.title == "Новый чат"
                        {
                            self.thread.title = truncate_chars(&prompt_text, 42);
                        }
                        self.thread.messages.push(ChatMessage {
                            id: uuid::Uuid::new_v4().to_string(),
                            timestamp: Utc::now(),
                            role: MessageRole::User,
                            content: prompt_text,
                            model: None,
                            tokens_per_sec: None,
                            response_secs: None,
                            images: attached_images,
                            tool_call_id: None,
                            tool_status: None,
                            tool_category: None,
                            tool_target: None,
                            tool_diff: None,
                        });
                        let model = match agent {
                            AgentKind::Gemini => self.config.agy_model.clone(),
                            AgentKind::Gpt => self.config.codex_model.clone(),
                        };
                        self.thread.messages.push(ChatMessage {
                            id: uuid::Uuid::new_v4().to_string(),
                            timestamp: Utc::now(),
                            role: MessageRole::Assistant(agent),
                            content: String::new(),
                            model: Some(model.clone()),
                            tokens_per_sec: None,
                            response_secs: None,
                            images: Vec::new(),
                            tool_call_id: None,
                            tool_status: None,
                            tool_category: None,
                            tool_target: None,
                            tool_diff: None,
                        });
                        self.agent.streaming_msg_idx = Some(self.thread.messages.len() - 1);
                        let synced = self.thread.messages.len();
                        match agent {
                            AgentKind::Gemini => self.thread.last_synced_agy_idx = synced,
                            AgentKind::Gpt => self.thread.last_synced_codex_idx = synced,
                        }
                        self.agent.busy_label =
                            Some(format!("{} ({model}) думает...", agent.label()));
                        self.reset_turn_timing();
                        self.thread.updated_at = Utc::now();
                        self.scroll_to_bottom();
                        self.set_notice(format!(
                            "{}: отправка сразу (Send Immediately)...",
                            agent.label()
                        ));
                        return;
                    }
                }
            }
        }

        // Different agent, Orchestrator, or Bash: cleanly cancel current turn and immediately start new one.
        self.cancel_active();
        self.dispatch_user_prompt(prompt_text, attached_images);
    }

    pub(in crate::app) fn maybe_dispatch_queued_prompt(&mut self) {
        if self.agent.busy_label.is_some()
            || self.modals.active_permission.is_some()
            || self.modals.active_question.is_some()
            || self.modals.active_plan_confirm.is_some()
        {
            return;
        }
        let Some(next) = self.agent.queued_prompts.pop_front() else {
            return;
        };
        if next.bash {
            self.start_bash_command(next.text);
        } else {
            self.dispatch_user_prompt(next.text, next.images);
        }
    }

    pub(in crate::app) fn pop_queued_to_input(&mut self) -> bool {
        let is_empty = self.input.lines.len() == 1 && self.input.lines[0].is_empty();
        if !is_empty {
            return false;
        }
        let Some(q) = self.agent.queued_prompts.pop_back() else {
            return false;
        };
        if q.bash {
            self.set_bash_mode(true);
        }
        let lines: Vec<String> = q.text.split('\n').map(str::to_string).collect();
        self.input.lines = if lines.is_empty() {
            vec![String::new()]
        } else {
            lines
        };
        self.input.cursor_row = self.input.lines.len().saturating_sub(1);
        self.input.cursor_col = self.input.lines[self.input.cursor_row].chars().count();
        for img in q.images {
            if !self.input.pending_images.contains(&img) {
                self.input.pending_images.push(img);
            }
        }
        true
    }
}
