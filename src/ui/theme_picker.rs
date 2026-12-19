use crate::theme::{Theme, ThemePreset};
use crate::types::truncate_chars;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemePickerTab {
    #[default]
    Presets,
    Colors,
    Markdown,
    Layout,
}

impl ThemePickerTab {
    pub fn next(&self) -> Self {
        match self {
            Self::Presets => Self::Colors,
            Self::Colors => Self::Markdown,
            Self::Markdown => Self::Layout,
            Self::Layout => Self::Presets,
        }
    }

    pub fn prev(&self) -> Self {
        match self {
            Self::Presets => Self::Layout,
            Self::Colors => Self::Presets,
            Self::Markdown => Self::Colors,
            Self::Layout => Self::Markdown,
        }
    }
}

#[derive(Debug, Default)]
pub struct ThemePickerState {
    pub open: bool,
    pub active_tab: ThemePickerTab,
    pub selected: usize,
    pub original: Option<Theme>,
    pub editing_hex: bool,
    pub hex_buf: String,
}

pub const PALETTE_SWATCHES: &[&str] = &[
    "#11131a", "#181b24", "#1c1d1c", "#1d1e1d", "#262826", "#2e3446", "#323433", "#3b4261",
    "#2b3b5b", "#384654", "#e2e8f0", "#d8d2be", "#ddd6c6", "#cbd5e1", "#94a3b8", "#7f8799",
    "#8b8779", "#8d8a80", "#7aa2f7", "#6ca6f5", "#5ea1f5", "#60a5fa", "#64c2d1", "#34d399",
    "#7fc8a9", "#6bc46d", "#c084fc", "#c5a3f5", "#fbbf24", "#e5c07b", "#b8956a", "#f87171",
    "#e06c75",
];

const COLOR_SLOTS: &[(&str, fn(&Theme) -> &str, fn(&mut Theme, String))] = &[
    ("Фон экрана (bg)", |t| &t.bg, |t, v| t.bg = v),
    (
        "Поверхность / ввод (surface)",
        |t| &t.surface,
        |t, v| t.surface = v,
    ),
    (
        "Рамки (border)",
        |t| &t.border,
        |t, v| {
            t.border = v.clone();
            t.code_border = v;
        },
    ),
    ("Основной текст (text)", |t| &t.text, |t, v| t.text = v),
    (
        "Вторичный текст (muted)",
        |t| &t.muted,
        |t, v| {
            t.muted = v.clone();
            t.tool_color = v;
        },
    ),
    (
        "Акцент / ссылки (accent)",
        |t| &t.accent,
        |t, v| {
            t.accent = v.clone();
            t.border_active = v;
        },
    ),
    (
        "Подсветка наведения (hover_bg)",
        |t| &t.hover_bg,
        |t, v| t.hover_bg = v,
    ),
    (
        "Выделение текста (selection_bg)",
        |t| &t.selection_bg,
        |t, v| t.selection_bg = v,
    ),
    (
        "Цвет inline-кода (code_fg)",
        |t| &t.code_fg,
        |t, v| t.code_fg = v,
    ),
    ("Фон кода (code_bg)", |t| &t.code_bg, |t, v| t.code_bg = v),
    (
        "Индикатор Gemini",
        |t| &t.gemini_color,
        |t, v| t.gemini_color = v,
    ),
    ("Индикатор GPT", |t| &t.gpt_color, |t, v| t.gpt_color = v),
    ("Успех / Safe (ok)", |t| &t.ok_color, |t, v| t.ok_color = v),
    (
        "Предупреждение / В работе (warn)",
        |t| &t.warn_color,
        |t, v| t.warn_color = v,
    ),
    ("Ошибка (err)", |t| &t.err_color, |t, v| t.err_color = v),
];

