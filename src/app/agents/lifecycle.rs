use crate::app::state::App;
use crate::orchestrator::PlanDecision;
use std::time::Instant;

impl App {
    pub(in crate::app) fn reset_turn_timing(&mut self) {
        self.clear_turn_timing();
        self.agent.turn_started_at = Some(Instant::now());
    }

    pub(in crate::app) fn clear_turn_timing(&mut self) {
        self.agent.turn_started_at = None;
        self.agent.prompt_sent_at = None;
        self.agent.last_delta_at = None;
        self.agent.active_stream_secs = 0.0;
        self.agent.active_stream_chars = 0;
        self.agent.active_stream_est_tokens = 0.0;
        self.agent.delta_chunks = 0;
        self.agent.stream_chars = 0;
        self.agent.live_tps = None;
        self.agent.turn_agy_in = 0;
        self.agent.turn_agy_out = 0;
    }

    pub(in crate::app) fn cancel_active(&mut self) {
        self.agent.active_turn_id = self.agent.active_turn_id.wrapping_add(1);
        self.agent.steer_tx = None;
        self.agent.active_agent = None;
        if let Some(tx) = self.agent.cancel_tx.take() {
            let _ = tx.send(true);
        }
        if let Some(pv) = self.modals.active_plan_confirm.take() {
            let _ = pv.responder.send(PlanDecision::Cancel);
        }
        if let Some(perm) = self.modals.active_permission.take() {
            let _ = perm.req.responder.send(None);
        }
        if let Some(q) = self.modals.active_question.take() {
            if let Some(resp) = q.req.responder {
                let _ = resp.send(None);
            }
        }
        self.agent.busy_label = None;
        self.agent.streaming_msg_idx = None;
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
