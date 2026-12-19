use crate::app::agents::lifecycle::{compute_effective_tps, estimate_tokens};
use crate::app::state::{ActivePermissionOverlay, ActiveQuestionOverlay, App};
use crate::platform::maybe_notify_user;
use crate::types::{AgentKind, BackendEvent};
use chrono::Utc;
use std::time::Instant;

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
                self.agent.prompt_sent_at = Some(Instant::now());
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
                    self.agent.last_delta_at = None;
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
                if (err.to_ascii_lowercase().contains("limit")
                    || err.to_ascii_lowercase().contains("quota")
                    || err.contains("429"))
                    && agent == AgentKind::Gemini
                {
                    self.quota.agy_status = "LIMIT".to_string();
                }
                self.push_system_message(format!("[{}] Ошибка: {err}", agent.label()));
                true
            }
        }
    }

    fn append_delta(&mut self, delta: String) {
        let now = Instant::now();
        let ch_cnt = delta.chars().count();
        let est_tok = estimate_tokens(&delta);
        if let Some(prev) = self.agent.last_delta_at {
            let dt = now.saturating_duration_since(prev).as_secs_f32();
            if dt <= 3.0 {
                self.agent.active_stream_secs += dt;
                self.agent.active_stream_chars =
                    self.agent.active_stream_chars.saturating_add(ch_cnt);
                self.agent.active_stream_est_tokens += est_tok;
            }
        }
        self.agent.last_delta_at = Some(now);
        self.agent.delta_chunks = self.agent.delta_chunks.saturating_add(1);
        self.agent.stream_chars = self.agent.stream_chars.saturating_add(ch_cnt);
        if self.agent.delta_chunks >= 2
            && self.agent.active_stream_secs >= 0.05
            && self.agent.active_stream_chars >= 2
        {
            let rate = self.agent.active_stream_est_tokens.max(1.0) / self.agent.active_stream_secs;
            if rate <= 800.0 {
                self.agent.live_tps = Some(rate);
            } else if let Some(total) = self
                .agent
                .prompt_sent_at
                .or(self.agent.turn_started_at)
                .map(|ts| now.saturating_duration_since(ts).as_secs_f32())
            {
                if total >= 0.1 {
                    let all_est = self.agent.active_stream_est_tokens.max(1.0);
                    self.agent.live_tps = Some(all_est / total);
                }
            }
        }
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
            if cumulative {
                let d_in = input.saturating_sub(self.agent.turn_agy_in);
                let d_out = output.saturating_sub(self.agent.turn_agy_out);
                self.agent.turn_agy_in = self.agent.turn_agy_in.max(input);
                self.agent.turn_agy_out = self.agent.turn_agy_out.max(output);
                self.quota.agy_session_in = self.quota.agy_session_in.saturating_add(d_in);
                self.quota.agy_session_out = self.quota.agy_session_out.saturating_add(d_out);
            } else {
                self.quota.agy_session_in = self.quota.agy_session_in.saturating_add(input);
                self.quota.agy_session_out = self.quota.agy_session_out.saturating_add(output);
            }
        }
        if output > 0 || visible_output > 0 {
            let gen_secs = self
                .agent
                .prompt_sent_at
                .or(self.agent.turn_started_at)
                .map(|t| t.elapsed().as_secs_f32())
                .unwrap_or(0.0);
            if let Some(tps) = compute_effective_tps(
                visible_output,
                output,
                self.agent.stream_chars,
                self.agent.active_stream_chars,
                self.agent.delta_chunks,
                self.agent.active_stream_secs,
                gen_secs,
            ) {
                self.agent.live_tps = Some(tps);
                if let Some(idx) = self.agent.streaming_msg_idx {
                    if let Some(msg) = self.thread.messages.get_mut(idx) {
                        msg.tokens_per_sec = Some(tps);
                    }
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
                    msg.tokens_per_sec = self.agent.live_tps.or_else(|| {
                        if self.agent.delta_chunks >= 2
                            && self.agent.active_stream_secs >= 0.015
                            && self.agent.active_stream_chars >= 2
                        {
                            let rate = self.agent.active_stream_est_tokens.max(1.0)
                                / self.agent.active_stream_secs;
                            if rate <= 800.0 {
                                return Some(rate);
                            }
                        }
                        let est_tok = estimate_tokens(&msg.content);
                        let gen_secs = self
                            .agent
                            .prompt_sent_at
                            .or(self.agent.turn_started_at)
                            .map(|t| t.elapsed().as_secs_f32())
                            .unwrap_or(0.0);
                        if est_tok > 0.0 && gen_secs > 0.0 {
                            Some(est_tok / gen_secs.max(0.05))
                        } else {
                            None
                        }
                    });
                }
                if msg.response_secs.is_none() {
                    msg.response_secs = self
                        .agent
                        .turn_started_at
                        .map(|t| t.elapsed().as_secs_f32());
                }
            }
        }
        self.thread.updated_at = Utc::now();
    }
}
