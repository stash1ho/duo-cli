use crate::app::state::App;
use crate::types::{AgentKind, ChatMessage, MessageRole, ToolCallUpdate, ToolCategory};
use chrono::Utc;

fn is_empty_thought(upd: &ToolCallUpdate) -> bool {
    if upd.category != ToolCategory::Thought {
        return false;
    }
    let s = upd.summary.trim();
    s.is_empty()
        || s.eq_ignore_ascii_case("thought")
        || s.eq_ignore_ascii_case("мысль")
        || s == "Thought for 0s"
        || s == "Thought for 0с"
}

impl App {
    pub(in crate::app) fn apply_tool_update(&mut self, agent: AgentKind, upd: ToolCallUpdate) {
        if is_empty_thought(&upd) {
            return;
        }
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

        // Search backward strictly within the active turn without stopping at
        // intermediate Assistant text blocks, so late updates mutate in place.
        let turn_start = self.agent.active_turn_start_idx.unwrap_or(0);
        let mut existing_idx = None;
        if !upd.call_id.is_empty() {
            for i in (turn_start..self.thread.messages.len()).rev() {
                let m = &self.thread.messages[i];
                match m.role {
                    MessageRole::User | MessageRole::OrchStep { .. } | MessageRole::Bash { .. } => {
                        break
                    }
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
                if upd.tool_name.is_some() {
                    msg.tool_name = upd.tool_name;
                }
                if upd.command.is_some() {
                    msg.tool_command = upd.command;
                }
                if !upd.files.is_empty() {
                    msg.tool_files = upd.files;
                }
                if upd.output.is_some() {
                    msg.tool_output = upd.output;
                }
                if upd.error.is_some() {
                    msg.tool_error = upd.error;
                }
            }
        } else {
            // Preserve true chronological order: close any open assistant text block
            // and append the new tool message at the tail instead of inserting above text.
            if upd.category != ToolCategory::Thought {
                self.agent.streaming_msg_idx = None;
            }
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
            msg.turn_id = self.agent.active_turn_uid.clone();
            msg.tool_name = upd.tool_name;
            msg.tool_command = upd.command;
            msg.tool_files = upd.files;
            msg.tool_output = upd.output;
            msg.tool_error = upd.error;
            self.thread.messages.push(msg);
        }
        self.thread.updated_at = Utc::now();
    }
}
