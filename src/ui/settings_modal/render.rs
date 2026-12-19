use super::SettingsAction;
use super::{SettingsModalState, SettingsTab};
use crate::config::AppConfig;
use crate::theme::Theme;
use crate::types::truncate_chars;
use crate::types::ChatMode;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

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
