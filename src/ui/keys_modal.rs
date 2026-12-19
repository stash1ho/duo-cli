use crate::config::{AppConfig, KeymapProfile};
use crate::theme::Theme;
use crate::types::truncate_chars;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeysTab {
    #[default]
    Shortcuts,
    Commands,
    Customize,
}

impl KeysTab {
    pub fn next(&self) -> Self {
        match self {
            Self::Shortcuts => Self::Commands,
            Self::Commands => Self::Customize,
            Self::Customize => Self::Shortcuts,
        }
    }

    pub fn prev(&self) -> Self {
        match self {
            Self::Shortcuts => Self::Customize,
            Self::Commands => Self::Shortcuts,
            Self::Customize => Self::Commands,
        }
    }
}

pub const BINDABLE_ACTIONS: &[(&str, &str, &str)] = &[
    ("search", "Поиск по чату", "Ctrl+F (Standard)"),
    ("diff", "Просмотр diff правок", "Ctrl+D (Standard)"),
    ("chats", "Список чатов (/chats)", "Ctrl+H / Ctrl+R"),
    ("models", "Выбор моделей (/model)", "Ctrl+P / F2"),
    ("settings", "Настройки (/settings)", "F4"),
    ("tasks", "Панель шагов (/tasks)", "Ctrl+G"),
    ("tools", "Детали инструментов", "Ctrl+T"),
    ("new_chat", "Новый чат (/new)", "Ctrl+N"),
    ("keys", "Справка и хоткеи (/keys)", "F1 / ?"),
];

pub const CUSTOM_KEY_CHOICES: &[&str] = &[
    "По умолчанию",
    "Ctrl+F",
    "Ctrl+D",
    "Ctrl+K",
    "Ctrl+L",
    "F1",
    "F2",
    "F3",
    "F4",
    "F5",
    "F6",
    "F7",
    "F8",
    "Alt+F",
    "Alt+D",
    "Alt+S",
];

#[derive(Debug, Default)]
pub struct KeysModalState {
    pub open: bool,
    pub active_tab: KeysTab,
    pub scroll: usize,
    pub selected: usize,
    pub original_profile: Option<KeymapProfile>,
    pub original_custom: Option<HashMap<String, String>>,
}

const SHORTCUT_ITEMS: &[(&str, &str)] = &[
    ("Shift+Tab", "Переключить режим (Gemini / GPT / Orch)"),
    (
        "Ctrl+O",
        "Направление оркестратора (Gemini→GPT / GPT→Gemini)",
    ),
    ("Ctrl+S", "Режим защиты (Plan / Safe / Auto)"),
    (
        "Ctrl+P / F2 / Alt+M",
        "Выбор моделей и уровня effort (/model)",
    ),
    ("Ctrl+M", "Алиас выбора моделей (/model)"),
    ("Ctrl+H / Ctrl+R", "Список чатов и управление ими (/chats)"),
    ("Ctrl+N", "Создать новый чат (/new)"),
    ("Ctrl+F", "Поиск по текущему чату (в профиле Standard)"),
    ("Ctrl+/", "Поиск по текущему чату (во всех профилях)"),
    ("n / N / F3", "Следующее / предыдущее совпадение поиска"),
    ("Ctrl+D", "Открыть diff-просмотрщик правок (/diff)"),
    ("Ctrl+T", "Развернуть/свернуть детали и diff инструментов"),
    ("Ctrl+G", "Развернуть/свернуть панель шагов (tasks)"),
    ("Ctrl+A / E", "В начало / конец строки (Readline)"),
    (
        "Ctrl+W / U / K",
        "Удалить слово / до начала / до конца строки",
    ),
    ("F4", "Открыть настройки duo (/settings)"),
    ("F1 / ?", "Открыть эту справку (/keys)"),
    ("Ctrl+Shift+C / ЛКМ", "Выделить мышью и скопировать текст"),
    (
        "Ctrl+Shift+V / Ctrl+V",
        "Вставить текст или изображение из буфера",
    ),
    (
        "Ctrl+Click по блоку",
        "Скопировать блок кода или bash в буфер",
    ),
    ("Ctrl+Y", "Скопировать последний ответ ассистента"),
    (
        "\\ + Enter / Shift+Enter",
        "Перенос строки без отправки запроса",
    ),
    ("Alt+↑", "Вернуть запрос из очереди обратно в ввод"),
    (
        "Alt+I",
        "Переключить режим отправки: Send Immediately / Queue",
    ),
    (
        "PageUp / PageDown",
        "Прокрутка ленты на страницу вверх/вниз",
    ),
    ("Esc", "Остановить агента / сбросить выделение / вниз"),
    ("Ctrl+Q", "Выйти из duo"),
];

