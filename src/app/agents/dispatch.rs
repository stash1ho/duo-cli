use crate::app::input::attachments::extract_at_images;
use crate::app::state::{App, AppEvent, QueuedPrompt};
use crate::backend::{build_prompt_with_handoff_opts, run_agent_turn, RunOptions};
use crate::config::BusySendMode;
use crate::orchestrator::{run_orchestration, OrchEvent, OrchRequest};
use crate::store::is_agy_orchestrator_model;
use crate::types::{
    truncate_chars, AgentKind, BackendEvent, ChatMessage, ChatMode, MessageRole, SteerMessage,
};
use chrono::Utc;
use tokio::sync::{mpsc, watch};

impl App {
    pub(in crate::app) fn submit_input(&mut self) {
        self.user_interacted_before_continue = true;
        let text = self.take_input_text();
        let trimmed = text.trim();

        if self.input.bash_mode {
            if trimmed.is_empty() {
                return;
            }
            if trimmed == "exit" {
                self.set_bash_mode(false);
                self.set_notice("Выход из режима BASH");
                return;
            }
            self.record_history(true, trimmed);
            if self.agent.busy_label.is_some() {
                if self.config.busy_send_mode == BusySendMode::SendImmediately {
                    self.cancel_active();
                    self.start_bash_command(trimmed.to_string());
                } else {
                    self.agent.queued_prompts.push_back(QueuedPrompt {
                        text: trimmed.to_string(),
                        images: Vec::new(),
                        bash: true,
                    });
                    self.set_notice(format!(
                        "Команда bash в очереди ({}) — выполнится после ответа (/send-mode immediate)",
                        self.agent.queued_prompts.len()
                    ));
                }
            } else {
                self.start_bash_command(trimmed.to_string());
            }
            return;
        }

        if let Some(after_bang) = trimmed.strip_prefix('!') {
            let cmd = after_bang.trim();
            if cmd.is_empty() {
                self.set_bash_mode(true);
                self.set_notice("Режим BASH (!) — Enter выполнить, Esc / Backspace выйти");
            } else {
                self.record_history(true, cmd);
                self.record_history(false, trimmed);
                if self.agent.busy_label.is_some() {
                    if self.config.busy_send_mode == BusySendMode::SendImmediately {
                        self.cancel_active();
                        self.start_bash_command(cmd.to_string());
                    } else {
                        self.agent.queued_prompts.push_back(QueuedPrompt {
                            text: cmd.to_string(),
                            images: Vec::new(),
                            bash: true,
                        });
                        self.set_notice(format!(
                            "Команда bash в очереди ({}) — выполнится после ответа (/send-mode immediate)",
                            self.agent.queued_prompts.len()
                        ));
                    }
                } else {
                    self.start_bash_command(cmd.to_string());
                }
            }
            return;
        }

        if trimmed.is_empty() && self.input.pending_images.is_empty() {
            return;
        }

        if !trimmed.is_empty() {
            self.record_history(false, trimmed);
        }

        if trimmed.starts_with('/') && !self.is_skill_invocation(trimmed) {
            self.handle_slash_command(trimmed);
            return;
        }

        self.invalidate_pending_paste();
        let mut attached_images = std::mem::take(&mut self.input.pending_images);
        for img in &attached_images {
            self.input.draft_attachments.remove(img);
        }
        for extra in extract_at_images(trimmed, &self.thread.workspace) {
            if !attached_images.contains(&extra) {
                attached_images.push(extra);
            }
        }

        let prompt_text = if trimmed.is_empty() {
            "Посмотри приложенное изображение.".to_string()
        } else {
            trimmed.to_string()
        };

        if self.agent.busy_label.is_some() {
            if self.config.busy_send_mode == BusySendMode::SendImmediately {
                self.send_immediately_while_busy(prompt_text, attached_images);
            } else {
                self.agent.queued_prompts.push_back(QueuedPrompt {
                    text: prompt_text,
                    images: attached_images,
                    bash: false,
                });
                self.set_notice(format!(
                    "Запрос в очереди ({}) — отправится после ответа (/send-mode immediate)",
                    self.agent.queued_prompts.len()
                ));
            }
            return;
        }

        self.dispatch_user_prompt(prompt_text, attached_images);
    }

    pub(super) fn dispatch_user_prompt(
        &mut self,
        prompt_text: String,
        attached_images: Vec<String>,
    ) {
        if self.thread.messages.is_empty() || self.thread.title == "Новый чат" {
            self.thread.title = truncate_chars(&prompt_text, 42);
        }

        self.thread.messages.push(ChatMessage {
            id: uuid::Uuid::new_v4().to_string(),
            timestamp: Utc::now(),
            role: MessageRole::User,
            content: prompt_text.clone(),
            model: None,
            tokens_per_sec: None,
            response_secs: None,
            images: attached_images.clone(),
            tool_call_id: None,
            tool_status: None,
            tool_category: None,
            tool_target: None,
            tool_diff: None,
        });
        self.thread.updated_at = Utc::now();
        self.scroll_to_bottom();

        match self.mode {
            ChatMode::Gemini => {
                self.start_single_agent(AgentKind::Gemini, prompt_text, attached_images)
            }
            ChatMode::Gpt => self.start_single_agent(AgentKind::Gpt, prompt_text, attached_images),
            ChatMode::Orch => self.start_orchestration(prompt_text, attached_images),
        }
    }

