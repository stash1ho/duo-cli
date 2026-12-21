use crate::actions::{
    effective_all_keys, effective_primary_key, format_key_stroke, fuzzy_score_action,
    is_customized, ActionId, BindingConflict, KeyStroke, ACTIONS,
};
use crate::config::{AppConfig, KeymapProfile};
use crate::theme::Theme;
use crate::types::truncate_chars;
use crate::ui::chrome::{footer_line, hairline, key_cap, modal_block, modal_rect, tab_strip};
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;
use std::collections::HashMap;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeysTab {
    #[default]
    Actions,
    Commands,
    Guide,
}

impl KeysTab {
    pub fn next(&self) -> Self {
        match self {
            Self::Actions => Self::Commands,
            Self::Commands => Self::Guide,
            Self::Guide => Self::Actions,
        }
    }

    pub fn prev(&self) -> Self {
        match self {
            Self::Actions => Self::Guide,
            Self::Commands => Self::Actions,
            Self::Guide => Self::Commands,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PendingConflict {
    pub target: ActionId,
    pub stroke: KeyStroke,
    pub conflict: BindingConflict,
}

#[derive(Debug, Default)]
pub struct KeysModalState {
    pub open: bool,
    pub active_tab: KeysTab,
    pub selected: usize,
    pub scroll: usize,
    pub search_query: String,
    pub searching: bool,
    pub capturing: bool,
    pub capture_error: Option<String>,
    pub pending_conflict: Option<PendingConflict>,
    pub original_profile: Option<KeymapProfile>,
    pub original_custom: Option<HashMap<String, String>>,
}

const GUIDE_ITEMS: &[(&str, &str)] = &[
    (
        "Esc",
        "Шаг назад: выделение → поиск → генерация → Bash → очередь",
    ),
    (
        "Ctrl+C",
        "Копировать выделение; закрыть окно; стоп; 2× — выход",
    ),
    ("Ctrl+Q / F10", "Немедленный выход с сохранением истории"),
    ("Enter", "Отправить запрос"),
    ("Alt+Enter / Shift+Enter", "Перевод строки"),
    ("Ctrl+J", "Перевод строки"),
    ("Ctrl+A", "В начало строки ввода"),
    ("Ctrl+E", "В конец строки ввода"),
    ("Ctrl+W", "Удалить слово слева"),
    ("Alt+Backspace", "Удалить слово слева"),
    ("Alt+B", "Слово влево"),
    ("Alt+F", "Слово вправо"),
    ("Ctrl+U", "Удалить до начала строки"),
    ("Ctrl+K", "Удалить до конца строки"),
    ("Ctrl+X", "Вырезать выделенный текст"),
    ("PgUp / PgDn / Ctrl+↑↓", "Прокрутка ленты сообщений"),
    ("Alt+J", "Прокрутка вниз в VimLite"),
    ("Alt+K", "Прокрутка вверх в VimLite"),
    ("Alt+G", "В начало ленты в VimLite"),
    ("Alt+Shift+G", "В конец ленты в VimLite"),
    ("!", "Быстрый вход в режим BASH на пустой строке ввода"),
    ("?", "Открыть это меню клавиш на пустой строке ввода"),
    ("/ и @", "Автодополнение slash-команд и путей к файлам"),
    (
        "y / д  и  n / н",
        "Единое подтверждение/отмена (чаты, разрешения, планы)",
    ),
];

// Keep row counts stable while a user changes bindings in another tab.
// Ctrl+X with a selection has priority over the registry.
fn guide_label<'a>(key: &'a str, cfg: &AppConfig) -> &'a str {
    if key != "Ctrl+X"
        && crate::actions::parse_key_combo(key)
            .is_some_and(|k| crate::actions::custom_owner(k, &cfg.custom_keybinds).is_some())
    {
        "Переназначено"
    } else {
        key
    }
}

impl KeysModalState {
    pub fn open_with(&mut self, cfg: &AppConfig) {
        self.open = true;
        self.active_tab = KeysTab::Actions;
        self.selected = 0;
        self.scroll = 0;
        self.search_query.clear();
        self.searching = false;
        self.capturing = false;
        self.capture_error = None;
        self.pending_conflict = None;
        self.original_profile = Some(cfg.keymap_profile);
        self.original_custom = Some(cfg.custom_keybinds.clone());
    }

    pub fn is_capturing(&self) -> bool {
        self.capturing || self.pending_conflict.is_some()
    }

