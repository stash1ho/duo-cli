use crate::config::AppConfig;
use crate::theme::Theme;
use crate::types::{truncate_chars, ChatMode};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    Startup,
    Orchestrator,
    Interface,
    System,
}

impl SettingsTab {
    pub fn next(&self) -> Self {
        match self {
            Self::Startup => Self::Orchestrator,
            Self::Orchestrator => Self::Interface,
            Self::Interface => Self::System,
            Self::System => Self::Startup,
        }
    }

    pub fn prev(&self) -> Self {
        match self {
            Self::Startup => Self::System,
            Self::Orchestrator => Self::Startup,
            Self::Interface => Self::Orchestrator,
            Self::System => Self::Interface,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsAction {
    OpenModelPicker,
    OpenThemePicker,
    EditText,
}

#[derive(Debug, Default)]
pub struct SettingsModalState {
    pub open: bool,
    pub active_tab: SettingsTab,
    pub selected: usize,
    pub original: Option<AppConfig>,
    pub editing_text: bool,
    pub text_buf: String,
}

impl SettingsModalState {
    pub fn open_with(&mut self, current: &AppConfig) {
        self.open = true;
        self.active_tab = SettingsTab::Startup;
        self.selected = 0;
        self.original = Some(current.clone());
        self.editing_text = false;
        self.text_buf.clear();
    }

    pub fn item_count(tab: SettingsTab) -> usize {
        match tab {
            SettingsTab::Startup => 10,
            SettingsTab::Orchestrator => 5,
            SettingsTab::Interface => 9,
            SettingsTab::System => 6,
        }
    }

    pub fn set_tab(&mut self, tab: SettingsTab) {
        self.active_tab = tab;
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
            (SettingsTab::Interface, 8) => Some(SettingsAction::OpenThemePicker),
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
                4 => cfg.reset_safety_on_new_chat = !cfg.reset_safety_on_new_chat,
                5 => cfg.default_orch_direction = cfg.default_orch_direction.toggle(),
                6 => cfg.default_chat_scope = cfg.default_chat_scope.toggle(),
                7 => {
                    cfg.default_chat_filter = if forward {
                        cfg.default_chat_filter.next()
                    } else {
                        cfg.default_chat_filter.prev()
                    };
                }
                8 => cfg.persist_input_history = !cfg.persist_input_history,
                9 => cfg.busy_send_mode = cfg.busy_send_mode.toggle(),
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
                0 => cfg.default_show_tool_details = !cfg.default_show_tool_details,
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
                5 => cfg.link_click_mode = cfg.link_click_mode.cycle(forward),
                6 => cfg.auto_copy_selection = !cfg.auto_copy_selection,
                7 => cfg.keymap_profile = cfg.keymap_profile.cycle(forward),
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

fn bool_str(v: bool) -> &'static str {
    if v {
        "Да"
    } else {
        "Нет"
    }
}

fn on_off_str(v: bool) -> &'static str {
    if v {
        "Вкл"
    } else {
        "Выкл"
    }
}

pub fn render_settings_modal(
    f: &mut Frame,
    state: &SettingsModalState,
    cfg: &AppConfig,
    theme: &Theme,
) {
    let area = centered_rect(82, 76, f.area());
    f.render_widget(Clear, area);

    let btype = if theme.rounded_borders {
        BorderType::Rounded
    } else {
        BorderType::Plain
    };
    let block = Block::default()
        .title(" Настройки duo (~/.config/duo/config.toml) ")
        .borders(Borders::ALL)
        .border_type(btype)
        .border_style(Style::default().fg(theme.c(&theme.accent)))
        .style(Style::default().bg(theme.c(&theme.surface)));

    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.height < 6 || inner.width < 28 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Min(3),
            Constraint::Length(2),
        ])
        .split(inner);

    let tabs = [
        (SettingsTab::Startup, "1. Запуск и чаты"),
        (SettingsTab::Orchestrator, "2. Оркестратор"),
        (SettingsTab::Interface, "3. Интерфейс"),
        (SettingsTab::System, "4. Система"),
    ];
    let mut tab_spans = vec![Span::raw(" ")];
    for (tab, label) in tabs {
        let active = tab == state.active_tab;
        let st = if active {
            Style::default()
                .fg(theme.c(&theme.accent))
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            Style::default().fg(theme.c(&theme.muted))
        };
        tab_spans.push(Span::styled(label, st));
        tab_spans.push(Span::raw("   "));
    }
    f.render_widget(
        Paragraph::new(vec![
            Line::from(tab_spans),
            Line::from(Span::styled(
                "─".repeat(chunks[0].width as usize),
                Style::default().fg(theme.c(&theme.border)),
            )),
        ]),
        chunks[0],
    );

    let startup_mode_str = if cfg.remember_last_mode {
        format!(
            "Последний ({})",
            match cfg.last_used_mode {
                ChatMode::Gemini => "Gemini",
                ChatMode::Gpt => "GPT",
                ChatMode::Orch => "Orch",
            }
        )
    } else {
        match cfg.default_mode {
            ChatMode::Gemini => "Gemini".to_string(),
            ChatMode::Gpt => "GPT".to_string(),
            ChatMode::Orch => "Orch".to_string(),
        }
    };

    let rows: Vec<Line<'static>> = match state.active_tab {
        SettingsTab::Startup => {
            let items: [(&str, String); 10] = [
                ("При запуске duo", cfg.startup_action.label().to_string()),
                ("Режим при запуске", startup_mode_str),
                (
                    "Режим при новом чате (^N)",
                    cfg.new_chat_mode.label().to_string(),
                ),
                (
                    "Безопасность по умолчанию",
                    cfg.default_safety_mode.label().to_string(),
                ),
                (
                    "Сбрасывать защиту при ^N",
                    bool_str(cfg.reset_safety_on_new_chat).to_string(),
                ),
                (
                    "Направление оркестратора",
                    cfg.default_orch_direction.label().to_string(),
                ),
                (
                    "Область /chats по умолчанию",
                    cfg.default_chat_scope.label().to_string(),
                ),
                (
                    "Фильтр /chats по умолчанию",
                    cfg.default_chat_filter.label().to_string(),
                ),
                (
                    "Сохранять историю ввода ↑/↓",
                    bool_str(cfg.persist_input_history).to_string(),
                ),
                (
                    "Отправка во время ответа",
                    cfg.busy_send_mode.label().to_string(),
                ),
            ];
            render_kv_rows(&items, state.selected, theme)
        }
        SettingsTab::Orchestrator => {
            let iter_str = format!("{}", cfg.max_orch_iterations);
            let handoff_n = format!("{} сообщ.", cfg.handoff_max_messages);
            let model_summary = format!(
                "{} · {}  [Enter → /model]",
                truncate_chars(&cfg.agy_model, 16),
                truncate_chars(&cfg.codex_model, 14)
            );
            let items: [(&str, String); 5] = [
                (
                    "Подтверждение плана",
                    bool_str(cfg.confirm_orch_plan).to_string(),
                ),
                ("Максимум итераций", iter_str),
                (
                    "Передача контекста (handoff)",
                    on_off_str(cfg.handoff_enabled).to_string(),
                ),
                ("Лимит сообщений handoff", handoff_n),
                ("Модели по умолчанию", model_summary),
            ];
            render_kv_rows(&items, state.selected, theme)
        }
        SettingsTab::Interface => {
            let items: [(&str, String); 9] = [
                (
                    "Инструменты при открытии",
                    if cfg.default_show_tool_details {
                        "Развёрнуты"
                    } else {
                        "Свёрнуты"
                    }
                    .to_string(),
                ),
                (
                    "Панель шагов (tasks)",
                    cfg.tasks_behavior.label().to_string(),
                ),
                (
                    "Плавная прокрутка чата",
                    on_off_str(cfg.smooth_scroll).to_string(),
                ),
                (
                    "Прокрутка колёсиком",
                    format!("{} стр.", cfg.scroll_lines_per_tick),
                ),
                (
                    "Статистика под ответом",
                    if cfg.show_response_stats {
                        "Показать"
                    } else {
                        "Скрыть"
                    }
                    .to_string(),
                ),
                ("Открытие ссылок", cfg.link_click_mode.label().to_string()),
                (
                    "Автокопирование выделения",
                    on_off_str(cfg.auto_copy_selection).to_string(),
                ),
                (
                    "Профиль хоткеев",
                    cfg.keymap_profile.short_label().to_string(),
                ),
                (
                    "Оформление и тема",
                    format!("{}  [Enter → /theme]", theme.name),
                ),
            ];
            render_kv_rows(&items, state.selected, theme)
        }
        SettingsTab::System => {
            let agy_badge = if AppConfig::binary_exists(&cfg.agy_bin) {
                "✓"
            } else {
                "✗"
            };
            let codex_badge = if AppConfig::binary_exists(&cfg.codex_bin) {
                "✓"
            } else {
                "✗"
            };
            let notify_str = if cfg.notify_on_long_turn_secs == 0 {
                "Выкл".to_string()
            } else {
                format!("> {} с", cfg.notify_on_long_turn_secs)
            };
            let items: [(&str, String); 6] = [
                (
                    "Путь к agy",
                    format!("[{agy_badge}] {}", truncate_chars(&cfg.agy_bin, 26)),
                ),
                (
                    "Путь к codex",
                    format!("[{codex_badge}] {}", truncate_chars(&cfg.codex_bin, 26)),
                ),
                ("Уведомление долгого ответа", notify_str),
                (
                    "Сигнал при запросе ввода",
                    on_off_str(cfg.notify_on_prompt_overlay).to_string(),
                ),
                (
                    "Лимит вывода ! bash",
                    format!("{} КБ", cfg.bash_max_output_kb),
                ),
                ("Оболочка ! bash (shell)", cfg.bash_shell.clone()),
            ];
            render_kv_rows(&items, state.selected, theme)
        }
    };

