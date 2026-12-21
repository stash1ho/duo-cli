mod agy;
pub mod bash;
mod codex;
mod shared;

use crate::types::{
    AgentKind, BackendEvent, ChatMessage, DuoThread, MessageRole, SafetyMode, SteerMessage,
};
use tokio::sync::{mpsc, watch};

/// Options passed to a backend agent turn.
#[derive(Debug, Clone)]
pub struct RunOptions {
    pub bin_path: String,
    pub workspace: String,
    pub model: String,
    pub effort: String,
    pub safety: SafetyMode,
    pub session_id: Option<String>,
    pub prompt: String,
    pub images: Vec<String>,
    pub agy_orch_planner: Option<String>,
}

/// Build a prompt with `<handoff_context>` when switching agents inside the same `DuoThread`.
#[cfg(test)]
pub fn build_prompt_with_handoff(
    thread: &DuoThread,
    target: AgentKind,
    user_prompt: &str,
) -> (String, usize) {
    build_prompt_with_handoff_opts(thread, target, user_prompt, true, 12)
}

/// Configurable version of `build_prompt_with_handoff` controlled by `/settings`.
pub fn build_prompt_with_handoff_opts(
    thread: &DuoThread,
    target: AgentKind,
    user_prompt: &str,
    enabled: bool,
    max_messages: usize,
) -> (String, usize) {
    let last_idx = match target {
        AgentKind::Gemini => thread.last_synced_agy_idx,
        AgentKind::Gpt => thread.last_synced_codex_idx,
    };

    let next_sync_idx = thread.messages.len();
    if !enabled || max_messages == 0 {
        return (user_prompt.to_string(), next_sync_idx);
    }

    let trimmed_prompt = user_prompt.trim();
    // Exclude the trailing user message of the current turn so it is never duplicated inside `<handoff_context>`.
    let effective_end = if !trimmed_prompt.is_empty()
        && thread.messages.last().is_some_and(|m| {
            matches!(m.role, MessageRole::User) && m.content.trim() == trimmed_prompt
        }) {
        thread.messages.len().saturating_sub(1)
    } else {
        thread.messages.len()
    };

    if last_idx >= effective_end {
        return (user_prompt.to_string(), next_sync_idx);
    }

    // Collect recent unsynced turns excluding pure tool noise.
    let unsynced: Vec<&ChatMessage> = thread.messages[last_idx..effective_end]
        .iter()
        .filter(|m| !matches!(m.role, MessageRole::Tool(_) | MessageRole::System))
        .collect();

    if unsynced.is_empty() {
        return (user_prompt.to_string(), next_sync_idx);
    }

    // Only emit handoff context when there is output from the other agent, orchestration, or bash.
    let needs_handoff = unsynced.iter().any(|m| match &m.role {
        MessageRole::Assistant(a) => *a != target,
        MessageRole::OrchStep { .. } | MessageRole::Bash { .. } => true,
        _ => false,
    });

    if !needs_handoff {
        return (user_prompt.to_string(), next_sync_idx);
    }

    // Coalesce consecutive Assistant segments from the same agent so chronological
    // segmentation never evicts earlier turns or splits one reply across handoff slots.
    let mut logical: Vec<(String, String)> = Vec::new();
    for msg in unsynced {
        let who = match &msg.role {
            MessageRole::User => "User".to_string(),
            MessageRole::Assistant(a) => a.label().to_string(),
            MessageRole::OrchStep { from, to, phase } => {
                format!("Orch({}->{}: {})", from.label(), to.label(), phase)
            }
            MessageRole::Tool(a) => format!("Tool({})", a.label()),
            MessageRole::Bash { command, exit_code } => match exit_code {
                Some(c) => format!("Bash `$ {command}` (exit {c})"),
                None => format!("Bash `$ {command}`"),
            },
            MessageRole::System => "System".to_string(),
        };
        let text = msg.content.trim();
        if text.is_empty() {
            continue;
        }
        if matches!(msg.role, MessageRole::Assistant(_)) {
            if let Some((prev_who, prev_text)) = logical.last_mut() {
                if prev_who == &who {
                    prev_text.push_str("\n\n");
                    prev_text.push_str(text);
                    continue;
                }
            }
        }
        logical.push((who, text.to_string()));
    }

    // Collect newest-first within character budget so the most recent context is preserved.
    let max_total_chars = 6000usize;
    let mut used_chars = 0usize;
    let mut selected_rev: Vec<String> = Vec::new();
    for (who, body) in logical.iter().rev().take(max_messages.clamp(1, 50)) {
        let snippet = if body.chars().count() > 1200 {
            let head: String = body.chars().take(480).collect();
            let tail: String = body
                .chars()
                .rev()
                .take(700)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            format!("{head}\n…\n{tail}")
        } else {
            body.clone()
        };
        let entry = format!("[{who}]: {snippet}\n\n");
        let entry_chars = entry.chars().count();
        if used_chars + entry_chars > max_total_chars {
            break;
        }
        used_chars += entry_chars;
        selected_rev.push(entry);
    }

    if selected_rev.is_empty() {
        return (user_prompt.to_string(), next_sync_idx);
    }
    selected_rev.reverse();
    let ctx: String = selected_rev.concat();

    if trimmed_prompt.is_empty() {
        let context_only = format!(
            "<handoff_context>\nНиже последние сообщения из этого же общего чата (от пользователя, другого агента и bash), чтобы ты продолжил с полным контекстом:\n\n{ctx}</handoff_context>"
        );
        return (context_only, next_sync_idx);
    }

    let combined = format!(
        "<handoff_context>\nНиже последние сообщения из этого же общего чата (от пользователя, другого агента и bash), чтобы ты продолжил с полным контекстом:\n\n{ctx}</handoff_context>\n\nТекущий запрос:\n{user_prompt}"
    );
    (combined, next_sync_idx)
}