    pub fn set_tab(&mut self, tab: KeysTab) {
        self.active_tab = tab;
        self.scroll = 0;
        self.selected = 0;
        self.searching = false;
        self.capturing = false;
        self.capture_error = None;
        self.pending_conflict = None;
    }

    pub fn filtered_actions(&self, cfg: &AppConfig) -> Vec<ActionId> {
        let q = self.search_query.trim();
        let mut out: Vec<(i32, ActionId)> = Vec::with_capacity(ACTIONS.len());
        for spec in ACTIONS {
            let eff = effective_primary_key(spec.id, cfg.keymap_profile, &cfg.custom_keybinds);
            if q.is_empty() {
                out.push((0, spec.id));
            } else if let Some(score) = fuzzy_score_action(spec, q, eff.as_deref()) {
                out.push((score, spec.id));
            }
        }
        if !q.is_empty() {
            out.sort_by_key(|a| std::cmp::Reverse(a.0));
        }
        out.into_iter().map(|(_, id)| id).collect()
    }

    pub fn selected_action(&self, cfg: &AppConfig) -> Option<ActionId> {
        let list = self.filtered_actions(cfg);
        list.get(self.selected.min(list.len().saturating_sub(1)))
            .copied()
    }

    pub fn command_count() -> usize {
        ACTIONS.iter().filter(|a| a.slash_command.is_some()).count()
    }

    fn max_scroll(&self) -> usize {
        match self.active_tab {
            KeysTab::Actions => ACTIONS.len().saturating_sub(1),
            KeysTab::Commands => Self::command_count().saturating_sub(1),
            KeysTab::Guide => GUIDE_ITEMS.len().saturating_sub(1),
        }
    }

    pub fn move_up(&mut self, len: usize) {
        match self.active_tab {
            KeysTab::Actions => {
                if len == 0 {
                    self.selected = 0;
                } else if self.selected == 0 {
                    self.selected = len - 1;
                } else {
                    self.selected -= 1;
                }
            }
            KeysTab::Commands | KeysTab::Guide => self.scroll_up(1),
        }
    }

    pub fn move_down(&mut self, len: usize) {
        match self.active_tab {
            KeysTab::Actions => {
                if len == 0 {
                    self.selected = 0;
                } else {
                    self.selected = (self.selected + 1) % len;
                }
            }
            KeysTab::Commands | KeysTab::Guide => self.scroll_down(1),
        }
    }

    pub fn scroll_up(&mut self, n: usize) {
        self.scroll = self.scroll.saturating_sub(n);
    }

