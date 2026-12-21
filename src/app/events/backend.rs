use crate::app::state::{ActivePermissionOverlay, ActiveQuestionOverlay, App};
use crate::platform::maybe_notify_user;
use crate::types::{AgentKind, BackendEvent, ChatMessage, MessageRole};
use chrono::Utc;

impl App {
    pub(super) fn apply_backend_event(&mut self, agent: AgentKind, bev: BackendEvent) -> bool {
        match bev {
            BackendEvent::SessionId(kind, sid) => {
                match kind {
                    AgentKind::Gemini => self.thread.agy_session_id = Some(sid),
                    AgentKind::Gpt => self.thread.codex_session_id = Some(sid),
                }
                false
            }
            BackendEvent::PromptSent => {
                self.agent.metrics.mark_prompt_sent();
                false
            }
            BackendEvent::SteerApplied(note) => {
                self.set_notice(note);
                false
            }
            BackendEvent::SteerFallback(_) => true,
            BackendEvent::TextItemBoundary(item_id) => {
                if self.agent.streaming_item_id.as_deref() != Some(item_id.as_str()) {
                    self.agent.streaming_msg_idx = None;
                    self.agent.streaming_item_id = Some(item_id);
                }
                false
            }
            BackendEvent::TextDelta(delta) => {
                self.append_delta(agent, delta);
                false
            }
            BackendEvent::ToolUpdate(upd) => {
                if upd.category != crate::types::ToolCategory::Thought {
                    self.agent.metrics.reset_delta_gap();
                }
                self.apply_tool_update(agent, upd);
                false
            }
            BackendEvent::TasksUpdated(steps) => {
                self.tasks = steps;
                false
            }
            BackendEvent::Usage {
                agent: u_agent,
                input,
                output,
                visible_output,
                cumulative,
            } => {
                self.apply_usage(u_agent, input, output, visible_output, cumulative);
                false
            }
            BackendEvent::RateLimits {
                codex_5h_used,
                codex_5h_reset,
                codex_7d_used,
                codex_7d_reset,
            } => {
                let mut changed = false;
                if codex_5h_used.is_some() {
                    self.quota.codex_5h_used = codex_5h_used;
                    changed = true;
                }
                if codex_5h_reset.is_some() {
                    self.quota.codex_5h_reset = codex_5h_reset;
                    changed = true;
                }
                if codex_7d_used.is_some() {
                    self.quota.codex_7d_used = codex_7d_used;
                    changed = true;
                }
                if codex_7d_reset.is_some() {
                    self.quota.codex_7d_reset = codex_7d_reset;
                    changed = true;
                }
                if changed {
                    self.quota.updated_at = Some(Utc::now().to_rfc3339());
                }
                false
            }
            BackendEvent::Done { final_text } => {
                self.finish_response(agent, final_text);
                true
            }
            BackendEvent::RequestPermission(req) => {
                if self.config.notify_on_prompt_overlay {
                    maybe_notify_user(&format!("Запрос разрешения: {}", req.title));
                }
                self.modals.active_permission = Some(ActivePermissionOverlay { req, selected: 0 });
                false
            }
            BackendEvent::RequestQuestion(req) => {
                let first_opt_len = req.questions.first().map(|q| q.options.len()).unwrap_or(0);
                if self.config.notify_on_prompt_overlay {
                    maybe_notify_user("Агент задал вопрос");
                }
                self.modals.active_question = Some(ActiveQuestionOverlay {
                    req,
                    current_q: 0,
                    selected_opt: 0,
                    multi_selected: vec![false; first_opt_len],
                    collected: Vec::new(),
                    typing_custom: false,
                    custom_buf: String::new(),
                });
                false
            }
            BackendEvent::Error(err) => {
                self.mark_running_tools_cancelled();
                if let Some(idx) = self.agent.streaming_msg_idx.take() {
                    if self
                        .thread
                        .messages
                        .get(idx)
                        .is_some_and(|m| m.content.trim().is_empty())
                    {
                        self.thread.messages.remove(idx);
                    }
                }
                let lower = err.to_ascii_lowercase();
                if (lower.contains("limit") || lower.contains("quota") || err.contains("429"))
                    && agent == AgentKind::Gemini
                {
                    self.quota.agy_status = "LIMIT".to_string();
                }
                let safe_err = crate::sanitize::redact_diagnostic(&err);
                self.push_system_message(format!("[{}] Ошибка: {safe_err}", agent.label()));
                true
            }
        }
    }

