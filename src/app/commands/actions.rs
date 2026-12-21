use crate::actions::{action_availability, ActionId};
use crate::app::state::App;
use crate::config::DisplayMode;
use crate::store::save_thread_export;
use crate::types::ChatMode;

impl App {
    pub(in crate::app) fn set_display_mode(&mut self, mode: DisplayMode) {
        self.base_config.set_display_mode(mode);
        self.config.set_display_mode(mode);
        self.set_notice(format!("Интерфейс · {}", mode.label()));
        self.spawn_save_config_with_error("Ошибка сохранения режима");
    }
    pub(in crate::app) fn set_mode(&mut self, mode: ChatMode) {
        self.mode = mode;
        if self.base_config.remember_last_mode && self.base_config.last_used_mode != mode {
            self.base_config.last_used_mode = mode;
            self.config.last_used_mode = mode;
            self.spawn_save_config();
        }
    }

    pub(in crate::app) fn spawn_save_config(&self) {
        let cfg = self.base_config.clone();
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                let _ = tokio::task::spawn_blocking(move || cfg.save()).await;
            });
        }
    }

    pub(in crate::app) fn spawn_save_config_with_error(&mut self, err_prefix: &'static str) {
        let cfg = self.base_config.clone();
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let tx = self.tx.clone();
            rt.spawn(async move {
                match tokio::task::spawn_blocking(move || cfg.save()).await {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => {
                        let _ = tx.send(crate::app::state::AppEvent::SaveError(format!(
                            "{err_prefix}: {e}"
                        )));
                    }
                    Err(e) => {
                        let _ = tx.send(crate::app::state::AppEvent::SaveError(format!(
                            "{err_prefix}: {e}"
                        )));
                    }
                }
            });
        } else if let Err(e) = cfg.save() {
            self.set_notice(format!("{err_prefix}: {e}"));
        }
    }

    pub(in crate::app) fn request_clear_chat(&mut self) -> bool {
        let snap = self.action_context_snapshot();
        if let Some(reason) = action_availability(ActionId::ClearChat, &snap).disabled_reason() {
            self.set_notice(format!("Недоступно: {reason}"));
            return false;
        }
        self.modals.confirmation = Some(crate::ui::Confirmation::clear());
        true
    }

    pub(in crate::app) fn toggle_compact_ui(&mut self) {
        self.set_display_mode(self.base_config.display_mode().next());
    }

    pub(in crate::app) fn execute_action(&mut self, id: ActionId) -> bool {
        let snap = self.action_context_snapshot();
        if let Some(reason) = action_availability(id, &snap).disabled_reason() {
            self.set_notice(format!("Недоступно: {reason}"));
            return false;
        }
        self.record_recent_action(id);
        match id {
            ActionId::CommandPalette => self.open_command_palette(),
            ActionId::OpenChats => self.open_chat_list(),
            ActionId::OpenSearch => self.open_search(None),
            ActionId::ScrollToBottom => self.scroll_to_bottom(),
            ActionId::NewChat => self.new_chat(),
            ActionId::ClearChat => {
                self.request_clear_chat();
            }
            ActionId::ForkChat => self.handle_slash_command("/fork"),
            ActionId::ExportChat => match save_thread_export(&self.thread, None) {
                Ok(path) => {
                    let msg = format!("Диалог экспортирован в {}", path.display());
                    self.push_system_message(msg.clone());
                    self.set_notice(msg);
                }
                Err(e) => self.push_system_message(format!("Ошибка экспорта: {e}")),
            },
            ActionId::PasteClipboard => self.paste_from_clipboard(),
            ActionId::CopyLastReply => self.copy_last_reply_to_clipboard(),
            ActionId::ClearAttachments => {
                self.clear_pending_images();
                self.set_notice("Вложения очищены");
            }
            ActionId::OpenModels => self.open_model_picker(),
            ActionId::CycleChatMode => {
                self.set_bash_mode(false);
                let next = self.mode.next();
                self.set_mode(next);
                self.set_notice(format!("Режим: {}", next.label()));
            }
            ActionId::ModeGemini => {
                self.set_bash_mode(false);
                self.set_mode(ChatMode::Gemini);
                self.set_notice("Режим: Gemini (agy)");
            }
            ActionId::ModeGpt => {
                self.set_bash_mode(false);
                self.set_mode(ChatMode::Gpt);
                self.set_notice("Режим: GPT (codex)");
            }
            ActionId::ModeOrch => {
                self.set_bash_mode(false);
                self.set_mode(ChatMode::Orch);
                self.set_notice(format!("Режим: Orch ({})", self.orch_dir.label()));
            }
            ActionId::ToggleOrchDir => {
                self.orch_dir = self.orch_dir.toggle();
                self.set_notice(format!("Направление: {}", self.orch_dir.label()));
            }
            ActionId::CycleSafety => {
                self.safety = self.safety.next();
                self.set_notice(format!("Защита: {}", self.safety.label()));
            }
            ActionId::ToggleSendMode => self.toggle_busy_send_mode(),
            ActionId::OpenDiff => self.open_diff_modal(),
            ActionId::ToggleBash => {
                let next = !self.input.bash_mode;
                self.set_bash_mode(next);
                self.set_notice(if next {
                    "Режим BASH (!) — Enter выполнить, Esc / Backspace выйти"
                } else {
                    "Выход из режима BASH"
                });
            }
            ActionId::ToggleTasks => {
                self.tasks_expanded = !self.tasks_expanded;
                self.set_notice(if self.tasks_expanded {
                    "Панель шагов развёрнута"
                } else {
                    "Панель шагов свёрнута"
                });
            }
            ActionId::ToggleTools => {
                self.toggle_all_tool_groups();
            }
            ActionId::PrevToolGroup => {
                self.focus_tool_group_step(false);
            }
            ActionId::NextToolGroup => {
                self.focus_tool_group_step(true);
            }
            ActionId::OpenUsage => {
                self.spawn_quota_refresh();
                self.spawn_agy_usage_fetch();
                self.modals.usage_modal.scroll = 0;
                self.modals.usage_modal.open = true;
            }
            ActionId::OpenTheme => self.modals.theme_picker.open_with(&self.theme),
            ActionId::DisplayStandard => self.set_display_mode(DisplayMode::Standard),
            ActionId::DisplayMinimal => self.set_display_mode(DisplayMode::Minimal),
            ActionId::DisplayFocus => self.set_display_mode(DisplayMode::Focus),
            ActionId::ToggleCompactUi => self.toggle_compact_ui(),
            ActionId::OpenSettings => self.modals.settings_modal.open_with(&self.base_config),
            ActionId::OpenKeys => self.open_keys_modal(),
            ActionId::CancelOrStop => self.cancel_active(),
            ActionId::Quit => self.should_quit = true,
        }
        true
    }

    #[allow(dead_code)]
    pub(in crate::app) fn trigger_named_action(&mut self, action: &str) -> bool {
        let Some(id) = ActionId::from_config_key(action) else {
            return false;
        };
        self.execute_action(id)
    }

    pub(in crate::app) fn toggle_all_tool_groups(&mut self) {
        self.show_tool_details = !self.show_tool_details;
        self.expanded_tool_groups.clear();
        self.tool_groups_ui_rev = self.tool_groups_ui_rev.wrapping_add(1);
        self.set_notice(if self.show_tool_details {
            "Показаны все шаги инструментов"
        } else {
            "Шаги инструментов свёрнуты"
        });
    }

    pub(in crate::app) fn toggle_tool_group(&mut self, group_id: &str, pin_rel_y: Option<usize>) {
        let next = !self
            .expanded_tool_groups
            .get(group_id)
            .copied()
            .unwrap_or(self.show_tool_details);
        let rel_y = pin_rel_y.or_else(|| {
            let feed_y = self.viewport.feed_rect.y;
            self.viewport
                .tool_groups
                .iter()
                .find(|g| g.group_id == group_id)
                .map(|g| g.y.saturating_sub(feed_y) as usize)
        });
        if let Some(rel) = rel_y {
            self.scroll.pin_tool_group = Some((group_id.to_string(), rel));
        }
        self.expanded_tool_groups.insert(group_id.to_string(), next);
        self.tool_groups_ui_rev = self.tool_groups_ui_rev.wrapping_add(1);
        self.needs_redraw = true;
    }

    pub(in crate::app) fn clear_tool_group_ui_state(&mut self) {
        self.expanded_tool_groups.clear();
        self.focused_tool_group = None;
        self.scroll.pin_tool_group = None;
        self.tool_groups_ui_rev = self.tool_groups_ui_rev.wrapping_add(1);
    }

    pub(in crate::app) fn tool_group_ids_in_order(&self) -> Vec<(String, Option<usize>)> {
        if !self.viewport.all_tool_group_lines.is_empty() {
            return self
                .viewport
                .all_tool_group_lines
                .iter()
                .map(|(gid, line)| (gid.clone(), Some(*line)))
                .collect();
        }
        let msgs = &self.thread.messages;
        let mut out = Vec::new();
        let mut i = 0usize;
        while i < msgs.len() {
            if matches!(msgs[i].role, crate::types::MessageRole::Tool(_)) {
                let start = i;
                while i < msgs.len() && matches!(msgs[i].role, crate::types::MessageRole::Tool(_)) {
                    i += 1;
                }
                let has_real = msgs[start..i]
                    .iter()
                    .any(|m| m.tool_category != Some(crate::types::ToolCategory::Thought));
                if has_real {
                    out.push((msgs[start].id.clone(), None));
                }
            } else {
                i += 1;
            }
        }
        out
    }

    pub(in crate::app) fn focus_tool_group_step(&mut self, forward: bool) {
        let groups = self.tool_group_ids_in_order();
        if groups.is_empty() {
            self.set_notice("В этом чате нет групп инструментов");
            return;
        }
        let next_idx = match self
            .focused_tool_group
            .as_deref()
            .and_then(|cur| groups.iter().position(|(gid, _)| gid == cur))
        {
            Some(i) if forward => (i + 1) % groups.len(),
            Some(i) => (i + groups.len() - 1) % groups.len(),
            None if forward => 0,
            None => groups.len() - 1,
        };
        let (gid, maybe_line) = groups[next_idx].clone();
        self.focused_tool_group = Some(gid.clone());
        self.tool_groups_ui_rev = self.tool_groups_ui_rev.wrapping_add(1);
        if let Some(abs_line) = maybe_line {
            let visible_h = self.viewport.feed_rect.height.max(1) as usize;
            let top = self.scroll.anchor_top.unwrap_or(self.scroll.max);
            if abs_line < top || abs_line >= top.saturating_add(visible_h) {
                let target_rel = visible_h / 3;
                self.scroll.pin_tool_group = Some((gid, target_rel));
            }
        }
        self.needs_redraw = true;
    }
}