    f.render_widget(Paragraph::new(rows), chunks[1]);

    let footer_line = if state.editing_text {
        Line::from(vec![
            Span::styled(
                " Значение: ",
                Style::default()
                    .fg(theme.c(&theme.accent))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("{}▏", state.text_buf),
                Style::default().fg(theme.c(&theme.text)),
            ),
            Span::styled(
                "   Enter — применить · Esc — отмена",
                Style::default().fg(theme.c(&theme.muted)),
            ),
        ])
    } else {
        let hint = match state.selected_action() {
            Some(SettingsAction::OpenModelPicker) => {
                " Tab/1-4: раздел · ↑/↓: выбор · Enter: открыть /model · r: сброс · Esc: отмена"
            }
            Some(SettingsAction::OpenThemePicker) => {
                " Tab/1-4: раздел · ↑/↓: выбор · Enter: открыть /theme · r: сброс · Esc: отмена"
            }
            Some(SettingsAction::EditText) => {
                " Tab/1-4: раздел · e: изменить путь · ←/→: выбор · Enter: сохранить · r: сброс · Esc: отмена"
            }
            None => {
                " Tab/1-4: раздел · ↑/↓: выбор · ←/→/Space: переключить · Enter: сохранить · r: сброс · Esc: отмена"
            }
        };
        Line::from(Span::styled(
            truncate_chars(hint, chunks[2].width as usize),
            Style::default().fg(theme.c(&theme.muted)),
        ))
    };