impl ThemePickerState {
    pub fn open_with(&mut self, current: &Theme) {
        self.open = true;
        self.original = Some(current.clone());
        self.editing_hex = false;
        self.hex_buf.clear();
        self.active_tab = match current.preset {
            ThemePreset::Codex => {
                self.selected = 1;
                ThemePickerTab::Presets
            }
            ThemePreset::Agy => {
                self.selected = 2;
                ThemePickerTab::Presets
            }
            _ => {
                self.selected = 0;
                ThemePickerTab::Presets
            }
        };
    }

    pub fn item_count(tab: ThemePickerTab) -> usize {
        match tab {
            ThemePickerTab::Presets => 3,
            ThemePickerTab::Colors => COLOR_SLOTS.len(),
            ThemePickerTab::Markdown => 4,
            ThemePickerTab::Layout => 5,
        }
    }

    pub fn set_tab(&mut self, tab: ThemePickerTab) {
        self.active_tab = tab;
        self.editing_hex = false;
        self.hex_buf.clear();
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

    pub fn current_color_value<'a>(&self, theme: &'a Theme) -> Option<&'a str> {
        if self.active_tab != ThemePickerTab::Colors {
            return None;
        }
        COLOR_SLOTS.get(self.selected).map(|(_, get, _)| get(theme))
    }

    pub fn apply_hex(&mut self, theme: &mut Theme) -> bool {
        if self.active_tab != ThemePickerTab::Colors {
            return false;
        }
        let raw = self.hex_buf.trim();
        let candidate = if !raw.starts_with('#')
            && raw.len() == 6
            && raw.chars().all(|c| c.is_ascii_hexdigit())
        {
            format!("#{raw}")
        } else {
            raw.to_string()
        };
        if crate::theme::parse_color(&candidate) == ratatui::style::Color::Reset
            && !candidate.eq_ignore_ascii_case("reset")
            && !candidate.eq_ignore_ascii_case("default")
        {
            return false;
        }
        if let Some((_, _, set)) = COLOR_SLOTS.get(self.selected) {
            set(theme, candidate);
            theme.preset = ThemePreset::Custom;
            theme.name = "Custom".to_string();
            theme.rebuild_cache();
            self.editing_hex = false;
            self.hex_buf.clear();
            return true;
        }
        false
    }

    pub fn cycle_selected(&mut self, theme: &mut Theme, forward: bool) {
        match self.active_tab {
            ThemePickerTab::Presets => {
                let target_idx = if forward {
                    self.selected
                } else {
                    self.selected
                };
                let preset = match target_idx {
                    1 => ThemePreset::Codex,
                    2 => ThemePreset::Agy,
                    _ => ThemePreset::Midnight,
                };
                *theme = Theme::from_preset(preset);
            }
            ThemePickerTab::Colors => {
                let Some((_, get, set)) = COLOR_SLOTS.get(self.selected) else {
                    return;
                };
                let cur = get(theme).to_ascii_lowercase();
                let pos = PALETTE_SWATCHES
                    .iter()
                    .position(|s| s.eq_ignore_ascii_case(&cur));
                let next_idx = match (pos, forward) {
                    (Some(i), true) => (i + 1) % PALETTE_SWATCHES.len(),
                    (Some(i), false) => {
                        if i == 0 {
                            PALETTE_SWATCHES.len() - 1
                        } else {
                            i - 1
                        }
                    }
                    (None, true) => 0,
                    (None, false) => PALETTE_SWATCHES.len() - 1,
                };
                set(theme, PALETTE_SWATCHES[next_idx].to_string());
                theme.preset = ThemePreset::Custom;
                theme.name = "Custom".to_string();
                theme.rebuild_cache();
            }
            ThemePickerTab::Markdown => {
                match self.selected {
                    0 => theme.inline_code_style = theme.inline_code_style.cycle(forward),
                    1 => theme.code_block_style = theme.code_block_style.cycle(forward),
                    2 => theme.table_style = theme.table_style.cycle(forward),
                    3 => theme.rounded_borders = !theme.rounded_borders,
                    _ => {}
                }
                theme.preset = ThemePreset::Custom;
                theme.name = "Custom".to_string();
            }
            ThemePickerTab::Layout => {
                match self.selected {
                    0 => theme.input_style = theme.input_style.cycle(forward),
                    1 => theme.user_msg_style = theme.user_msg_style.cycle(forward),
                    2 => theme.tool_style = theme.tool_style.cycle(forward),
                    3 => theme.status_layout = theme.status_layout.cycle(forward),
                    4 => theme.tasks_style = theme.tasks_style.cycle(forward),
                    _ => {}
                }
                theme.preset = ThemePreset::Custom;
                theme.name = "Custom".to_string();
            }
        }
    }
}

