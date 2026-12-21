use crate::app::state::App;
use crate::config::sync_agy_orchestrator_settings;
use crate::types::AgentKind;
use crate::ui::model_picker::{compact_agy_role_short, AgyModelSelection};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

impl App {
    pub(in crate::app) fn handle_model_picker_key(&mut self, key: KeyEvent) {
        let is_press = key.kind == KeyEventKind::Press;
        match key.code {
            KeyCode::Esc if is_press => self.modals.model_picker.open = false,
            KeyCode::Tab | KeyCode::BackTab if is_press => {
                let s = &mut self.modals.model_picker;
                if s.is_agy_orchestrator_selected() && !s.filtered().is_empty() {
                    if key.code == KeyCode::BackTab || key.modifiers.contains(KeyModifiers::SHIFT) {
                        s.orch_prev_field()
                    } else {
                        s.orch_next_field()
                    }
                } else {
                    s.switch(s.active_tab.other());
                }
            }
            KeyCode::Char('1' | '2')
                if is_press
                    && (self.modals.model_picker.query.is_empty()
                        || key.modifiers.contains(KeyModifiers::ALT)) =>
            {
                self.modals
                    .model_picker
                    .switch(if key.code == KeyCode::Char('1') {
                        AgentKind::Gemini
                    } else {
                        AgentKind::Gpt
                    });
            }
            KeyCode::Char('u' | 'г') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.modals.model_picker.query.clear()
            }
            KeyCode::Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                let s = &mut self.modals.model_picker;
                s.query.push(c);
                s.refilter();
            }
            KeyCode::Backspace => {
                self.modals.model_picker.query.pop();
                self.modals.model_picker.refilter();
            }
            KeyCode::Up => self.modals.model_picker.navigate(false),
            KeyCode::Down => self.modals.model_picker.navigate(true),
            KeyCode::Enter | KeyCode::Left | KeyCode::Right
                if self.modals.model_picker.filtered().is_empty() => {}
            KeyCode::Left => {
                if self.modals.model_picker.is_agy_orchestrator_selected() {
                    self.modals.model_picker.cycle_focused_orchestrator(false);
                } else {
                    self.modals.model_picker.cycle_effort(false);
                }
            }
            KeyCode::Right => {
                if self.modals.model_picker.is_agy_orchestrator_selected() {
                    self.modals.model_picker.cycle_focused_orchestrator(true);
                } else {
                    self.modals.model_picker.cycle_effort(true);
                }
            }
            KeyCode::Enter if is_press => {
                if self.modals.model_picker.is_agy_orchestrator_selected() {
                    if let Some((pb, pe, eb, ee)) =
                        self.modals.model_picker.selected_agy_orchestrator()
                    {
                        self.base_config.agy_orch_planner_model = pb.clone();
                        self.base_config.agy_orch_planner_effort = pe.clone();
                        self.base_config.agy_orch_executor_model = eb.clone();
                        self.base_config.agy_orch_executor_effort = ee.clone();
                        self.config.agy_orch_planner_model = pb;
                        self.config.agy_orch_planner_effort = pe;
                        self.config.agy_orch_executor_model = eb;
                        self.config.agy_orch_executor_effort = ee;
                    }
                }
                let mut notice = "Модель сохранена".to_string();
                if self.modals.model_picker.active_tab == AgentKind::Gemini {
                    if let Some(sel) = self.modals.model_picker.selected_agy_selection() {
                        match sel {
                            AgyModelSelection::Single { model_id, effort } => {
                                self.base_config.agy_model = model_id.clone();
                                self.base_config.agy_effort = effort.clone();
                                self.config.agy_model = model_id;
                                self.config.agy_effort = effort;
                            }
                            AgyModelSelection::Orchestrator {
                                acp_model_id,
                                planner_base,
                                planner_effort,
                                executor_base,
                                executor_effort,
                            } => {
                                self.base_config.agy_model = acp_model_id.clone();
                                self.base_config.agy_effort.clear();
                                self.config.agy_model = acp_model_id;
                                self.config.agy_effort.clear();
                                let (p_id, e_id) = self.config.agy_orchestrator_role_ids();
                                sync_agy_orchestrator_settings(&p_id, &e_id);
                                notice = format!(
                                    "Orchestrator: {} → {}",
                                    compact_agy_role_short(&planner_base, &planner_effort),
                                    compact_agy_role_short(&executor_base, &executor_effort),
                                );
                            }
                        }
                    }
                } else if let Some((m, e)) = self.modals.model_picker.selected_pair(AgentKind::Gpt)
                {
                    self.base_config.codex_model = m.clone();
                    self.base_config.codex_effort = e.clone();
                    self.config.codex_model = m;
                    self.config.codex_effort = e;
                }
                #[cfg(not(test))]
                if let Err(e) = self.base_config.save() {
                    notice = format!("Модели применены, но ошибка сохранения: {e}");
                }
                self.modals.model_picker.open = false;
                self.set_notice(notice);
            }
            _ => {}
        }
    }

    pub(in crate::app) fn handle_usage_modal_key(&mut self, key: KeyEvent) {
        let is_press = key.kind == KeyEventKind::Press;
        match key.code {
            KeyCode::Esc | KeyCode::Enter if is_press => self.modals.usage_modal.open = false,
            KeyCode::Up => {
                self.modals.usage_modal.scroll = self.modals.usage_modal.scroll.saturating_sub(1)
            }
            KeyCode::Down => {
                self.modals.usage_modal.scroll = self.modals.usage_modal.scroll.saturating_add(1)
            }
            KeyCode::PageUp => {
                self.modals.usage_modal.scroll = self.modals.usage_modal.scroll.saturating_sub(5)
            }
            KeyCode::PageDown => {
                self.modals.usage_modal.scroll = self.modals.usage_modal.scroll.saturating_add(5)
            }
            KeyCode::Char(c) if is_press => {
                let lc = c.to_lowercase().next().unwrap_or(c);
                match lc {
                    'r' | 'к' => {
                        self.spawn_quota_refresh();
                        self.spawn_agy_usage_fetch();
                    }
                    'q' | 'й' => self.modals.usage_modal.open = false,
                    _ => {}
                }
            }
            _ => {}
        }
    }

    pub(in crate::app) fn open_model_picker(&mut self) {
        self.modals.model_picker.sync_from_config(&self.config);
        let agent = match self.mode {
            crate::types::ChatMode::Gemini => AgentKind::Gemini,
            crate::types::ChatMode::Gpt => AgentKind::Gpt,
            crate::types::ChatMode::Orch => self.orch_dir.planner(),
        };
        self.modals.model_picker.switch(agent);
        self.modals.model_picker.open = true;
    }
}
