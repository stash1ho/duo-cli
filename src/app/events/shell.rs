use crate::app::state::App;
use crate::backend::bash::BashEvent;
use crate::types::MessageRole;
use chrono::Utc;

impl App {
    pub(super) fn bash_event(&mut self, turn_id: u64, bev: BashEvent) {
        if turn_id != self.agent.active_turn_id {
            return;
        }
        match bev {
            BashEvent::Output(line) => {
                if let Some(idx) = self.agent.streaming_msg_idx {
                    if let Some(msg) = self.thread.messages.get_mut(idx) {
                        let max_bash_bytes = self.config.bash_max_output_kb.max(4) * 1024;
                        if msg.content.len() < max_bash_bytes {
                            msg.content.push_str(&line);
                            msg.content.push('\n');
                        } else if !msg.content.ends_with("... [вывод обрезан]") {
                            msg.content.push_str("... [вывод обрезан]");
                        }
                    }
                }
            }
            BashEvent::Done { exit_code } => {
                if let Some(idx) = self.agent.streaming_msg_idx {
                    if let Some(msg) = self.thread.messages.get_mut(idx) {
                        if let MessageRole::Bash {
                            exit_code: ref mut ec,
                            ..
                        } = msg.role
                        {
                            *ec = exit_code;
                        }
                        msg.content = msg.content.trim_end().to_string();
                        msg.response_secs = self
                            .agent
                            .turn_started_at
                            .map(|t| t.elapsed().as_secs_f32());
                    }
                }
                self.agent.busy_label = None;
                self.agent.streaming_msg_idx = None;
                self.agent.cancel_tx = None;
                self.clear_turn_timing();
                self.thread.updated_at = Utc::now();
                self.spawn_save_thread();
                self.maybe_dispatch_queued_prompt();
            }
            BashEvent::Error(err) => {
                if let Some(idx) = self.agent.streaming_msg_idx {
                    if let Some(msg) = self.thread.messages.get_mut(idx) {
                        if !msg.content.is_empty() && !msg.content.ends_with('\n') {
                            msg.content.push('\n');
                        }
                        msg.content.push_str(&err);
                        if let MessageRole::Bash {
                            exit_code: ref mut ec,
                            ..
                        } = msg.role
                        {
                            *ec = Some(if err.contains("Esc") { 130 } else { 1 });
                        }
                        msg.response_secs = self
                            .agent
                            .turn_started_at
                            .map(|t| t.elapsed().as_secs_f32());
                    }
                }
                self.agent.busy_label = None;
                self.agent.streaming_msg_idx = None;
                self.agent.cancel_tx = None;
                self.clear_turn_timing();
                self.thread.updated_at = Utc::now();
                self.spawn_save_thread();
            }
        }
        self.needs_redraw = true;
    }
}
