use crate::store::native::{
    load_native_agy_messages, load_native_codex_messages, native_agy_mtime, native_codex_mtime,
};
use crate::types::{AgentKind, ChatMessage, DuoThread, MessageRole};
use chrono::{DateTime, Utc};

fn set_synced_idx(thread: &mut DuoThread, agent: AgentKind, len: usize) {
    match agent {
        AgentKind::Gemini => thread.last_synced_agy_idx = len,
        AgentKind::Gpt => thread.last_synced_codex_idx = len,
    }
}

fn messages_match_for_merge(existing: &ChatMessage, native: &ChatMessage) -> bool {
    if existing.role != native.role {
        return false;
    }
    let et = existing.content.trim();
    let nt = native.content.trim();
    if et == nt {
        return true;
    }
    if et.contains("<truncated") {
        let prefix = et.split("<truncated").next().unwrap_or(et);
        if !prefix.is_empty() && nt.starts_with(prefix) {
            return true;
        }
    }
    false
}

pub(super) fn merge_native_messages(
    thread: &mut DuoThread,
    agent: AgentKind,
    mut native_msgs: Vec<ChatMessage>,
    native_mtime: Option<DateTime<Utc>>,
) -> bool {
    let other_sid = match agent {
        AgentKind::Gemini => thread.codex_session_id.is_some(),
        AgentKind::Gpt => thread.agy_session_id.is_some(),
    };
    let has_mixed_roles = thread.messages.iter().any(|m| {
        matches!(
            m.role,
            MessageRole::Bash { .. } | MessageRole::OrchStep { .. } | MessageRole::Tool(_)
        ) || matches!(m.role, MessageRole::Assistant(a) if a != agent)
    });
    let is_single_native = !other_sid && !has_mixed_roles;

    if native_msgs.is_empty() {
        if let Some(mt) = native_mtime {
            if mt > thread.updated_at {
                thread.updated_at = mt;
                return true;
            }
        }
        return false;
    }

    if is_single_native {
        let existing_ua_count = thread
            .messages
            .iter()
            .filter(|m| {
                matches!(m.role, MessageRole::User)
                    || matches!(m.role, MessageRole::Assistant(a) if a == agent)
            })
            .count();
        let existing_last_ts = thread.messages.iter().map(|m| m.timestamp).max();
        let native_last_ts = native_msgs.iter().map(|m| m.timestamp).max();
        let existing_has_trunc = thread
            .messages
            .iter()
            .any(|m| m.content.contains("<truncated"));
        let native_has_trunc = native_msgs.iter().any(|m| m.content.contains("<truncated"));

        let newer_ts = match (native_last_ts, existing_last_ts) {
            (Some(n), Some(e)) => n > e,
            (Some(_), None) => true,
            _ => false,
        };
        let should_replace = native_msgs.len() > existing_ua_count
            || newer_ts
            || (native_msgs.len() == existing_ua_count && existing_has_trunc && !native_has_trunc);

        if should_replace {
            for nm in &mut native_msgs {
                if let Some(old) = thread
                    .messages
                    .iter()
                    .find(|om| messages_match_for_merge(om, nm))
                {
                    if nm.model.is_none() {
                        nm.model = old.model.clone();
                    }
                    if nm.tokens_per_sec.is_none() {
                        nm.tokens_per_sec = old.tokens_per_sec;
                    }
                    if nm.response_secs.is_none() {
                        nm.response_secs = old.response_secs;
                    }
                }
            }
            thread.messages = native_msgs;
            set_synced_idx(thread, agent, thread.messages.len());
            let best_ts = [Some(thread.updated_at), native_last_ts, native_mtime]
                .into_iter()
                .flatten()
                .max()
                .unwrap_or(thread.updated_at);
            thread.updated_at = best_ts;
            return true;
        }
        if let Some(mt) = native_mtime {
            if mt > thread.updated_at {
                thread.updated_at = mt;
                return true;
            }
        }
        return false;
    }

    // MIX / Bash-containing thread path: append tail strictly newer than the last anchor message.
    let anchor_idx = thread.messages.iter().rposition(|m| {
        matches!(m.role, MessageRole::User)
            || matches!(m.role, MessageRole::Assistant(a) if a == agent)
    });
    let tail: Vec<ChatMessage> = if let Some(a_idx) = anchor_idx {
        let anchor = &thread.messages[a_idx];
        if let Some(pos) = native_msgs
            .iter()
            .rposition(|nm| messages_match_for_merge(anchor, nm))
        {
            native_msgs.into_iter().skip(pos + 1).collect()
        } else {
            let anchor_ts = anchor.timestamp;
            native_msgs
                .into_iter()
                .filter(|nm| nm.timestamp > anchor_ts)
                .collect()
        }
    } else {
        native_msgs
    };

    if !tail.is_empty() {
        let tail_last_ts = tail.iter().map(|m| m.timestamp).max();
        thread.messages.extend(tail);
        set_synced_idx(thread, agent, thread.messages.len());
        let best_ts = [Some(thread.updated_at), tail_last_ts, native_mtime]
            .into_iter()
            .flatten()
            .max()
            .unwrap_or(thread.updated_at);
        thread.updated_at = best_ts;
        return true;
    }
    if let Some(mt) = native_mtime {
        if mt > thread.updated_at {
            thread.updated_at = mt;
            return true;
        }
    }
    false
}

/// Synchronize a cached `DuoThread` with any newer messages recorded in native AGY/Codex logs.
pub(crate) fn sync_thread_with_native(thread: &mut DuoThread) -> bool {
    let mut changed = false;
    if let Some(aid) = thread.agy_session_id.clone() {
        let msgs = load_native_agy_messages(&aid);
        let mt = native_agy_mtime(&aid);
        changed |= merge_native_messages(thread, AgentKind::Gemini, msgs, mt);
    }
    if let Some(cid) = thread.codex_session_id.clone() {
        let msgs = load_native_codex_messages(&cid);
        let mt = native_codex_mtime(&cid);
        changed |= merge_native_messages(thread, AgentKind::Gpt, msgs, mt);
    }
    changed
}