    pub(in crate::app) fn start_single_agent(
        &mut self,
        agent: AgentKind,
        user_prompt: String,
        images: Vec<String>,
    ) {
        let (full_prompt, _) = build_prompt_with_handoff_opts(
            &self.thread,
            agent,
            &user_prompt,
            self.config.handoff_enabled,
            self.config.handoff_max_messages,
        );

        let (bin_path, model, effort, session_id) = match agent {
            AgentKind::Gemini => (
                self.config.agy_bin.clone(),
                self.config.agy_model.clone(),
                self.config.agy_effort.clone(),
                self.thread.agy_session_id.clone(),
            ),
            AgentKind::Gpt => (
                self.config.codex_bin.clone(),
                self.config.codex_model.clone(),
                self.config.codex_effort.clone(),
                self.thread.codex_session_id.clone(),
            ),
        };

        self.thread.messages.push(ChatMessage {
            id: uuid::Uuid::new_v4().to_string(),
            timestamp: Utc::now(),
            role: MessageRole::Assistant(agent),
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
        self.agent.busy_label = Some(format!("{} ({model}) думает...", agent.label()));
        self.reset_turn_timing();

        self.agent.active_turn_id = self.agent.active_turn_id.wrapping_add(1);
        let turn_id = self.agent.active_turn_id;
        self.agent.active_agent = Some(agent);

        let (cancel_tx, cancel_rx) = watch::channel(false);
        self.agent.cancel_tx = Some(cancel_tx);
        let (steer_tx, steer_rx) = mpsc::unbounded_channel::<SteerMessage>();
        self.agent.steer_tx = Some(steer_tx);

        let agy_orch_planner = if agent == AgentKind::Gemini && is_agy_orchestrator_model(&model) {
            let (p, e) = self.config.agy_orchestrator_role_ids();
            crate::config::sync_agy_orchestrator_settings(&p, &e);
            Some(p)
        } else {
            None
        };

        let (btx, mut brx) = mpsc::unbounded_channel::<BackendEvent>();
        let opts = RunOptions {
            bin_path,
            workspace: self.thread.workspace.clone(),
            model,
            effort,
            safety: self.safety,
            session_id,
            prompt: full_prompt,
            images,
            agy_orch_planner,
        };
        let runner_handle = tokio::spawn(run_agent_turn(agent, opts, btx, cancel_rx, steer_rx));

        let app_tx = self.tx.clone();
        let forwarder_handle = tokio::spawn(async move {
            while let Some(ev) = brx.recv().await {
                let _ = app_tx.send(AppEvent::SingleBackend(turn_id, agent, ev));
            }
        });
        self.agent.set_active_tasks(runner_handle, forwarder_handle);
    }

    fn start_orchestration(&mut self, user_task: String, images: Vec<String>) {
        let planner = self.orch_dir.planner();
        let (handoff_context, _) = build_prompt_with_handoff_opts(
            &self.thread,
            planner,
            "",
            self.config.handoff_enabled,
            self.config.handoff_max_messages,
        );

        self.agent.busy_label = Some(format!(
            "Оркестратор ({}) готовит план...",
            self.orch_dir.label()
        ));
        self.agent.streaming_msg_idx = None;
        self.reset_turn_timing();

        self.agent.active_turn_id = self.agent.active_turn_id.wrapping_add(1);
        let turn_id = self.agent.active_turn_id;
        self.agent.active_agent = None;
        self.agent.steer_tx = None;

        let (cancel_tx, cancel_rx) = watch::channel(false);
        self.agent.cancel_tx = Some(cancel_tx);

        let (otx, mut orx) = mpsc::unbounded_channel::<OrchEvent>();
        let req = OrchRequest {
            user_task,
            direction: self.orch_dir,
            safety: self.safety,
            workspace: self.thread.workspace.clone(),
            config: self.config.clone(),
            agy_session_id: self.thread.agy_session_id.clone(),
            codex_session_id: self.thread.codex_session_id.clone(),
            handoff_context,
            images,
        };
        let runner_handle = tokio::spawn(run_orchestration(req, otx, cancel_rx));

        let app_tx = self.tx.clone();
        let forwarder_handle = tokio::spawn(async move {
            while let Some(ev) = orx.recv().await {
                let _ = app_tx.send(AppEvent::Orch(turn_id, ev));
            }
        });
        self.agent.set_active_tasks(runner_handle, forwarder_handle);
    }
}