    fn append_delta(&mut self, agent: AgentKind, delta: String) {
        self.agent.metrics.record_delta(&delta);
        self.agent.streamed_turn_text.push_str(&delta);
        if let Some(idx) = self.agent.streaming_msg_idx {
            if idx + 1 == self.thread.messages.len() {
                if let Some(msg) = self.thread.messages.get_mut(idx) {
                    if matches!(msg.role, MessageRole::Assistant(a) if a == agent) {
                        msg.content.push_str(&delta);
                        self.thread.updated_at = Utc::now();
                        return;
                    }
                }
            }
        }
        // Start a new chronological text segment (after tools or on item boundary).
        // Skip opening whitespace-only chunks so empty text blocks are never created.
        let cleaned = delta.trim_start_matches(['\n', '\r']);
        if cleaned.is_empty() {
            return;
        }
        let mut msg = ChatMessage::basic(MessageRole::Assistant(agent), cleaned.to_string());
        msg.model = self.agent.active_turn_model.clone();
        msg.turn_id = self.agent.active_turn_uid.clone();
        msg.item_id = self.agent.streaming_item_id.clone();
        self.thread.messages.push(msg);
        self.agent.streaming_msg_idx = Some(self.thread.messages.len() - 1);
        self.thread.updated_at = Utc::now();
    }

    fn apply_usage(
        &mut self,
        u_agent: AgentKind,
        input: u64,
        output: u64,
        visible_output: u64,
        cumulative: bool,
    ) {
        if u_agent == AgentKind::Gemini {
            let (d_in, d_out) = self
                .agent
                .metrics
                .record_agy_usage(input, output, cumulative);
            self.quota.agy_session_in = self.quota.agy_session_in.saturating_add(d_in);
            self.quota.agy_session_out = self.quota.agy_session_out.saturating_add(d_out);
        }
        // Keep internal TPS calculation up to date; stats are stamped once at finish_response.
        let _ = self.agent.metrics.compute_usage_tps(output, visible_output);
    }

    fn finish_response(&mut self, agent: AgentKind, final_text: String) {
        let turn_start = self
            .agent
            .active_turn_start_idx
            .unwrap_or_else(|| self.thread.messages.len());
        let assistant_indices: Vec<usize> = (turn_start..self.thread.messages.len())
            .filter(|&i| matches!(self.thread.messages[i].role, MessageRole::Assistant(a) if a == agent))
            .collect();

        if assistant_indices.is_empty() {
            if !final_text.trim().is_empty() {
                let mut msg = ChatMessage::basic(MessageRole::Assistant(agent), final_text);
                msg.model = self.agent.active_turn_model.clone();
                msg.turn_id = self.agent.active_turn_uid.clone();
                msg.item_id = self.agent.streaming_item_id.clone();
                self.thread.messages.push(msg);
            }
        } else {
            let streamed_trim = self.agent.streamed_turn_text.trim();
            let final_trim = final_text.trim();
            if !final_trim.is_empty() && final_trim != streamed_trim {
                if let Some(rest) = final_trim.strip_prefix(streamed_trim) {
                    let rest = rest.trim_start_matches(['\n', '\r']);
                    if !rest.is_empty() {
                        if let Some(idx) = self.agent.streaming_msg_idx {
                            if idx + 1 == self.thread.messages.len()
                                && matches!(
                                    self.thread.messages.get(idx).map(|m| &m.role),
                                    Some(MessageRole::Assistant(a)) if *a == agent
                                )
                            {
                                self.thread.messages[idx].content.push_str(rest);
                            } else {
                                let mut msg = ChatMessage::basic(
                                    MessageRole::Assistant(agent),
                                    rest.to_string(),
                                );
                                msg.model = self.agent.active_turn_model.clone();
                                msg.turn_id = self.agent.active_turn_uid.clone();
                                self.thread.messages.push(msg);
                            }
                        } else {
                            let mut msg =
                                ChatMessage::basic(MessageRole::Assistant(agent), rest.to_string());
                            msg.model = self.agent.active_turn_model.clone();
                            msg.turn_id = self.agent.active_turn_uid.clone();
                            self.thread.messages.push(msg);
                        }
                    }
                }
            }
        }

        // Recompute assistant indices for this turn and stamp final stats ONLY on the last block.
        let final_indices: Vec<usize> = (turn_start..self.thread.messages.len())
            .filter(|&i| matches!(self.thread.messages[i].role, MessageRole::Assistant(a) if a == agent))
            .collect();
        if let Some(&last_idx) = final_indices.last() {
            let combined: String = final_indices
                .iter()
                .map(|&i| self.thread.messages[i].content.as_str())
                .collect::<Vec<_>>()
                .join("\n\n");
            let tps = self.agent.metrics.finalize_tps(&combined);
            let secs = self.agent.metrics.elapsed_secs_f32();
            for &idx in &final_indices[..final_indices.len() - 1] {
                if let Some(m) = self.thread.messages.get_mut(idx) {
                    m.response_secs = None;
                    m.tokens_per_sec = None;
                }
            }
            if let Some(last) = self.thread.messages.get_mut(last_idx) {
                last.tokens_per_sec = tps;
                last.response_secs = secs;
            }
        }
        self.thread.updated_at = Utc::now();
    }
}
