use crate::app::state::{ActivePlanConfirmOverlay, App};
use crate::config::TasksPanelBehavior;
use crate::orchestrator::OrchEvent;
use crate::platform::maybe_notify_user;
use crate::types::{truncate_chars, ChatMessage, MessageRole};

impl App {
    pub(super) fn orch_event(&mut self, turn_id: u64, oev: OrchEvent) {
        if !self.agent.is_current_turn(turn_id) {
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
                self.begin_agent_turn(active_agent, model.clone());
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
                let turn_secs = self.agent.metrics.elapsed_secs_u64().unwrap_or(0);
                self.agent.busy_label = None;
                self.clear_active_turn_tracking();
                self.agent.cancel_tx = None;
                self.agent.active_agent = None;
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
                    let dur = crate::format::format_duration_secs(turn_secs);
                    maybe_notify_user(&format!("Оркестратор завершил ({dur})"));
                }
                self.spawn_quota_refresh();
                self.spawn_agy_usage_fetch();
                self.spawn_save_thread();
                self.maybe_dispatch_queued_prompt();
                self.needs_redraw = true;
            }
            OrchEvent::Aborted(reason) => {
                self.mark_running_tools_cancelled();
                let safe_reason = crate::sanitize::redact_diagnostic(&reason);
                self.push_system_message(format!("Оркестрация остановлена: {safe_reason}"));
                self.agent.busy_label = None;
                self.clear_active_turn_tracking();
                self.agent.cancel_tx = None;
                self.agent.active_agent = None;
                self.clear_turn_timing();
                self.spawn_save_thread();
                self.needs_redraw = true;
            }
        }
    }
}
