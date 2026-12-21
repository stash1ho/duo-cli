use crate::app::state::{ActivePermissionOverlay, ActiveQuestionOverlay, App};
use crate::platform::maybe_notify_user;
use crate::types::{AgentKind, BackendEvent};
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
            BackendEvent::TextDelta(delta) => {
                self.append_delta(delta);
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
                self.finish_response(final_text);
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

    fn append_delta(&mut self, delta: String) {
        self.agent.metrics.record_delta(&delta);
        if let Some(idx) = self.agent.streaming_msg_idx {
            if let Some(msg) = self.thread.messages.get_mut(idx) {
                msg.content.push_str(&delta);
            }
        }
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
        if let Some(tps) = self.agent.metrics.compute_usage_tps(output, visible_output) {
            if let Some(idx) = self.agent.streaming_msg_idx {
                if let Some(msg) = self.thread.messages.get_mut(idx) {
                    msg.tokens_per_sec = Some(tps);
                }
            }
        }
    }

    fn finish_response(&mut self, final_text: String) {
        if let Some(idx) = self.agent.streaming_msg_idx {
            if let Some(msg) = self.thread.messages.get_mut(idx) {
                if msg.content.trim().is_empty() && !final_text.trim().is_empty() {
                    msg.content = final_text;
                }
                if msg.tokens_per_sec.is_none() {
                    msg.tokens_per_sec = self.agent.metrics.finalize_tps(&msg.content);
                }
                if msg.response_secs.is_none() {
                    msg.response_secs = self.agent.metrics.elapsed_secs_f32();
                }
            }
        }
        self.thread.updated_at = Utc::now();
    }
}
