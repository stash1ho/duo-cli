use crate::app::state::App;
use crate::complete::discover_local_skills;
use crate::config::{NewChatModePolicy, TasksPanelBehavior};
use crate::store::{load_native_agy_messages, load_native_codex_messages, sync_thread_with_native};
use crate::types::{truncate_chars, ChatListEntry, ChatMessage, ChatMode, DuoThread, MessageRole};

impl App {
    pub(in crate::app) fn resume_by_id(&mut self, id: &str) {
        self.clear_pending_images();
        let mode_override = self.explicit_mode.take();
        if let Some(mut t) = self.history.load_duo_thread(id) {
            let synced = sync_thread_with_native(&mut t);
            if let Some(m) = mode_override {
                self.mode = m;
            } else if t.agy_session_id.is_some() && t.codex_session_id.is_none() {
                self.mode = ChatMode::Gemini;
            } else if t.codex_session_id.is_some() && t.agy_session_id.is_none() {
                self.mode = ChatMode::Gpt;
            }
            self.thread.replace(t);
            self.clear_tool_group_ui_state();
            self.skills = discover_local_skills(&self.thread.workspace);
            self.sync_history_from_thread();
            if synced {
                self.spawn_save_thread();
            }
            self.set_notice(format!("Открыт чат {}", self.thread.title));
            return;
        }
        let agy_msgs = load_native_agy_messages(id);
        if !agy_msgs.is_empty() {
            let mut t = DuoThread::new(self.thread.workspace.clone());
            t.title = format!("AGY {}", truncate_chars(id, 12));
            t.agy_session_id = Some(id.to_string());
            t.last_synced_agy_idx = agy_msgs.len();
            t.messages = agy_msgs;
            self.thread.replace(t);
            self.clear_tool_group_ui_state();
            self.skills = discover_local_skills(&self.thread.workspace);
            self.mode = mode_override.unwrap_or(ChatMode::Gemini);
            self.sync_history_from_thread();
            return;
        }
        let codex_msgs = load_native_codex_messages(id);
        if !codex_msgs.is_empty() {
            let mut t = DuoThread::new(self.thread.workspace.clone());
            t.title = format!("Codex {}", truncate_chars(id, 12));
            t.codex_session_id = Some(id.to_string());
            t.last_synced_codex_idx = codex_msgs.len();
            t.messages = codex_msgs;
            self.thread.replace(t);
            self.clear_tool_group_ui_state();
            self.skills = discover_local_skills(&self.thread.workspace);
            self.mode = mode_override.unwrap_or(ChatMode::Gpt);
            self.sync_history_from_thread();
        }
    }

    pub(in crate::app) fn open_chat_entry(&mut self, entry: ChatListEntry) {
        if self.agent.busy_label.is_some() {
            self.cancel_active();
        }
        self.spawn_save_thread();
        self.modals.clear_overlays();
        self.clear_pending_images();
        self.set_bash_mode(false);
        self.viewport.clear_cache();
        let mode_override = self.explicit_mode.take();

        if let Some(ref did) = entry.duo_thread_id {
            if let Some(mut t) = self.history.load_duo_thread(did) {
                let synced = sync_thread_with_native(&mut t);
                if let Some(m) = mode_override {
                    self.mode = m;
                } else if t.agy_session_id.is_some() && t.codex_session_id.is_none() {
                    self.mode = ChatMode::Gemini;
                } else if t.codex_session_id.is_some() && t.agy_session_id.is_none() {
                    self.mode = ChatMode::Gpt;
                }
                self.thread.replace(t);
                self.clear_tool_group_ui_state();
                self.reload_project_config(false);
                self.skills = discover_local_skills(&self.thread.workspace);
                self.tasks.clear();
                self.clear_pending_images();
                self.agent.queued_prompts.clear();
                self.selection.mouse = None;
                self.close_search();
                self.scroll_to_bottom();
                self.sync_history_from_thread();
                if synced {
                    self.spawn_save_thread();
                }
                self.set_notice(format!("Чат: {}", self.thread.title));
                return;
            }
        }

        let ws = entry
            .workspaces
            .iter()
            .find(|w| std::path::Path::new(w).is_dir())
            .cloned()
            .unwrap_or_else(|| self.thread.workspace.clone());
        let mut t = DuoThread::new(ws);
        t.title = entry.title;
        if let Some(aid) = entry.agy_id {
            let msgs = load_native_agy_messages(&aid);
            t.agy_session_id = Some(aid);
            t.last_synced_agy_idx = msgs.len();
            t.messages = msgs;
            self.mode = mode_override.unwrap_or(ChatMode::Gemini);
        } else if let Some(cid) = entry.codex_id {
            let msgs = load_native_codex_messages(&cid);
            t.codex_session_id = Some(cid);
            t.last_synced_codex_idx = msgs.len();
            t.messages = msgs;
            self.mode = mode_override.unwrap_or(ChatMode::Gpt);
        }
        self.thread.replace(t);
        self.clear_tool_group_ui_state();
        self.reload_project_config(false);
        self.skills = discover_local_skills(&self.thread.workspace);
        self.tasks.clear();
        self.agent.queued_prompts.clear();
        self.selection.mouse = None;
        self.close_search();
        self.scroll_to_bottom();
        self.sync_history_from_thread();
        self.spawn_save_thread();
        self.set_notice(format!("Чат: {}", self.thread.title));
    }