pub fn render_theme_picker_modal(f: &mut Frame, state: &ThemePickerState, theme: &Theme) {
    let area = centered_rect(82, 74, f.area());
    f.render_widget(Clear, area);

    let btype = if theme.rounded_borders {
        BorderType::Rounded
    } else {
        BorderType::Plain
    };
    let block = Block::default()
        .title(format!(" Тема и интерфейс · [{}] ", theme.name))
        .borders(Borders::ALL)
        .border_type(btype)
        .border_style(Style::default().fg(theme.c(&theme.accent)))
        .style(Style::default().bg(theme.c(&theme.surface)));

    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.height < 6 || inner.width < 24 {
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
        (ThemePickerTab::Presets, "1. Пресеты"),
        (ThemePickerTab::Colors, "2. Цвета"),
        (ThemePickerTab::Markdown, "3. Блоки MD"),
        (ThemePickerTab::Layout, "4. Интерфейс"),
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

    let rows: Vec<Line<'static>> = match state.active_tab {
        ThemePickerTab::Presets => {
            let presets = [
                (
                    "Midnight Minimal",
                    "Тёмно-синий стиль duo с обтекаемыми полосами",
                    ThemePreset::Midnight,
                ),
                (
                    "Codex",
                    "Графитовый фон, кремовый текст, полосы ввода, статус слева",
                    ThemePreset::Codex,
                ),
                (
                    "AGY",
                    "Угольный фон, разделители ──, синий код без плашек, статус справа",
                    ThemePreset::Agy,
                ),
            ];
            presets
                .iter()
                .enumerate()
                .map(|(i, (name, desc, p))| {
                    let is_sel = i == state.selected;
                    let mark = if theme.preset == *p { "✓ " } else { "  " };
                    let lead = if is_sel { "▸ " } else { "  " };
                    let st = if is_sel {
                        Style::default()
                            .fg(theme.c(&theme.accent))
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(theme.c(&theme.text))
                    };
                    Line::from(vec![
                        Span::styled(format!(" {lead}{mark}"), st),
                        Span::styled(format!("{name:<18}"), st),
                        Span::styled(
                            truncate_chars(desc, chunks[1].width.saturating_sub(24) as usize),
                            Style::default().fg(theme.c(&theme.muted)),
                        ),
                    ])
                })
                .collect()
        }
        ThemePickerTab::Colors => {
            let visible_h = chunks[1].height as usize;
            let start = if state.selected >= visible_h {
                state.selected + 1 - visible_h
            } else {
                0
            };
            COLOR_SLOTS
                .iter()
                .enumerate()
                .skip(start)
                .take(visible_h)
                .map(|(i, (label, get, _))| {
                    let is_sel = i == state.selected;
                    let val = get(theme);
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
                        Span::styled(format!("{:<32}", truncate_chars(label, 31)), name_st),
                        Span::styled("██ ", Style::default().fg(theme.c(val))),
                        Span::styled(val.to_string(), Style::default().fg(theme.c(&theme.muted))),
                    ])
                })
                .collect()
        }
        ThemePickerTab::Markdown => {
            let items = [
                ("Inline-код (`code`)", theme.inline_code_style.label()),
                ("Блоки кода (```)", theme.code_block_style.label()),
                ("Таблицы (| a | b |)", theme.table_style.label()),
                (
                    "Скруглённые углы",
                    if theme.rounded_borders {
                        "Да"
                    } else {
                        "Прямые"
                    },
                ),
            ];
            render_kv_rows(&items, state.selected, theme)
        }
        ThemePickerTab::Layout => {
            let items = [
                ("Поле ввода", theme.input_style.label()),
                ("Сообщения пользователя", theme.user_msg_style.label()),
                ("Шаги инструментов", theme.tool_style.label()),
                ("Статусная строка", theme.status_layout.label()),
                ("Панель tasks", theme.tasks_style.label()),
            ];
            render_kv_rows(&items, state.selected, theme)
        }
    };

    f.render_widget(Paragraph::new(rows), chunks[1]);

    let footer_line = if state.editing_hex {
        Line::from(vec![
            Span::styled(
                " #HEX / имя цвета: ",
                Style::default()
                    .fg(theme.c(&theme.accent))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                state.hex_buf.clone(),
                Style::default().fg(theme.c(&theme.text)),
            ),
            Span::styled(
                "  (Enter — применить, Esc — назад)",
                Style::default().fg(theme.c(&theme.muted)),
            ),
        ])
    } else {
        let hint = if state.active_tab == ThemePickerTab::Colors {
            " Tab/1-4: раздел · ↑/↓: выбор · ←/→: палитра · e: #hex · Enter: сохранить · Esc: отмена"
        } else if state.active_tab == ThemePickerTab::Presets {
            " Tab/1-4: раздел · ↑/↓/Space: примерить пресет · Enter: сохранить · Esc: отмена"
        } else {
            " Tab/1-4: раздел · ↑/↓: выбор · ←/→/Space: переключить · Enter: сохранить · Esc: отмена"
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

fn render_kv_rows(items: &[(&str, &str)], selected: usize, theme: &Theme) -> Vec<Line<'static>> {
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
                Span::styled(format!("{label:<28}"), name_st),
                Span::styled(
                    format!("‹ {val} ›"),
                    Style::default().fg(theme.c(&theme.text)),
                ),
            ])
        })
        .collect()
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let min_h = 14u16.min(r.height);
    let min_w = 50u16.min(r.width);
    let target_h = (r.height * percent_y / 100).max(min_h);
    let target_w = (r.width * percent_x / 100).max(min_w);
    let y = r.y + r.height.saturating_sub(target_h) / 2;
    let x = r.x + r.width.saturating_sub(target_w) / 2;
    Rect::new(x, y, target_w, target_h)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{InlineCodeStyle, InputBoxStyle};

    #[test]
    fn test_theme_picker_presets_swatches_and_layouts() {
        let mut theme = Theme::default();
        let mut st = ThemePickerState::default();
        st.open_with(&theme);
        assert!(st.open);

        // Apply AGY preset
        st.selected = 2;
        st.cycle_selected(&mut theme, true);
        assert_eq!(theme.preset, ThemePreset::Agy);
        assert_eq!(theme.input_style, InputBoxStyle::Dividers);

        // Cycle a color swatch
        st.set_tab(ThemePickerTab::Colors);
        st.selected = 0;
        let orig_bg = theme.bg.clone();
        st.cycle_selected(&mut theme, true);
        assert_ne!(theme.bg, orig_bg);
        assert_eq!(theme.preset, ThemePreset::Custom);

        // Custom #hex edit
        st.hex_buf = "123456".to_string();
        assert!(st.apply_hex(&mut theme));
        assert_eq!(theme.bg, "#123456");

        // Toggle Markdown option
        st.set_tab(ThemePickerTab::Markdown);
        st.selected = 0;
        let before_code = theme.inline_code_style;
        st.cycle_selected(&mut theme, true);
        assert_ne!(theme.inline_code_style, before_code);
        assert_eq!(theme.inline_code_style, InlineCodeStyle::Pill);
    }
}
