use crate::app::state::{App, AppEvent};
use crate::backend::bash::{parse_plain_cd, run_bash_command, BashEvent};
use crate::complete::discover_local_skills;
use crate::types::{truncate_chars, ChatMessage, MessageRole};
use chrono::Utc;
use tokio::sync::{mpsc, watch};

impl App {
    pub(in crate::app) fn start_bash_command(&mut self, command: String) {
        if self.agent.busy_label.is_some() {
            self.set_notice("Дождитесь завершения или нажмите Esc");
            return;
        }

        let trimmed = command.trim();
        let is_simple_cd = !trimmed.contains("&&")
            && !trimmed.contains(';')
            && !trimmed.contains('|')
            && (trimmed == "cd" || trimmed.starts_with("cd ") || trimmed.starts_with("cd\t"));
        if is_simple_cd {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                self.agent.active_turn_id = self.agent.active_turn_id.wrapping_add(1);
                let turn_id = self.agent.active_turn_id;
                self.agent.busy_label = Some("$ cd...".into());
                self.reset_turn_timing();
                let cmd_clone = command.clone();
                let ws = self.thread.workspace.clone();
                let prev = self.prev_workspace.clone();
                let tx = self.tx.clone();
                handle.spawn(async move {
                    let res = tokio::task::spawn_blocking(move || {
                        parse_plain_cd(&cmd_clone, &ws, prev.as_deref())
                    })
                    .await
                    .ok()
                    .flatten();
                    let _ = tx.send(AppEvent::BashCdResult {
                        turn_id,
                        command,
                        result: res,
                    });
                });
                return;
            }
        }

        self.launch_bash_process(command);
    }

    pub(in crate::app) fn apply_bash_cd_result(
        &mut self,
        command: String,
        cd_res: Result<String, String>,
    ) {
        match cd_res {
            Ok(new_ws) => {
                if new_ws != self.thread.workspace {
                    self.prev_workspace = Some(self.thread.workspace.clone());
                }
                self.thread.workspace = new_ws.clone();
                self.reload_project_config(true);
                self.skills = discover_local_skills(&self.thread.workspace);
                self.thread.messages.push(ChatMessage::basic(
                    MessageRole::Bash {
                        command,
                        exit_code: Some(0),
                    },
                    format!("Рабочая папка: {new_ws}"),
                ));
            }
            Err(err) => {
                self.thread.messages.push(ChatMessage::basic(
                    MessageRole::Bash {
                        command,
                        exit_code: Some(1),
                    },
                    err,
                ));
            }
        }
        self.thread.updated_at = Utc::now();
        self.scroll_to_bottom();
        self.spawn_save_thread();
    }

    pub(in crate::app) fn launch_bash_process(&mut self, command: String) {
        if self.thread.messages.is_empty() || self.thread.title == "Новый чат" {
            self.thread.title = truncate_chars(&format!("! {command}"), 42);
        }

        self.thread.messages.push(ChatMessage::basic(
            MessageRole::Bash {
                command: command.clone(),
                exit_code: None,
            },
            String::new(),
        ));
        self.agent.streaming_msg_idx = Some(self.thread.messages.len() - 1);
        self.agent.busy_label = Some(format!("$ {}", truncate_chars(&command, 42)));
        self.reset_turn_timing();
        self.scroll_to_bottom();

        self.agent.active_turn_id = self.agent.active_turn_id.wrapping_add(1);
        let turn_id = self.agent.active_turn_id;
        self.agent.active_agent = None;
        self.agent.steer_tx = None;

        let (cancel_tx, cancel_rx) = watch::channel(false);
        self.agent.cancel_tx = Some(cancel_tx);

        let (btx, mut brx) = mpsc::unbounded_channel::<BashEvent>();
        let ws = self.thread.workspace.clone();
        let shell = self.config.bash_shell.clone();
        let runner_handle = tokio::spawn(run_bash_command(command, ws, shell, btx, cancel_rx));

        let app_tx = self.tx.clone();
        let forwarder_handle = tokio::spawn(async move {
            while let Some(ev) = brx.recv().await {
                let _ = app_tx.send(AppEvent::Bash(turn_id, ev));
            }
        });
        self.agent.set_active_tasks(runner_handle, forwarder_handle);
    }

    pub(in crate::app) fn set_bash_mode(&mut self, active: bool) {
        if self.input.bash_mode != active {
            self.invalidate_pending_paste();
            self.input.bash_mode = active;
            self.reset_history_nav();
        }
    }
}
