use crate::app::state::{App, TurnMetrics};
use std::time::Instant;

impl TurnMetrics {
    pub(in crate::app) fn reset(&mut self) {
        self.clear();
        self.turn_started_at = Some(Instant::now());
    }

    pub(in crate::app) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(in crate::app) fn mark_prompt_sent(&mut self) {
        self.prompt_sent_at = Some(Instant::now());
    }

    pub(in crate::app) fn reset_delta_gap(&mut self) {
        self.last_delta_at = None;
    }

    pub(in crate::app) fn record_delta(&mut self, delta: &str) {
        let now = Instant::now();
        let ch_cnt = delta.chars().count();
        let est_tok = estimate_tokens(delta);
        if let Some(prev) = self.last_delta_at {
            let dt = now.saturating_duration_since(prev).as_secs_f32();
            if dt <= 3.0 {
                self.active_stream_secs += dt;
                self.active_stream_chars = self.active_stream_chars.saturating_add(ch_cnt);
                self.active_stream_est_tokens += est_tok;
            }
        }
        self.last_delta_at = Some(now);
        self.delta_chunks = self.delta_chunks.saturating_add(1);
        self.stream_chars = self.stream_chars.saturating_add(ch_cnt);
        if self.delta_chunks >= 2
            && self.active_stream_secs >= 0.05
            && self.active_stream_chars >= 2
        {
            let rate = self.active_stream_est_tokens.max(1.0) / self.active_stream_secs;
            if rate <= 800.0 {
                self.live_tps = Some(rate);
            } else if let Some(total) = self
                .prompt_sent_at
                .or(self.turn_started_at)
                .map(|ts| now.saturating_duration_since(ts).as_secs_f32())
            {
                if total >= 0.1 {
                    let all_est = self.active_stream_est_tokens.max(1.0);
                    self.live_tps = Some(all_est / total);
                }
            }
        }
    }

    pub(in crate::app) fn record_agy_usage(
        &mut self,
        input: u64,
        output: u64,
        cumulative: bool,
    ) -> (u64, u64) {
        if cumulative {
            let d_in = input.saturating_sub(self.turn_agy_in);
            let d_out = output.saturating_sub(self.turn_agy_out);
            self.turn_agy_in = self.turn_agy_in.max(input);
            self.turn_agy_out = self.turn_agy_out.max(output);
            (d_in, d_out)
        } else {
            (input, output)
        }
    }

    pub(in crate::app) fn compute_usage_tps(
        &mut self,
        output: u64,
        visible_output: u64,
    ) -> Option<f32> {
        if output == 0 && visible_output == 0 {
            return None;
        }
        let gen_secs = self
            .prompt_sent_at
            .or(self.turn_started_at)
            .map(|t| t.elapsed().as_secs_f32())
            .unwrap_or(0.0);
        let tps = compute_effective_tps(
            visible_output,
            output,
            self.stream_chars,
            self.active_stream_chars,
            self.delta_chunks,
            self.active_stream_secs,
            gen_secs,
        )?;
        self.live_tps = Some(tps);
        Some(tps)
    }

    pub(in crate::app) fn finalize_tps(&self, msg_content: &str) -> Option<f32> {
        self.live_tps.or_else(|| {
            if self.delta_chunks >= 2
                && self.active_stream_secs >= 0.015
                && self.active_stream_chars >= 2
            {
                let rate = self.active_stream_est_tokens.max(1.0) / self.active_stream_secs;
                if rate <= 800.0 {
                    return Some(rate);
                }
            }
            let est_tok = estimate_tokens(msg_content);
            let gen_secs = self
                .prompt_sent_at
                .or(self.turn_started_at)
                .map(|t| t.elapsed().as_secs_f32())
                .unwrap_or(0.0);
            if est_tok > 0.0 && gen_secs > 0.0 {
                Some(est_tok / gen_secs.max(0.05))
            } else {
                None
            }
        })
    }

    pub(in crate::app) fn elapsed_secs_u64(&self) -> Option<u64> {
        self.turn_started_at.map(|t| t.elapsed().as_secs())
    }

    pub(in crate::app) fn elapsed_secs_f32(&self) -> Option<f32> {
        self.turn_started_at.map(|t| t.elapsed().as_secs_f32())
    }
}

impl App {
    pub(in crate::app) fn reset_turn_timing(&mut self) {
        self.agent.metrics.reset();
    }

    pub(in crate::app) fn clear_turn_timing(&mut self) {
        self.agent.metrics.clear();
    }

