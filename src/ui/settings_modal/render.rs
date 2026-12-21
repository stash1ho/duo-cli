use super::{SettingsAction, SettingsModalState, SettingsTab};
use crate::{
    actions::{effective_primary_key, ActionId},
    config::AppConfig,
    theme::Theme,
    ui::components::*,
};
use ratatui::{layout::Rect, style::Style, widgets::Paragraph, Frame};
use SettingsTab::*;

struct Parameter {
    name: &'static str,
    value: String,
    help: &'static str,
    enabled: Option<bool>,
}
fn choice(name: &'static str, value: impl ToString, help: &'static str) -> Parameter {
    Parameter {
        name,
        value: value.to_string(),
        help,
        enabled: None,
    }
}
fn toggle(name: &'static str, value: bool, help: &'static str) -> Parameter {
    Parameter {
        enabled: Some(value),
        ..choice(name, if value { "● Вкл" } else { "○ Выкл" }, help)
    }
}

fn parameters(tab: SettingsTab, c: &AppConfig, t: &Theme) -> Vec<Parameter> {
    let key = |id| {
        effective_primary_key(id, c.keymap_profile, &c.custom_keybinds)
            .unwrap_or_else(|| "—".into())
    };
    match tab {
        Startup => vec![
            choice(
                "При запуске",
                c.startup_action.label(),
                "Открыть новый чат, последний в папке или историю.",
            ),
            choice(
                "Начальный агент",
                if c.remember_last_mode {
                    "Последний"
                } else {
                    c.default_mode.label()
                },
                "Gemini, GPT, Orch или последний использованный режим.",
            ),
            choice(
                "Новый чат",
                c.new_chat_mode.label(),
                "Начальный агент, текущий, Gemini, GPT или Orch.",
            ),
            choice(
                "Защита",
                c.default_safety_mode.label(),
                "Plan — план, Safe — запрос разрешения, Auto — автоматическое выполнение.",
            ),
            choice(
                "Порядок агентов",
                c.default_orch_direction.label(),
                "Первый агент планирует и проверяет, второй выполняет.",
            ),
            choice(
                "История",
                c.default_chat_scope.label(),
                "Искать чаты в текущей папке или во всех папках.",
            ),
            choice(
                "Фильтр истории",
                c.default_chat_filter.label(),
                "При открытии показывать все чаты, MIX, Gemini или GPT.",
            ),
            choice(
                "Во время ответа",
                c.busy_send_mode.short_label(),
                "Поставить сообщение в очередь или отправить сразу.",
            ),
        ],
        Orchestrator => vec![
            toggle(
                "Подтверждать план",
                c.confirm_orch_plan,
                "Запрашивать одобрение перед началом исполнения.",
            ),
            choice(
                "Итерации",
                c.max_orch_iterations,
                "Предел циклов исполнения и ревью от 1 до 10.",
            ),
            toggle(
                "Передавать контекст",
                c.handoff_enabled,
                "Добавлять предыдущие сообщения при смене агента.",
            ),
            choice(
                "Объём контекста",
                c.handoff_max_messages,
                "Передавать 4, 8, 12, 20 или 30 последних сообщений.",
            ),
            choice(
                "Модели",
                format!("{}  /model", key(ActionId::OpenModels)),
                "Enter сохранит настройки и откроет модели и уровни рассуждения.",
            ),
        ],
        Interface => vec![
            choice(
                "Режим интерфейса",
                c.display_mode().label(),
                "Standard — все панели, Minimal — без подсказок, Focus — также без шапки.",
            ),
            choice(
                "Панель задач",
                c.tasks_behavior.label(),
                "Развернуть, свернуть или скрывать после ответа.",
            ),
            toggle(
                "Плавная прокрутка",
                c.smooth_scroll,
                "Плавно перемещать ленту при прокрутке.",
            ),
            choice(
                "Шаг колеса",
                format!("{} стр.", c.scroll_lines_per_tick),
                "Прокрутить от 1 до 8 строк за шаг колеса мыши.",
            ),
            toggle(
                "Статистика",
                c.show_response_stats,
                "Показывать время и скорость под ответом.",
            ),
            toggle(
                "Показывать скорость генерации (TPS)",
                c.show_tokens_per_second,
                "Показывать tok/s во время генерации и в статистике ответа.",
            ),
            toggle(
                "Детали инструментов",
                c.default_show_tool_details,
                "Разворачивать шаги инструментов при открытии.",
            ),
            choice(
                "Тема",
                &t.name,
                "Enter сохранит настройки и откроет редактор темы.",
            ),
        ],
        System => vec![
            choice(
                "Путь к agy",
                &c.agy_bin,
                "Enter — изменить путь к программе agy.",
            ),
            choice(
                "Путь к codex",
                &c.codex_bin,
                "Enter — изменить путь к программе codex.",
            ),
            choice(
                "Долгий ответ",
                format!("{} с", c.notify_on_long_turn_secs),
                "Уведомление через 10, 20, 30, 60 с или 0 для отключения.",
            ),
            toggle(
                "Запрос ввода",
                c.notify_on_prompt_overlay,
                "Уведомлять, если агент ожидает ответа.",
            ),
            choice(
                "Вывод Bash",
                format!("{} КБ", c.bash_max_output_kb),
                "Лимит вывода команды в КБ — 32, 64, 128, 256 или 512.",
            ),
            choice(
                "Оболочка",
                &c.bash_shell,
                "bash, sh, zsh, $SHELL или Enter для ввода пути.",
            ),
        ],
        Controls => vec![
            choice(
                "Профиль клавиш",
                c.keymap_profile.short_label(),
                "Standard, Readline или VimLite. Свои назначения сохраняются.",
            ),
            choice(
                "Открывать ссылки",
                c.link_click_mode.label(),
                "Обычный клик или клик с зажатой клавишей Ctrl.",
            ),
            choice(
                "Назначения",
                format!("{}  /keys", key(ActionId::OpenKeys)),
                "Enter сохранит настройки и откроет редактор клавиш.",
            ),
        ],
        Privacy => vec![
            toggle(
                "История ввода",
                c.persist_input_history,
                "Сохранять введённые запросы между запусками Duo.",
            ),
            toggle(
                "Автокопирование",
                c.auto_copy_selection,
                "Отправлять выделенный мышью текст в системный буфер обмена.",
            ),
            toggle(
                "Сброс защиты",
                c.reset_safety_on_new_chat,
                "Возвращать защиту по умолчанию в новом чате.",
            ),
        ],
    }
}
impl SettingsModalState {
    pub fn reset_selected(&mut self, c: &mut AppConfig) {
        let d = AppConfig::default();
        match (self.active_tab, self.selected) {
            (Startup, 0) => c.startup_action = d.startup_action,
            (Startup, 1) => {
                c.default_mode = d.default_mode;
                c.remember_last_mode = d.remember_last_mode;
            }
            (Startup, 2) => c.new_chat_mode = d.new_chat_mode,
            (Startup, 3) => c.default_safety_mode = d.default_safety_mode,
            (Startup, 4) => c.default_orch_direction = d.default_orch_direction,
            (Startup, 5) => c.default_chat_scope = d.default_chat_scope,
            (Startup, 6) => c.default_chat_filter = d.default_chat_filter,
            (Startup, 7) => c.busy_send_mode = d.busy_send_mode,
            (Orchestrator, 0) => c.confirm_orch_plan = d.confirm_orch_plan,
            (Orchestrator, 1) => c.max_orch_iterations = d.max_orch_iterations,
            (Orchestrator, 2) => c.handoff_enabled = d.handoff_enabled,
            (Orchestrator, 3) => c.handoff_max_messages = d.handoff_max_messages,
            (Interface, 0) => c.set_display_mode(d.display_mode()),
            (Interface, 1) => c.tasks_behavior = d.tasks_behavior,
            (Interface, 2) => c.smooth_scroll = d.smooth_scroll,
            (Interface, 3) => c.scroll_lines_per_tick = d.scroll_lines_per_tick,
            (Interface, 4) => c.show_response_stats = d.show_response_stats,
            (Interface, 5) => c.show_tokens_per_second = d.show_tokens_per_second,
            (Interface, 6) => c.default_show_tool_details = d.default_show_tool_details,
            (System, 0) => c.agy_bin = d.agy_bin,
            (System, 1) => c.codex_bin = d.codex_bin,
            (System, 2) => c.notify_on_long_turn_secs = d.notify_on_long_turn_secs,
            (System, 3) => c.notify_on_prompt_overlay = d.notify_on_prompt_overlay,
            (System, 4) => c.bash_max_output_kb = d.bash_max_output_kb,
            (System, 5) => c.bash_shell = d.bash_shell,
            (Controls, 0) => c.keymap_profile = d.keymap_profile,
            (Controls, 1) => c.link_click_mode = d.link_click_mode,
            (Privacy, 0) => c.persist_input_history = d.persist_input_history,
            (Privacy, 1) => c.auto_copy_selection = d.auto_copy_selection,
            (Privacy, 2) => c.reset_safety_on_new_chat = d.reset_safety_on_new_chat,
            _ => {}
        }
        self.refresh_binaries(c);
    }
}