const COMMAND_ITEMS: &[(&str, &str)] = &[
    ("/gemini", "Переключиться на Gemini (agy)"),
    ("/gpt", "Переключиться на GPT (codex)"),
    (
        "/orch [gemini|gpt]",
        "Режим оркестратора и выбор направления",
    ),
    ("/mode [plan|safe|auto]", "Сменить режим защиты"),
    ("/find <текст>", "Поиск по сообщениям текущего чата"),
    (
        "/chats",
        "История чатов (F2: имя, Ctrl+P: pin, Del: удалить)",
    ),
    ("/export [путь.md]", "Экспорт переписки в Markdown"),
    ("/fork [название]", "Создать ответвление текущего чата"),
    ("/diff", "Просмотр diff изменений текущей сессии и git"),
    (
        "/project-config",
        "Создать/перезагрузить .duo.toml в папке проекта",
    ),
    ("/settings", "Настройки запуска, режимов и поведения (F4)"),
    (
        "/send-mode [queue|imm]",
        "Режим отправки во время ответа (Queue / Send Immediately)",
    ),
    (
        "/immediate",
        "Отправлять сообщения сразу (Send Immediately)",
    ),
    ("/queue", "Ставить сообщения в очередь (Queue)"),
    ("/plan-confirm", "Вкл/выкл подтверждение плана оркестратора"),
    ("/img [путь|clear]", "Прикрепить или очистить изображения"),
    ("/theme", "Настройка цветов, блоков Markdown и раскладки UI"),
    ("/model", "Выбор моделей Gemini / GPT и effort"),
    ("/usage", "Лимиты 5h/7d для Codex и Antigravity"),
    ("/tasks", "Показать/свернуть чеклист шагов"),
    ("/bash / !cmd", "Запуск команды в shell"),
    ("/new", "Создать новый чат"),
    ("/clear", "Очистить текущий чат"),
    ("/keys", "Эта справка и переназначение клавиш"),
    ("/help", "Краткая справка по slash-командам в ленте"),
    ("/quit", "Выйти из duo"),
];

impl KeysModalState {
    pub fn open_with(&mut self, cfg: &AppConfig) {
        self.open = true;
        self.active_tab = KeysTab::Shortcuts;
        self.scroll = 0;
        self.selected = 0;
        self.original_profile = Some(cfg.keymap_profile);
        self.original_custom = Some(cfg.custom_keybinds.clone());
    }

    pub fn set_tab(&mut self, tab: KeysTab) {
        self.active_tab = tab;
        self.scroll = 0;
        self.selected = 0;
    }

    pub fn customize_len() -> usize {
        1 + BINDABLE_ACTIONS.len()
    }

    fn current_max_scroll(&self) -> usize {
        match self.active_tab {
            KeysTab::Shortcuts => SHORTCUT_ITEMS.len().saturating_sub(1),
            KeysTab::Commands => COMMAND_ITEMS.len().saturating_sub(1),
            KeysTab::Customize => 0,
        }
    }

    pub fn scroll_up(&mut self, step: usize) {
        self.scroll = self.scroll.saturating_sub(step);
    }

    pub fn scroll_down(&mut self, step: usize) {
        self.scroll = self
            .scroll
            .saturating_add(step)
            .min(self.current_max_scroll());
    }

    pub fn move_up(&mut self) {
        match self.active_tab {
            KeysTab::Customize => {
                let len = Self::customize_len();
                self.selected = if self.selected == 0 {
                    len - 1
                } else {
                    self.selected - 1
                };
            }
            _ => self.scroll_up(1),
        }
    }

    pub fn move_down(&mut self) {
        match self.active_tab {
            KeysTab::Customize => {
                self.selected = (self.selected + 1) % Self::customize_len();
            }
            _ => self.scroll_down(1),
        }
    }

    pub fn cycle_selected(&self, cfg: &mut AppConfig, forward: bool) {
        if self.active_tab != KeysTab::Customize {
            return;
        }
        if self.selected == 0 {
            cfg.keymap_profile = cfg.keymap_profile.cycle(forward);
            return;
        }
        let Some((action_id, _, _)) = BINDABLE_ACTIONS.get(self.selected - 1) else {
            return;
        };
        let cur = cfg
            .custom_keybinds
            .get(*action_id)
            .map(String::as_str)
            .unwrap_or("По умолчанию");
        let pos = CUSTOM_KEY_CHOICES
            .iter()
            .position(|c| *c == cur)
            .unwrap_or(0);
        let next = if forward {
            (pos + 1) % CUSTOM_KEY_CHOICES.len()
        } else if pos == 0 {
            CUSTOM_KEY_CHOICES.len() - 1
        } else {
            pos - 1
        };
        if next == 0 {
            cfg.custom_keybinds.remove(*action_id);
        } else {
            cfg.custom_keybinds.insert(
                (*action_id).to_string(),
                CUSTOM_KEY_CHOICES[next].to_string(),
            );
        }
    }
}