    f.render_widget(
        Paragraph::new(vec![
            Line::from(Span::styled(
                "─".repeat(chunks[2].width as usize),
                Style::default().fg(theme.c(&theme.border)),
            )),
            footer_line,
        ]),
        chunks[2],
    );
}

fn render_kv_rows(items: &[(&str, String)], selected: usize, theme: &Theme) -> Vec<Line<'static>> {
    items
        .iter()
        .enumerate()
        .map(|(i, (label, val))| {
            let is_sel = i == selected;
            let lead = if is_sel { "▸ " } else { "  " };
            let name_st = if is_sel {
                Style::default()
                    .fg(theme.c(&theme.accent))
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme.c(&theme.text))
            };
            Line::from(vec![
                Span::styled(format!(" {lead}"), name_st),
                Span::styled(format!("{label:<30}"), name_st),
                Span::styled(
                    format!("‹ {val} ›"),
                    Style::default().fg(theme.c(&theme.text)),
                ),
            ])
        })
        .collect()
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let min_h = 16u16.min(r.height);
    let min_w = 54u16.min(r.width);
    let target_h = (r.height * percent_y / 100).max(min_h);
    let target_w = (r.width * percent_x / 100).max(min_w);
    let y = r.y + r.height.saturating_sub(target_h) / 2;
    let x = r.x + r.width.saturating_sub(target_w) / 2;
    Rect::new(x, y, target_w, target_h)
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
