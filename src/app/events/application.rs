use crate::app::state::{App, AppEvent};
use crate::config::TasksPanelBehavior;
use crate::platform::maybe_notify_user;
use crate::quota::{apply_agy_quota, apply_disk_quota};
use crate::store::normalize_workspace_path;
use crate::types::{AgentKind, BackendEvent, MessageRole};

impl App {
    pub(in crate::app) fn handle_app_event(&mut self, ev: AppEvent) {
        match ev {
            AppEvent::ChatsLoaded(mut items) => {
                self.history.reconcile_chat_list(&mut items);
                self.viewport.hits.clear();
                self.modals.chat_list.menu = None;
                self.modals.chat_list.confirm_delete = false;
                self.modals.chat_list.renaming = false;
                self.modals.chat_list.items = items;
                self.modals.chat_list.reindex();
                self.modals.chat_list.loading = false;
                self.needs_redraw = true;
            }
            AppEvent::ContinueLatestLoaded(mut items) => {
                if self.user_interacted_before_continue {
                    return;
                }
                self.history.reconcile_chat_list(&mut items);
                let cur_ws = normalize_workspace_path(&self.thread.workspace);
                let in_ws = items
                    .iter()
                    .find(|e| e.workspaces.iter().any(|w| w == &cur_ws))
                    .cloned();
                if let Some(entry) = in_ws {
                    self.open_chat_entry(entry);
                } else if let Some(entry) = items.into_iter().next() {
                    self.open_chat_entry(entry);
                    self.set_notice(format!(
                        "Открыт последний чат (другая папка): {}",
                        self.thread.title
                    ));
                } else {
                    self.set_notice("Сохранённых чатов пока нет");
                }
                self.needs_redraw = true;
            }
            AppEvent::AgyModelsLoaded(models) => {
                if !models.is_empty() {
                    self.viewport.hits.clear();
                    self.modals.model_picker.agy_models = models;
                    self.modals.model_picker.sync_from_config(&self.config);
                    self.modals.model_picker.refilter();
                    self.needs_redraw = true;
                }
            }
            AppEvent::AgyUsageLoaded(snap) => {
                let before = self.quota.clone();
                apply_agy_quota(&mut self.quota, snap);
                if self.quota != before {
                    self.needs_redraw = true;
                }
            }
            AppEvent::QuotasLoaded(snapshot) => {
                let before = self.quota.clone();
                apply_disk_quota(&mut self.quota, *snapshot, chrono::Utc::now().timestamp());
                if self.quota != before {
                    self.needs_redraw = true;
                }
            }
            AppEvent::SaveError(msg) => {
                self.set_notice(crate::sanitize::redact_diagnostic(&msg));
                self.needs_redraw = true;
            }
            AppEvent::FilesCompleted { req_id, items } => {
                if req_id != self.input.completion_req_id {
                    return;
                }
                self.input.completion.items = items;
                self.input.completion.active = !self.input.completion.items.is_empty();
                if self.input.completion.selected >= self.input.completion.items.len() {
                    self.input.completion.selected = 0;
                }
                self.needs_redraw = true;
            }
            AppEvent::ClipboardPasted { ctx, payload } => {
                self.handle_clipboard_pasted(ctx, payload);
                self.needs_redraw = true;
            }
            AppEvent::DiffLoaded {
                req_id,
                entries,
                notice,
            } => {
                if req_id != self.modals.diff_req_id || !self.modals.diff_modal.open {
                    return;
                }
                self.modals.diff_modal.open_with(entries);
                if let Some(msg) = notice {
                    self.set_notice(msg);
                }
                self.needs_redraw = true;
            }
            AppEvent::BashCdResult {
                turn_id,
                command,
                result,
            } => {
                if !self.agent.is_current_turn(turn_id) {
                    return;
                }
                self.agent.busy_label = None;
                self.clear_turn_timing();
                match result {
                    Some(res) => {
                        self.apply_bash_cd_result(command, res);
                        self.maybe_dispatch_queued_prompt();
                    }
                    None => self.launch_bash_process(command),
                }
                self.needs_redraw = true;
            }

            AppEvent::SingleBackend(id, agent, event) => self.single_event(id, agent, event),
            AppEvent::Orch(id, event) => self.orch_event(id, event),
            AppEvent::Bash(id, event) => self.bash_event(id, event),
        }
    }

    fn single_event(&mut self, turn_id: u64, agent: AgentKind, bev: BackendEvent) {
        if !self.agent.is_current_turn(turn_id) {
            return;
        }
        if let BackendEvent::SteerFallback(steer) = bev {
            self.agent.cancel_tx = None;
            self.agent.steer_tx = None;
            self.agent.active_agent = None;
            if let Some(idx) = self.agent.streaming_msg_idx {
                let is_empty_tail = idx + 1 == self.thread.messages.len()
                    && self.thread.messages.get(idx).is_some_and(|m| {
                        matches!(m.role, MessageRole::Assistant(_)) && m.content.trim().is_empty()
                    });
                if is_empty_tail {
                    self.thread.messages.pop();
                }
            }
            self.start_single_agent(agent, steer.prompt, steer.images);
            self.set_notice(format!(
                "{}: перезапуск хода для немедленной отправки",
                agent.label()
            ));
            self.needs_redraw = true;
            return;
        }
        let succeeded = matches!(bev, BackendEvent::Done { .. });
        let finished = self.apply_backend_event(agent, bev);
        if finished {
            let turn_secs = self.agent.metrics.elapsed_secs_u64().unwrap_or(0);
            self.agent.busy_label = None;
            self.clear_active_turn_tracking();
            self.agent.cancel_tx = None;
            self.agent.steer_tx = None;
            self.agent.active_agent = None;
            self.clear_turn_timing();
            if succeeded {
                let synced = self.thread.messages.len();
                match agent {
                    AgentKind::Gemini => {
                        self.thread.last_synced_agy_idx = synced;
                        if self.quota.agy_status == "LIMIT" {
                            self.quota.agy_status.clear();
                        }
                    }
                    AgentKind::Gpt => self.thread.last_synced_codex_idx = synced,
                }
            }
            if self.config.tasks_behavior == TasksPanelBehavior::AutoHideAfterTurn {
                self.tasks.clear();
            }
            if self.config.notify_on_long_turn_secs > 0
                && turn_secs >= self.config.notify_on_long_turn_secs
            {
                let dur = crate::format::format_duration_secs(turn_secs);
                maybe_notify_user(&format!("{}: ответ завершён ({dur})", agent.label()));
            }
            self.spawn_quota_refresh();
            if agent == AgentKind::Gemini {
                self.spawn_agy_usage_fetch();
            }
            self.spawn_save_thread();
            if succeeded && self.modals.active_question.is_none() {
                self.maybe_dispatch_queued_prompt();
            }
        }
        self.needs_redraw = true;
    }
}