pub fn render_settings_modal(
    f: &mut Frame,
    s: &SettingsModalState,
    c: &AppConfig,
    t: &Theme,
    hits: &mut Hits,
) {
    let mut params = parameters(s.active_tab, c, t);
    if s.active_tab == System {
        for (item, found) in params.iter_mut().zip(s.binaries) {
            if !found {
                item.help = "Программа не найдена. Enter — изменить путь.";
            }
        }
    }
    let wide = f.area().width >= 100 && f.area().height >= 20;
    let n = if wide {
        params.len().max(6)
    } else {
        params.len()
    };
    let r = window(f, "Настройки", 98, n as u16 + if wide { 9 } else { 8 }, t);
    if r.height < 5 || r.width < 12 {
        return;
    }
    let dense = r.height < 9;
    let start = if wide || dense { 1 } else { 2 };
    let side = if wide { 22 } else { 0 };
    let mut x = 0;
    for (i, tab) in SettingsTab::ALL.into_iter().enumerate() {
        let active = s.active_tab == tab;
        let label = if !wide && r.width >= 75 {
            tab.label().to_owned()
        } else if wide || active {
            format!("{}  {}", i + 1, tab.label())
        } else {
            (i + 1).to_string()
        };
        let a = if wide {
            cols(row(r, start + i as u16), 0, side - 3)
        } else {
            cols(row(r, 0), x, r.width)
        };
        x += token(f, a, &label, active, t, Hit::Tab(tab), hits) + u16::from(r.width > 76);
    }
    let body = Rect::new(
        r.x + side,
        r.y + start,
        r.width - side,
        r.height.saturating_sub(start + if dense { 2 } else { 5 }),
    );
    let first = (s.selected + 1).saturating_sub(body.height as usize);
    let has_scroll = params.len() > body.height as usize;
    let row_w = body.width.saturating_sub(u16::from(has_scroll));
    for (i, item) in params
        .iter()
        .enumerate()
        .skip(first)
        .take(body.height as usize)
    {
        let a = cols(row(body, (i - first) as u16), 0, row_w);
        let style = selected(t, s.selected == i);
        let w = if item.enabled.is_some() {
            a.width.saturating_sub(11).max(a.width / 2)
        } else {
            a.width / 2
        };
        f.render_widget(
            Paragraph::new(format!(" {}", clip(item.name, w.saturating_sub(2)))).style(style),
            a,
        );
        let val_w = a.width.saturating_sub(w);
        let value = clip(&item.value, val_w.saturating_sub(3));
        let (value, fg) = match item.enabled {
            Some(on) => (
                format!("{value}  "),
                if on { &t.ok_color } else { &t.muted },
            ),
            None => (
                format!("‹ {value} › "),
                if i == s.selected { &t.accent } else { &t.text },
            ),
        };
        f.render_widget(
            Paragraph::new(value)
                .right_aligned()
                .style(style.fg(t.c(fg))),
            cols(a, w, val_w),
        );
        hits.push((a, Hit::Setting(i)));
    }
    if has_scroll {
        scrollbar(f, body, first, params.len(), body.height as usize, t);
    }
    let foot = row(r, r.height - 1);
    if s.editing_text {
        hits.clear();
        search(
            f,
            row(r, r.height - 2),
            "Значение",
            &s.text_buf,
            "Введите значение",
            true,
            t,
        );
        controls(
            f,
            foot,
            &[("Enter Принять", Hit::Apply), ("Esc Отмена", Hit::Cancel)],
            t,
            hits,
        );
    } else {
        if !dense {
            f.render_widget(hairline(r.width, t), row(r, r.height - 4));
            if let Some(item) = params.get(s.selected) {
                let a = Rect::new(r.x + 1, r.bottom() - 3, r.width - 1, 2);
                f.render_widget(
                    Paragraph::new(item.help)
                        .style(Style::default().fg(t.c(&t.muted)))
                        .wrap(ratatui::widgets::Wrap { trim: true }),
                    a,
                );
            }
        }
        let enter = match s.selected_action() {
            None => "Enter Сохранить",
            Some(SettingsAction::EditText) => "Enter Изменить",
            _ => "Enter Открыть",
        };
        controls(
            f,
            foot,
            &[(enter, Hit::Apply), ("Esc Отмена", Hit::Cancel)],
            t,
            hits,
        );
        if r.width > 48 {
            f.render_widget(
                Paragraph::new(clip("Tab Раздел   ← → Значение   Del Сброс", r.width - 30))
                    .right_aligned()
                    .style(Style::default().fg(t.c(&t.accent))),
                cols(foot, 30, r.width),
            );
        }
    }
}
