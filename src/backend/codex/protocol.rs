use crate::types::{SafetyMode, SteerMessage};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};

/// Map `SafetyMode` to `(approvalPolicy, sandbox)` for `codex app-server`.
pub(super) fn codex_safety_params(safety: SafetyMode) -> (&'static str, &'static str) {
    match safety {
        SafetyMode::Plan => ("untrusted", "read-only"),
        SafetyMode::Safe => ("on-request", "workspace-write"),
        SafetyMode::Auto => ("never", "workspace-write"),
    }
}

pub(super) fn input_items(prompt: &str, images: &[String]) -> Vec<Value> {
    let mut items = vec![json!({ "type": "text", "text": prompt, "text_elements": [] })];
    for path in images
        .iter()
        .map(|img| img.trim())
        .filter(|p| !p.is_empty())
    {
        items.push(json!({ "type": "localImage", "path": path }));
    }
    items
}

pub(super) fn steer_params(thread: &str, turn: &str, steer: &SteerMessage) -> Value {
    json!({
        "threadId": thread,
        "expectedTurnId": turn,
        "input": input_items(&steer.prompt, &steer.images),
    })
}

// App replaces the receiver on the first fallback. Replay all unconfirmed input together.
pub(super) fn fallback_input(
    pending: HashMap<i64, SteerMessage>,
    queued: VecDeque<SteerMessage>,
) -> Option<SteerMessage> {
    let mut requests: Vec<_> = pending.into_iter().collect();
    requests.sort_unstable_by_key(|(id, _)| *id);
    requests
        .into_iter()
        .map(|(_, msg)| msg)
        .chain(queued)
        .reduce(|mut first, next| {
            first.prompt.push_str("\n\n");
            first.prompt.push_str(&next.prompt);
            first.images.extend(next.images);
            first
        })
}