pub fn parse_key_combo(combo: &str) -> Option<(KeyModifiers, KeyCode)> {
    let trimmed = combo.trim();
    if let Some(rest) = trimmed
        .strip_prefix("Ctrl+")
        .or_else(|| trimmed.strip_prefix("ctrl+"))
    {
        let ch = rest.chars().next()?.to_ascii_lowercase();
        return Some((KeyModifiers::CONTROL, KeyCode::Char(ch)));
    }
    if let Some(rest) = trimmed
        .strip_prefix("Alt+")
        .or_else(|| trimmed.strip_prefix("alt+"))
    {
        let ch = rest.chars().next()?.to_ascii_lowercase();
        return Some((KeyModifiers::ALT, KeyCode::Char(ch)));
    }
    if let Some(num) = trimmed
        .strip_prefix('F')
        .or_else(|| trimmed.strip_prefix('f'))
    {
        if let Ok(n) = num.parse::<u8>() {
            return Some((KeyModifiers::NONE, KeyCode::F(n)));
        }
    }
    None
}

fn ru_to_latin(c: char) -> char {
    match c.to_lowercase().next().unwrap_or(c) {
        'й' => 'q',
        'ц' => 'w',
        'у' => 'e',
        'к' => 'r',
        'е' => 't',
        'н' => 'y',
        'г' => 'u',
        'ш' => 'i',
        'щ' => 'o',
        'з' => 'p',
        'ф' => 'a',
        'ы' => 's',
        'в' => 'd',
        'а' => 'f',
        'п' => 'g',
        'р' => 'h',
        'о' => 'j',
        'л' => 'k',
        'д' => 'l',
        'я' => 'z',
        'ч' => 'x',
        'с' => 'c',
        'м' => 'v',
        'и' => 'b',
        'т' => 'n',
        'ь' => 'm',
        other => other,
    }
}

pub fn match_custom_action(
    key: KeyEvent,
    custom: &HashMap<String, String>,
) -> Option<&'static str> {
    if custom.is_empty() {
        return None;
    }
    for (action_id, _, _) in BINDABLE_ACTIONS {
        let Some(combo) = custom.get(*action_id) else {
            continue;
        };
        let Some((req_mod, req_code)) = parse_key_combo(combo) else {
            continue;
        };
        if key.modifiers != req_mod {
            continue;
        }
        match (req_code, key.code) {
            (KeyCode::F(a), KeyCode::F(b)) if a == b => return Some(*action_id),
            (KeyCode::Char(target_c), KeyCode::Char(pressed_c))
                if ru_to_latin(pressed_c) == target_c =>
            {
                return Some(*action_id);
            }
            _ => {}
        }
    }
    None
}

