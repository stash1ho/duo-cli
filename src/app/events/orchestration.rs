use crate::app::state::{ActivePlanConfirmOverlay, App};
use crate::config::TasksPanelBehavior;
use crate::orchestrator::OrchEvent;
use crate::platform::maybe_notify_user;
use crate::types::{truncate_chars, ChatMessage, MessageRole};
use chrono::Utc;

impl App {
    pub(super) fn orch_event(&mut self, turn_id: u64, oev: OrchEvent) {
        if turn_id != self.agent.active_turn_id {
            return;
        }
        match oev {
            OrchEvent::StepStarted {
                from,
                to,
                phase,
                active_agent,
                model,
            } => {
                self.needs_redraw = true;
                self.thread.messages.push(ChatMessage::basic(
                    MessageRole::OrchStep {
                        from,
                        to,
                        phase: phase.clone(),
                    },
                    String::new(),
                ));
                self.thread.messages.push(ChatMessage {
                    id: uuid::Uuid::new_v4().to_string(),
                    timestamp: Utc::now(),
                    role: MessageRole::Assistant(active_agent),
                    content: String::new(),
                    model: Some(model.clone()),
                    tokens_per_sec: None,
                    response_secs: None,
                    images: Vec::new(),
                    tool_call_id: None,
                    tool_status: None,
                    tool_category: None,
                    tool_target: None,
                    tool_diff: None,
                });
                self.agent.streaming_msg_idx = Some(self.thread.messages.len() - 1);
                self.agent.busy_label =
                    Some(format!("{}: {} ({model})...", phase, active_agent.label()));
                self.reset_turn_timing();
            }
            OrchEvent::Backend(agent, bev) => {
                self.apply_backend_event(agent, bev);
                self.needs_redraw = true;
            }
            OrchEvent::TasksUpdated(steps) => {
                self.tasks = steps;
                self.needs_redraw = true;
            }
            OrchEvent::AwaitPlanConfirm {
                delegated_task,
                responder,
            } => {
                self.push_system_message(format!(
                    "Задание для исполнителя:\n{}",
                    truncate_chars(&delegated_task, 500)
                ));
                self.modals.active_plan_confirm = Some(ActivePlanConfirmOverlay {
                    responder,
                    selected: 0,
                    typing_revision: false,
                    revision_buf: String::new(),
                });
                self.agent.busy_label = Some("Ожидается подтверждение плана...".into());
                if self.config.notify_on_prompt_overlay {
                    maybe_notify_user("Требуется подтверждение плана оркестратора");
                }
                self.needs_redraw = true;
            }
            OrchEvent::Finished => {
                let turn_secs = self
                    .agent
                    .turn_started_at
                    .map(|t| t.elapsed().as_secs())
                    .unwrap_or(0);
                self.agent.busy_label = None;
                self.agent.streaming_msg_idx = None;
                self.agent.cancel_tx = None;
                self.clear_turn_timing();
                let synced = self.thread.messages.len();
                self.thread.last_synced_agy_idx = synced;
                self.thread.last_synced_codex_idx = synced;
                if self.config.tasks_behavior == TasksPanelBehavior::AutoHideAfterTurn {
                    self.tasks.clear();
                }
                if self.config.notify_on_long_turn_secs > 0
                    && turn_secs >= self.config.notify_on_long_turn_secs
                {
                    maybe_notify_user(&format!("Оркестратор завершил ({turn_secs}с)"));
                }
                self.spawn_quota_refresh();
                self.spawn_agy_usage_fetch();
                self.spawn_save_thread();
                self.maybe_dispatch_queued_prompt();
                self.needs_redraw = true;
            }
            OrchEvent::Aborted(reason) => {
                self.push_system_message(format!("Оркестрация остановлена: {reason}"));
                self.agent.busy_label = None;
                self.agent.streaming_msg_idx = None;
                self.agent.cancel_tx = None;
                self.clear_turn_timing();
                self.spawn_save_thread();
                self.needs_redraw = true;
            }
        }
    }
}