/// Dispatch a streaming turn to either `agy` or `codex`.
pub async fn run_agent_turn(
    agent: AgentKind,
    opts: RunOptions,
    tx: mpsc::UnboundedSender<BackendEvent>,
    cancel_rx: watch::Receiver<bool>,
    steer_rx: mpsc::UnboundedReceiver<SteerMessage>,
) {
    match agent {
        AgentKind::Gemini => agy::run_agy_turn(opts, tx, cancel_rx, steer_rx).await,
        AgentKind::Gpt => codex::run_codex_turn(opts, tx, cancel_rx, steer_rx).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(role: MessageRole, content: &str) -> ChatMessage {
        let mut m = ChatMessage::basic(role, content);
        m.id = "1".into();
        m
    }

    #[test]
    fn test_handoff_skips_same_agent_and_current_user_prompt() {
        let mut t = DuoThread::new("/tmp".into());
        t.messages.push(msg(MessageRole::User, "Привет"));
        let (p1, _) = build_prompt_with_handoff(&t, AgentKind::Gemini, "Привет");
        assert_eq!(p1, "Привет");

        t.messages
            .push(msg(MessageRole::Assistant(AgentKind::Gemini), "Здравствуй"));
        t.last_synced_agy_idx = t.messages.len();
        t.messages.push(msg(MessageRole::User, "Как дела?"));
        let (p2, _) = build_prompt_with_handoff(&t, AgentKind::Gemini, "Как дела?");
        assert_eq!(p2, "Как дела?");
    }

    #[test]
    fn test_handoff_includes_other_agent_and_bash_without_duplicating_current_user() {
        let mut t = DuoThread::new("/tmp".into());
        t.messages.push(msg(MessageRole::User, "Первый вопрос"));
        t.messages
            .push(msg(MessageRole::Assistant(AgentKind::Gpt), "Ответ GPT"));
        t.messages.push(msg(
            MessageRole::Bash {
                command: "ls".into(),
                exit_code: Some(0),
            },
            "Cargo.toml",
        ));
        t.messages.push(msg(MessageRole::User, "Продолжи"));

        let (p, _) = build_prompt_with_handoff(&t, AgentKind::Gemini, "Продолжи");
        assert!(p.contains("<handoff_context>"));
        assert!(p.contains("Ответ GPT"));
        assert!(p.contains("Bash `$ ls` (exit 0)"));
        assert_eq!(p.matches("Продолжи").count(), 1);

        let (disabled, _) =
            build_prompt_with_handoff_opts(&t, AgentKind::Gemini, "Продолжи", false, 12);
        assert_eq!(disabled, "Продолжи");
    }
}

#[cfg(all(test, unix))]
mod process_lifecycle_tests;
#[cfg(all(test, unix))]
mod subprocess_tests;