pub fn render_keys_modal(f: &mut Frame, state: &KeysModalState, cfg: &AppConfig, theme: &Theme) {
    let area = centered_rect(82, 78, f.area());
    f.render_widget(Clear, area);

    let btype = if theme.rounded_borders {
        BorderType::Rounded
    } else {
        BorderType::Plain
    };
    let block = Block::default()
        .title(" Справка, команды и настройка хоткеев ")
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
        (KeysTab::Shortcuts, "1. Хоткеи"),
        (KeysTab::Commands, "2. Slash-команды"),
        (KeysTab::Customize, "3. Профиль и бинды"),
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

    let visible_h = chunks[1].height as usize;
    match state.active_tab {
        KeysTab::Shortcuts => {
            let rows: Vec<Line<'static>> = SHORTCUT_ITEMS
                .iter()
                .map(|(k, d)| {
                    Line::from(vec![
                        Span::styled(
                            format!(" {:<24}", k),
                            Style::default()
                                .fg(theme.c(&theme.accent))
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled((*d).to_string(), Style::default().fg(theme.c(&theme.text))),
                    ])
                })
                .collect();
            let top = state.scroll.min(rows.len().saturating_sub(visible_h));
            let slice: Vec<_> = rows.into_iter().skip(top).take(visible_h).collect();
            f.render_widget(Paragraph::new(slice), chunks[1]);
        }
        KeysTab::Commands => {
            let rows: Vec<Line<'static>> = COMMAND_ITEMS
                .iter()
                .map(|(c, d)| {
                    Line::from(vec![
                        Span::styled(
                            format!(" {:<24}", c),
                            Style::default()
                                .fg(theme.c(&theme.gemini_color))
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled((*d).to_string(), Style::default().fg(theme.c(&theme.text))),
                    ])
                })
                .collect();
            let top = state.scroll.min(rows.len().saturating_sub(visible_h));
            let slice: Vec<_> = rows.into_iter().skip(top).take(visible_h).collect();
            f.render_widget(Paragraph::new(slice), chunks[1]);
        }
        KeysTab::Customize => {
            let mut rows = Vec::new();
            let sel0 = state.selected == 0;
            let lead0 = if sel0 { "▸ " } else { "  " };
            let st0 = if sel0 {
                Style::default()
                    .fg(theme.c(&theme.accent))
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme.c(&theme.text))
            };
            rows.push(Line::from(vec![
                Span::styled(format!(" {lead0}"), st0),
                Span::styled(format!("{:<26}", "Профиль хоткеев"), st0),
                Span::styled(
                    format!("‹ {} ›", cfg.keymap_profile.label()),
                    Style::default().fg(theme.c(&theme.text)),
                ),
            ]));
            for (idx, (id, label, _def)) in BINDABLE_ACTIONS.iter().enumerate() {
                let row_idx = idx + 1;
                let is_sel = state.selected == row_idx;
                let lead = if is_sel { "▸ " } else { "  " };
                let st = if is_sel {
                    Style::default()
                        .fg(theme.c(&theme.accent))
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme.c(&theme.text))
                };
                let val = cfg
                    .custom_keybinds
                    .get(*id)
                    .map(String::as_str)
                    .unwrap_or("По умолчанию");
                rows.push(Line::from(vec![
                    Span::styled(format!(" {lead}"), st),
                    Span::styled(format!("{:<26}", label), st),
                    Span::styled(
                        format!("‹ {val} ›"),
                        Style::default().fg(theme.c(&theme.text)),
                    ),
                ]));
            }
            f.render_widget(Paragraph::new(rows), chunks[1]);
        }
    }

    let hint = if state.active_tab == KeysTab::Customize {
        " Tab/1-3: раздел · ↑/↓: выбор · ←/→/Space: изменить бинд · Enter: сохранить · r: сброс · Esc: отмена"
    } else {
        " Tab/1-3: раздел · ↑/↓: прокрутка · Esc: закрыть"
    };
    f.render_widget(
        Paragraph::new(vec![
            Line::from(Span::styled(
                "─".repeat(chunks[2].width as usize),
                Style::default().fg(theme.c(&theme.border)),
            )),
            Line::from(Span::styled(
                truncate_chars(hint, chunks[2].width as usize),
                Style::default().fg(theme.c(&theme.muted)),
            )),
        ]),
        chunks[2],
    );
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let min_h = 15u16.min(r.height);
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

    #[test]
    fn test_parse_and_match_custom_key_combos() {
        assert_eq!(
            parse_key_combo("Ctrl+F"),
            Some((KeyModifiers::CONTROL, KeyCode::Char('f')))
        );
        assert_eq!(
            parse_key_combo("F5"),
            Some((KeyModifiers::NONE, KeyCode::F(5)))
        );
        assert_eq!(
            parse_key_combo("Alt+S"),
            Some((KeyModifiers::ALT, KeyCode::Char('s')))
        );

        let mut custom = HashMap::new();
        custom.insert("search".to_string(), "F3".to_string());
        custom.insert("diff".to_string(), "Ctrl+K".to_string());
        assert_eq!(
            match_custom_action(KeyEvent::new(KeyCode::F(3), KeyModifiers::NONE), &custom),
            Some("search")
        );
        assert_eq!(
            match_custom_action(
                KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL),
                &custom
            ),
            Some("diff")
        );
        // Exact modifiers required: Shift+F3 and Ctrl+Shift+K must not match.
        assert_eq!(
            match_custom_action(KeyEvent::new(KeyCode::F(3), KeyModifiers::SHIFT), &custom),
            None
        );
        assert_eq!(
            match_custom_action(
                KeyEvent::new(
                    KeyCode::Char('k'),
                    KeyModifiers::CONTROL | KeyModifiers::SHIFT
                ),
                &custom
            ),
            None
        );
        // Russian layout maps 'л' -> 'k'.
        assert_eq!(
            match_custom_action(
                KeyEvent::new(KeyCode::Char('л'), KeyModifiers::CONTROL),
                &custom
            ),
            Some("diff")
        );
    }

    #[test]
    fn test_keys_modal_scroll_clamping() {
        let mut st = KeysModalState::default();
        st.scroll_down(999);
        assert_eq!(st.scroll, SHORTCUT_ITEMS.len() - 1);
        st.scroll_up(999);
        assert_eq!(st.scroll, 0);

        st.set_tab(KeysTab::Commands);
        st.scroll_down(999);
        assert_eq!(st.scroll, COMMAND_ITEMS.len() - 1);

        st.set_tab(KeysTab::Customize);
        st.scroll_down(10);
        assert_eq!(st.scroll, 0);
    }
}
