use crate::app::state::App;
use crate::types::{AgentKind, ChatMessage, MessageRole, ToolCallUpdate};
use chrono::Utc;

impl App {
    pub(in crate::app) fn apply_tool_update(&mut self, agent: AgentKind, upd: ToolCallUpdate) {
        let prefix = match agent {
            AgentKind::Gemini => "agy: ",
            AgentKind::Gpt => "codex: ",
        };
        let has_prefix = upd.summary.starts_with("agy: ")
            || upd.summary.starts_with("agy $ ")
            || upd.summary.starts_with("agy ! ")
            || upd.summary.starts_with("codex: ")
            || upd.summary.starts_with("codex $ ")
            || upd.summary.starts_with("codex ! ");
        let display_text = if has_prefix {
            upd.summary
        } else {
            format!("{prefix}{}", upd.summary)
        };

        // Scope tool updates strictly to the active turn so prior-turn items/thoughts
        // (e.g., identical call_id "agy-thought" or empty IDs) are never mutated.
        let mut existing_idx = None;
        if !upd.call_id.is_empty() {
            for i in (0..self.thread.messages.len()).rev() {
                let m = &self.thread.messages[i];
                match m.role {
                    MessageRole::User | MessageRole::OrchStep { .. } | MessageRole::Bash { .. } => {
                        break
                    }
                    MessageRole::Assistant(_) if self.agent.streaming_msg_idx != Some(i) => break,
                    MessageRole::Tool(_)
                        if m.tool_call_id.as_deref() == Some(upd.call_id.as_str()) =>
                    {
                        existing_idx = Some(i);
                        break;
                    }
                    _ => {}
                }
            }
        }

        if let Some(idx) = existing_idx {
            if let Some(msg) = self.thread.messages.get_mut(idx) {
                msg.content = display_text;
                msg.tool_status = Some(upd.status);
                msg.tool_category = Some(upd.category);
                if upd.target.is_some() {
                    msg.tool_target = upd.target;
                }
                if upd.diff.is_some() {
                    msg.tool_diff = upd.diff;
                }
            }
        } else {
            let mut msg = ChatMessage::basic(MessageRole::Tool(agent), display_text);
            msg.tool_call_id = if upd.call_id.is_empty() {
                None
            } else {
                Some(upd.call_id)
            };
            msg.tool_status = Some(upd.status);
            msg.tool_category = Some(upd.category);
            msg.tool_target = upd.target;
            msg.tool_diff = upd.diff;
            if let Some(idx) = self.agent.streaming_msg_idx {
                if idx <= self.thread.messages.len() {
                    self.thread.messages.insert(idx, msg);
                    self.agent.streaming_msg_idx = Some(idx + 1);
                    self.thread.updated_at = Utc::now();
                    return;
                }
            }
            self.thread.messages.push(msg);
        }
        self.thread.updated_at = Utc::now();
    }
}