    pub(in crate::app) fn new_chat(&mut self) {
        self.reset_to_new_chat(true);
    }

    pub(in crate::app) fn reset_to_new_chat(&mut self, save_current: bool) {
        self.user_interacted_before_continue = true;
        if self.agent.busy_label.is_some() {
            self.cancel_active();
        }
        if save_current {
            self.spawn_save_thread();
        }
        self.thread
            .replace(DuoThread::new(self.thread.workspace.clone()));
        self.clear_tool_group_ui_state();
        self.set_bash_mode(false);
        self.modals.clear_overlays();
        self.clear_pending_images();
        self.agent.queued_prompts.clear();
        self.tasks.clear();
        match self.config.new_chat_mode {
            NewChatModePolicy::UseDefault => {
                let target_mode = self.config.resolved_startup_mode();
                self.set_mode(target_mode);
                self.orch_dir = self.config.default_orch_direction;
            }
            NewChatModePolicy::KeepCurrent => {}
            NewChatModePolicy::Gemini => self.set_mode(ChatMode::Gemini),
            NewChatModePolicy::Gpt => self.set_mode(ChatMode::Gpt),
            NewChatModePolicy::Orch => self.set_mode(ChatMode::Orch),
        }
        if self.config.reset_safety_on_new_chat {
            self.safety = self.config.default_safety_mode;
        }
        self.tasks_expanded = self.config.tasks_behavior == TasksPanelBehavior::Expanded;
        self.selection.mouse = None;
        self.selection.input_anchor = None;
        self.close_search();
        self.viewport.clear_cache();
        self.scroll_to_bottom();
        self.sync_history_from_thread();
        self.set_notice("Создан новый чат");
    }

    pub(in crate::app) fn sync_history_from_thread(&mut self) {
        self.input.prompt_history = self.input.global_prompt_history.clone();
        self.input.bash_history = self.input.global_bash_history.clone();

        for msg in &self.thread.messages {
            match &msg.role {
                MessageRole::User => {
                    let txt = msg.content.trim();
                    if !txt.is_empty() {
                        self.input.prompt_history.retain(|x| x != txt);
                        Self::push_history_entry(&mut self.input.prompt_history, txt);
                    }
                }
                MessageRole::Bash { command, .. } => {
                    let cmd = command.trim();
                    if !cmd.is_empty() {
                        self.input.bash_history.retain(|x| x != cmd);
                        Self::push_history_entry(&mut self.input.bash_history, cmd);
                    }
                }
                _ => {}
            }
        }
        self.input.history_idx = None;
        self.input.history_draft = None;
    }

    pub(in crate::app) fn push_system_message(&mut self, text: String) {
        self.thread
            .messages
            .push(ChatMessage::basic(MessageRole::System, text));
    }
}