    pub(in crate::app) fn begin_agent_turn(
        &mut self,
        agent: crate::types::AgentKind,
        model: String,
    ) {
        self.agent.streaming_msg_idx = None;
        self.agent.streaming_item_id = None;
        self.agent.streamed_turn_text.clear();
        self.agent.active_turn_uid = Some(uuid::Uuid::new_v4().to_string());
        self.agent.active_turn_start_idx = Some(self.thread.messages.len());
        self.agent.active_turn_model = Some(model);
        self.agent.active_turn_agent = Some(agent);
        self.agent.active_agent = Some(agent);
    }

    pub(in crate::app) fn clear_active_turn_tracking(&mut self) {
        self.agent.streaming_msg_idx = None;
        self.agent.streaming_item_id = None;
        self.agent.streamed_turn_text.clear();
        self.agent.active_turn_uid = None;
        self.agent.active_turn_start_idx = None;
        self.agent.active_turn_model = None;
        self.agent.active_turn_agent = None;
    }

    pub(in crate::app) fn mark_running_tools_cancelled(&mut self) {
        let start = self.agent.active_turn_start_idx.unwrap_or(0);
        for msg in self.thread.messages.iter_mut().skip(start) {
            if matches!(msg.role, crate::types::MessageRole::Tool(_))
                && msg.tool_status == Some(crate::types::ToolStatus::Running)
            {
                msg.tool_status = Some(crate::types::ToolStatus::Cancelled);
            }
        }
    }

    pub(in crate::app) fn cancel_active(&mut self) {
        self.mark_running_tools_cancelled();
        self.agent.next_turn_id();
        self.agent.steer_tx = None;
        self.agent.active_agent = None;
        if let Some(tx) = self.agent.cancel_tx.take() {
            let _ = tx.send(true);
        }
        self.agent.move_active_to_draining();
        self.modals.cancel_overlays();
        self.agent.busy_label = None;
        self.clear_active_turn_tracking();
        self.clear_turn_timing();
    }
}
/// Script-aware token estimator (~4 chars/token for ASCII, ~2.2 chars/token for Cyrillic/UTF-8).
pub(in crate::app) fn estimate_tokens(text: &str) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let mut ascii = 0usize;
    let mut non_ascii = 0usize;
    for ch in text.chars() {
        if ch.is_ascii() {
            ascii += 1;
        } else {
            non_ascii += 1;
        }
    }
    (ascii as f32 / 4.0) + (non_ascii as f32 / 2.2)
}

/// Compute generation speed (tok/s) accurately for both short fast streams and long multi-step turns:
/// - Uses unbiased post-first-chunk active streaming span (excluding process startup, TTFT, and tool pauses)
///   when visible text streamed across >= 2 chunks over >= 15ms.
/// - Rejects instant pipe-buffered bursts (>800 tok/s) and whole-turn tool/reasoning payloads mismatched to visible text.
/// - Always falls back to total_tok / gen_turn_secs so tok/s never disappears on short or single-chunk replies.
pub(in crate::app) fn compute_effective_tps(
    visible_output: u64,
    total_output: u64,
    stream_chars: usize,
    active_stream_chars: usize,
    delta_chunks: usize,
    active_stream_secs: f32,
    gen_turn_secs: f32,
) -> Option<f32> {
    let total_tok = total_output.max(visible_output);
    if total_tok == 0 {
        return None;
    }
    // Cyrillic/emoji can tokenize around ~1.2-2.2 chars/token; if visible_output exceeds ~chars/1.1,
    // it includes tool-call payloads or thoughts produced outside the visible text stream.
    let max_stream_tokens = (stream_chars as f32 / 1.1).max(20.0);
    let matches_visible_stream = visible_output > 0
        && stream_chars > 0
        && active_stream_chars >= 2
        && (visible_output as f32) <= max_stream_tokens
        && delta_chunks >= 2
        && active_stream_secs >= 0.015;

    if matches_visible_stream {
        let frac = (active_stream_chars as f32 / stream_chars as f32).clamp(0.1, 1.0);
        let stream_tok = (visible_output as f32 * frac).max(1.0);
        let stream_rate = stream_tok / active_stream_secs;
        if stream_rate <= 800.0 || gen_turn_secs <= active_stream_secs * 2.0 {
            return Some(stream_rate);
        }
    }

    if gen_turn_secs > 0.0 {
        Some(total_tok as f32 / gen_turn_secs.max(0.05))
    } else {
        None
    }
}