    pub fn scroll_down(&mut self, n: usize) {
        self.scroll = (self.scroll + n).min(self.max_scroll());
    }
}

pub fn render_keys_modal(f: &mut Frame, state: &KeysModalState, cfg: &AppConfig, theme: &Theme) {
    let area = modal_rect(f.area(), 86, 84, 48, 12, 118, 34);
    f.render_widget(Clear, area);

    let title = format!(
        "Клавиши и команды · Профиль: {}",
        cfg.keymap_profile.short_label()
    );
    let block = modal_block(title, theme);
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.width < 28 || inner.height < 6 {
        return;
    }

    let extra_banner = if state.capturing || state.pending_conflict.is_some() {
        2
    } else if state.active_tab == KeysTab::Actions {
        1
    } else {
        0
    };

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Length(extra_banner),
            Constraint::Min(2),
            Constraint::Length(2),
        ])
        .split(inner);

    let tabs = [
        (state.active_tab == KeysTab::Actions, "1 Действия"),
        (state.active_tab == KeysTab::Commands, "2 Slash-команды"),
        (state.active_tab == KeysTab::Guide, "3 Навигация и ввод"),
    ];
    f.render_widget(
        Paragraph::new(vec![
            tab_strip(&tabs, chunks[0].width, theme),
            hairline(chunks[0].width, theme),
        ]),
        chunks[0],
    );

    if extra_banner > 0 {
        let banner_lines = if let Some(ref conflict) = state.pending_conflict {
            vec![
                Line::from(vec![
                    Span::styled(
                        " ⚠ Конфликт: ",
                        Style::default()
                            .fg(theme.c(&theme.warn_color))
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!(
                            "{} уже занято {}",
                            format_key_stroke(conflict.stroke),
                            conflict.conflict.label()
                        ),
                        Style::default().fg(theme.c(&theme.text)),
                    ),
                ]),
                Line::from(Span::styled(
                    "   Enter — переназначить и сохранить · Esc — отменить",
                    Style::default().fg(theme.c(&theme.muted)),
                )),
            ]
        } else if state.capturing {
            let err_line = state
                .capture_error
                .as_deref()
                .unwrap_or("Нажмите Ctrl/Alt+клавишу или F1–F12 · Esc — отмена");
            let err_color = if state.capture_error.is_some() {
                theme.c(&theme.err_color)
            } else {
                theme.c(&theme.muted)
            };
            let target_name = state
                .selected_action(cfg)
                .map(|id| id.spec().title)
                .unwrap_or("действие");
            vec![
                Line::from(vec![
                    Span::styled(
                        " ● Запись клавиши для ",
                        Style::default()
                            .fg(theme.c(&theme.accent))
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!("«{target_name}»"),
                        Style::default()
                            .fg(theme.c(&theme.text))
                            .add_modifier(Modifier::BOLD),
                    ),
                ]),
                Line::from(Span::styled(
                    format!(
                        "   {}",
                        truncate_chars(err_line, chunks[1].width.saturating_sub(4) as usize)
                    ),
                    Style::default().fg(err_color),
                )),
            ]
        } else {
            let filter_span = if state.search_query.is_empty() && !state.searching {
                Span::styled(
                    "Нажмите / для поиска действия...",
                    Style::default().fg(theme.c(&theme.muted)),
                )
            } else {
                Span::styled(
                    format!(
                        "{}{}",
                        state.search_query,
                        if state.searching { "▏" } else { "" }
                    ),
                    Style::default().fg(theme.c(&theme.text)),
                )
            };
            vec![Line::from(vec![
                Span::styled(
                    " / ",
                    Style::default()
                        .fg(theme.c(&theme.accent))
                        .add_modifier(Modifier::BOLD),
                ),
                filter_span,
            ])]
        };
        if state.searching || (!state.capturing && state.pending_conflict.is_none()) {
            super::components::search(
                f,
                super::components::row(chunks[1], 0),
                "/",
                &state.search_query,
                "Поиск действия",
                state.searching,
                theme,
            );
        } else {
            f.render_widget(Paragraph::new(banner_lines), chunks[1]);
        }
    }

    let visible_h = chunks[2].height as usize;
    let body_w = chunks[2].width as usize;

    let lines = match state.active_tab {
        KeysTab::Actions => {
            let list = state.filtered_actions(cfg);
            let sel = state.selected.min(list.len().saturating_sub(1));
            let top = if sel >= visible_h {
                sel + 1 - visible_h
            } else {
                0
            };
            let mut out = Vec::with_capacity(visible_h.max(1));
            if list.is_empty() {
                out.push(Line::from(Span::styled(
                    "  Ничего не найдено.",
                    Style::default().fg(theme.c(&theme.muted)),
                )));
            } else {
                for (idx, id) in list.iter().enumerate().skip(top).take(visible_h) {
                    let spec = id.spec();
                    let is_sel = idx == sel;
                    let custom = is_customized(*id, &cfg.custom_keybinds);
                    let keys = effective_all_keys(*id, cfg.keymap_profile, &cfg.custom_keybinds);
                    let eff = if keys.is_empty() {
                        "—".to_string()
                    } else {
                        keys.join(" / ")
                    };
                    let bg = if is_sel {
                        theme.c(&theme.selection_bg)
                    } else {
                        theme.c(&theme.surface)
                    };
                    let key_label = if custom { format!("{eff} *") } else { eff };
                    let right_w = key_label.width() + 3;
                    let cat_raw = spec.category.short_label().to_owned();
                    let cat_pad = 8usize.saturating_sub(cat_raw.width());
                    let cat_str = format!("{cat_raw}{}", " ".repeat(cat_pad));
                    let slash_str = spec.slash_command.unwrap_or("");
                    let lead_w = 3 + cat_str.width() + 1;
                    let mid_cap = body_w.saturating_sub(lead_w + right_w);
                    let show_slash = !slash_str.is_empty() && body_w >= 72 && mid_cap > 46;
                    let title_cap = if show_slash { 36.min(mid_cap) } else { mid_cap };
                    let title = truncate_chars(spec.title, title_cap);
                    let title_pad = title_cap.saturating_sub(title.width());
                    let mut rem = mid_cap.saturating_sub(title.width() + title_pad);
                    let slash_pad = if show_slash && rem >= slash_str.width() + 2 {
                        rem = rem.saturating_sub(slash_str.width() + 2);
                        format!("  {slash_str}")
                    } else {
                        String::new()
                    };
                    let mut spans = vec![
                        Span::styled(
                            if is_sel { " ▸ " } else { "   " },
                            Style::default()
                                .fg(theme.c(&theme.accent))
                                .bg(bg)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            format!("{cat_str} "),
                            Style::default().fg(theme.c(&theme.muted)).bg(bg),
                        ),
                        Span::styled(
                            title,
                            Style::default()
                                .fg(if spec.rebindable {
                                    theme.c(&theme.text)
                                } else {
                                    theme.c(&theme.muted)
                                })
                                .bg(bg)
                                .add_modifier(if is_sel {
                                    Modifier::BOLD
                                } else {
                                    Modifier::empty()
                                }),
                        ),
                        Span::styled(" ".repeat(title_pad), Style::default().bg(bg)),
                        Span::styled(slash_pad, Style::default().fg(theme.c(&theme.muted)).bg(bg)),
                        Span::styled(" ".repeat(rem), Style::default().bg(bg)),
                    ];
                    spans.push(key_cap(&key_label, theme, custom || is_sel));
                    spans.push(Span::styled(" ", Style::default().bg(bg)));
                    out.push(Line::from(spans));
                }
            }
            out
        }
        KeysTab::Commands => ACTIONS
            .iter()
            .filter_map(|a| a.slash_command.map(|cmd| (cmd, a)))
            .skip(state.scroll)
            .take(visible_h)
            .map(|(cmd, spec)| {
                let eff = effective_primary_key(spec.id, cfg.keymap_profile, &cfg.custom_keybinds)
                    .unwrap_or_default();
                let desc_cap = body_w.saturating_sub(24 + eff.width());
                Line::from(vec![
                    Span::styled(
                        format!(" {cmd:<16}"),
                        Style::default()
                            .fg(theme.c(&theme.accent))
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        truncate_chars(spec.description, desc_cap),
                        Style::default().fg(theme.c(&theme.text)),
                    ),
                    Span::styled(
                        if eff.is_empty() {
                            String::new()
                        } else {
                            format!("  [{eff}]")
                        },
                        Style::default().fg(theme.c(&theme.muted)),
                    ),
                ])
            })
            .collect(),
        KeysTab::Guide => GUIDE_ITEMS
            .iter()
            .skip(state.scroll)
            .take(visible_h)
            .map(|(k, desc)| {
                let k = guide_label(k, cfg);
                let desc_cap = body_w.saturating_sub(26);
                Line::from(vec![
                    Span::styled(
                        format!(" {k:<24}"),
                        Style::default()
                            .fg(theme.c(&theme.accent))
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        truncate_chars(desc, desc_cap),
                        Style::default().fg(theme.c(&theme.text)),
                    ),
                ])
            })
            .collect(),
    };

    f.render_widget(Paragraph::new(lines), chunks[2]);

    let hint = match state.active_tab {
        KeysTab::Actions if state.searching => "Введите запрос · Enter: готово · Esc: очистить",
        KeysTab::Actions if state.pending_conflict.is_some() => {
            "Enter: заменить конфликт · Esc: отменить"
        }
        KeysTab::Actions if state.capturing => "Нажмите новое сочетание · Esc: отменить",
        KeysTab::Actions => "Enter Назначить   / Поиск   p Профиль   Del Сброс   r Все   Esc Назад",
        KeysTab::Commands | KeysTab::Guide => {
            "↑/↓/PgUp/PgDn: прокрутка · 1-3/Tab: вкладки · q/Esc: закрыть"
        }
    };
    f.render_widget(
        Paragraph::new(vec![
            hairline(chunks[3].width, theme),
            footer_line(hint, chunks[3].width, theme),
        ]),
        chunks[3],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guide_hides_displaced_editor_bindings() {
        let mut cfg = AppConfig::default();
        cfg.custom_keybinds.insert("diff".into(), "Ctrl+A".into());
        assert_eq!(guide_label("Ctrl+A", &cfg), "Переназначено");
        assert_eq!(guide_label("Ctrl+E", &cfg), "Ctrl+E");
    }

    #[test]
    fn test_keys_modal_scroll_clamping() {
        let mut st = KeysModalState::default();
        st.set_tab(KeysTab::Commands);
        st.scroll_down(999);
        assert_eq!(st.scroll, KeysModalState::command_count().saturating_sub(1));
        st.scroll_up(999);
        assert_eq!(st.scroll, 0);

        st.set_tab(KeysTab::Guide);
        st.scroll_down(999);
        assert_eq!(st.scroll, GUIDE_ITEMS.len() - 1);
    }
}
