use crate::config::AppConfig;
use crate::types::ChatMode;
mod render;
pub use render::render_settings_modal;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    Startup,
    Orchestrator,
    Interface,
    System,
    Controls,
    Privacy,
}
impl SettingsTab {
    pub const ALL: [Self; 6] = [
        Self::Startup,
        Self::Orchestrator,
        Self::Interface,
        Self::System,
        Self::Controls,
        Self::Privacy,
    ];
    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|&t| t == self)
            .unwrap_or_default()
    }
    pub fn next(self) -> Self {
        Self::ALL[(self.index() + 1) % Self::ALL.len()]
    }
    pub fn prev(self) -> Self {
        Self::ALL[(self.index() + Self::ALL.len() - 1) % Self::ALL.len()]
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Startup => "Основные",
            Self::Orchestrator => "Оркестрация",
            Self::Interface => "Интерфейс",
            Self::System => "Система",
            Self::Controls => "Управление",
            Self::Privacy => "Приватность",
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsAction {
    OpenModelPicker,
    OpenThemePicker,
    EditText,
    OpenKeys,
}

#[derive(Debug, Default)]
pub struct SettingsModalState {
    pub binaries: [bool; 2],
    pub open: bool,
    pub active_tab: SettingsTab,
    pub selected: usize,
    pub original: Option<AppConfig>,
    pub editing_text: bool,
    pub text_buf: String,
}

impl SettingsModalState {
    pub fn refresh_binaries(&mut self, cfg: &AppConfig) {
        self.binaries = [
            AppConfig::binary_exists(&cfg.agy_bin),
            AppConfig::binary_exists(&cfg.codex_bin),
        ];
    }

    pub fn open_with(&mut self, current: &AppConfig) {
        self.open = true;
        self.refresh_binaries(current);
        self.active_tab = SettingsTab::Startup;
        self.selected = 0;
        self.original = Some(current.clone());
        self.editing_text = false;
        self.text_buf.clear();
    }

    pub fn item_count(tab: SettingsTab) -> usize {
        match tab {
            SettingsTab::Startup => 8,
            SettingsTab::Orchestrator => 5,
            SettingsTab::Interface => 8,
            SettingsTab::Controls => 3,
            SettingsTab::Privacy => 3,
            SettingsTab::System => 6,
        }
    }

    pub fn set_tab(&mut self, tab: SettingsTab) {
        self.active_tab = tab;
        self.selected = 0;
        self.editing_text = false;
        self.text_buf.clear();
        let len = Self::item_count(tab);
        if self.selected >= len {
            self.selected = len.saturating_sub(1);
        }
    }

    pub fn move_up(&mut self) {
        let len = Self::item_count(self.active_tab);
        if len > 0 {
            self.selected = if self.selected == 0 {
                len - 1
            } else {
                self.selected - 1
            };
        }
    }

    pub fn move_down(&mut self) {
        let len = Self::item_count(self.active_tab);
        if len > 0 {
            self.selected = (self.selected + 1) % len;
        }
    }

    pub fn selected_action(&self) -> Option<SettingsAction> {
        match (self.active_tab, self.selected) {
            (SettingsTab::Orchestrator, 4) => Some(SettingsAction::OpenModelPicker),
            (SettingsTab::Interface, 7) => Some(SettingsAction::OpenThemePicker),
            (SettingsTab::Controls, 2) => Some(SettingsAction::OpenKeys),
            (SettingsTab::System, 0 | 1 | 5) => Some(SettingsAction::EditText),
            _ => None,
        }
    }

    pub fn current_text_value(&self, cfg: &AppConfig) -> Option<String> {
        match (self.active_tab, self.selected) {
            (SettingsTab::System, 0) => Some(cfg.agy_bin.clone()),
            (SettingsTab::System, 1) => Some(cfg.codex_bin.clone()),
            (SettingsTab::System, 5) => Some(cfg.bash_shell.clone()),
            _ => None,
        }
    }

    pub fn start_text_edit(&mut self, cfg: &AppConfig) -> bool {
        if let Some(val) = self.current_text_value(cfg) {
            self.editing_text = true;
            self.text_buf = val;
            true
        } else {
            false
        }
    }

    pub fn apply_text_edit(&mut self, cfg: &mut AppConfig) -> bool {
        if !self.editing_text {
            return false;
        }
        let val = self.text_buf.trim().to_string();
        if val.is_empty() {
            return false;
        }
        match (self.active_tab, self.selected) {
            (SettingsTab::System, 0) => cfg.agy_bin = val,
            (SettingsTab::System, 1) => cfg.codex_bin = val,
            (SettingsTab::System, 5) => cfg.bash_shell = val,
            _ => return false,
        }
        self.refresh_binaries(cfg);
        self.editing_text = false;
        self.text_buf.clear();
        true
    }

    pub fn cycle_selected(&self, cfg: &mut AppConfig, forward: bool) {
        match self.active_tab {
            SettingsTab::Startup => match self.selected {
                0 => cfg.startup_action = cfg.startup_action.cycle(forward),
                1 => cycle_startup_mode(cfg, forward),
                2 => cfg.new_chat_mode = cfg.new_chat_mode.cycle(forward),
                3 => {
                    cfg.default_safety_mode = if forward {
                        cfg.default_safety_mode.next()
                    } else {
                        cfg.default_safety_mode.next().next()
                    };
                }

                4 => cfg.default_orch_direction = cfg.default_orch_direction.toggle(),
                5 => cfg.default_chat_scope = cfg.default_chat_scope.toggle(),
                6 => {
                    cfg.default_chat_filter = if forward {
                        cfg.default_chat_filter.next()
                    } else {
                        cfg.default_chat_filter.prev()
                    };
                }

                7 => cfg.busy_send_mode = cfg.busy_send_mode.toggle(),
                _ => {}
            },
            SettingsTab::Orchestrator => match self.selected {
                0 => cfg.confirm_orch_plan = !cfg.confirm_orch_plan,
                1 => {
                    if forward {
                        cfg.max_orch_iterations = (cfg.max_orch_iterations % 10) + 1;
                    } else {
                        cfg.max_orch_iterations = if cfg.max_orch_iterations <= 1 {
                            10
                        } else {
                            cfg.max_orch_iterations - 1
                        };
                    }
                }
                2 => cfg.handoff_enabled = !cfg.handoff_enabled,
                3 => {
                    cfg.handoff_max_messages =
                        cycle_u_list(&[4, 8, 12, 20, 30], cfg.handoff_max_messages, forward)
                }
                _ => {}
            },
            SettingsTab::Interface => match self.selected {
                0 => {
                    let m = cfg.display_mode().next();
                    cfg.set_display_mode(if forward { m } else { m.next() });
                }
                1 => cfg.tasks_behavior = cfg.tasks_behavior.cycle(forward),
                2 => cfg.smooth_scroll = !cfg.smooth_scroll,
                3 => {
                    if forward {
                        cfg.scroll_lines_per_tick = (cfg.scroll_lines_per_tick % 8) + 1;
                    } else {
                        cfg.scroll_lines_per_tick = if cfg.scroll_lines_per_tick <= 1 {
                            8
                        } else {
                            cfg.scroll_lines_per_tick - 1
                        };
                    }
                }
                4 => cfg.show_response_stats = !cfg.show_response_stats,
                5 => cfg.show_tokens_per_second = !cfg.show_tokens_per_second,
                6 => cfg.default_show_tool_details = !cfg.default_show_tool_details,
                _ => {}
            },
            SettingsTab::Privacy => match self.selected {
                0 => cfg.persist_input_history = !cfg.persist_input_history,
                1 => cfg.auto_copy_selection = !cfg.auto_copy_selection,
                2 => cfg.reset_safety_on_new_chat = !cfg.reset_safety_on_new_chat,
                _ => {}
            },
            SettingsTab::Controls => match self.selected {
                0 => cfg.keymap_profile = cfg.keymap_profile.cycle(forward),
                1 => cfg.link_click_mode = cfg.link_click_mode.cycle(forward),
                _ => {}
            },
            SettingsTab::System => match self.selected {
                2 => {
                    cfg.notify_on_long_turn_secs =
                        cycle_u64_list(&[0, 10, 20, 30, 60], cfg.notify_on_long_turn_secs, forward)
                }
                3 => cfg.notify_on_prompt_overlay = !cfg.notify_on_prompt_overlay,
                4 => {
                    cfg.bash_max_output_kb =
                        cycle_u_list(&[32, 64, 128, 256, 512], cfg.bash_max_output_kb, forward)
                }
                5 => {
                    const SHELLS: &[&str] = &["bash", "sh", "zsh", "$SHELL"];
                    let pos = SHELLS.iter().position(|s| *s == cfg.bash_shell);
                    let next = match (pos, forward) {
                        (Some(i), true) => (i + 1) % SHELLS.len(),
                        (Some(i), false) => {
                            if i == 0 {
                                SHELLS.len() - 1
                            } else {
                                i - 1
                            }
                        }
                        (None, true) => 0,
                        (None, false) => SHELLS.len() - 1,
                    };
                    cfg.bash_shell = SHELLS[next].to_string();
                }
                _ => {}
            },
        }
    }
}

fn cycle_startup_mode(cfg: &mut AppConfig, forward: bool) {
    // 0: Gemini, 1: Gpt, 2: Orch, 3: Remember last
    let cur = if cfg.remember_last_mode {
        3usize
    } else {
        match cfg.default_mode {
            ChatMode::Gemini => 0,
            ChatMode::Gpt => 1,
            ChatMode::Orch => 2,
        }
    };
    let next = if forward {
        (cur + 1) % 4
    } else if cur == 0 {
        3
    } else {
        cur - 1
    };
    match next {
        0 => {
            cfg.remember_last_mode = false;
            cfg.default_mode = ChatMode::Gemini;
        }
        1 => {
            cfg.remember_last_mode = false;
            cfg.default_mode = ChatMode::Gpt;
        }
        2 => {
            cfg.remember_last_mode = false;
            cfg.default_mode = ChatMode::Orch;
        }
        _ => {
            cfg.remember_last_mode = true;
        }
    }
}

fn cycle_u_list(choices: &[usize], current: usize, forward: bool) -> usize {
    let pos = choices.iter().position(|&v| v == current);
    let next = match (pos, forward) {
        (Some(i), true) => (i + 1) % choices.len(),
        (Some(i), false) => {
            if i == 0 {
                choices.len() - 1
            } else {
                i - 1
            }
        }
        (None, true) => 0,
        (None, false) => choices.len() - 1,
    };
    choices[next]
}

fn cycle_u64_list(choices: &[u64], current: u64, forward: bool) -> u64 {
    let pos = choices.iter().position(|&v| v == current);
    let next = match (pos, forward) {
        (Some(i), true) => (i + 1) % choices.len(),
        (Some(i), false) => {
            if i == 0 {
                choices.len() - 1
            } else {
                i - 1
            }
        }
        (None, true) => 0,
        (None, false) => choices.len() - 1,
    };
    choices[next]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::StartupAction;

    #[test]
    fn test_settings_modal_tabs_cycling_and_text_edit() {
        let mut cfg = AppConfig::default();
        let mut st = SettingsModalState::default();
        st.open_with(&cfg);
        assert!(st.open);
        assert_eq!(st.active_tab, SettingsTab::Startup);

        // Cycle startup_action
        st.cycle_selected(&mut cfg, true);
        assert_eq!(cfg.startup_action, StartupAction::ContinueLast);

        // Cycle startup_mode: Orch (idx 2) -> forward -> RememberLast (idx 3)
        st.selected = 1;
        st.cycle_selected(&mut cfg, true);
        assert!(cfg.remember_last_mode);

        // Edit custom binary path on System tab
        st.set_tab(SettingsTab::System);
        st.selected = 0;
        assert!(st.start_text_edit(&cfg));
        st.text_buf = "/usr/local/bin/agy-custom".to_string();
        assert!(st.apply_text_edit(&mut cfg));
        assert_eq!(cfg.agy_bin, "/usr/local/bin/agy-custom");
        assert!(!st.editing_text);
    }
}
