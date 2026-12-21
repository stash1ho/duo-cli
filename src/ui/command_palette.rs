use crate::actions::{
    action_availability, effective_primary_key, fuzzy_score_action, ActionContextSnapshot,
    ActionId, ACTIONS,
};
use crate::config::AppConfig;
use crate::theme::Theme;
use crate::types::truncate_chars;
use crate::ui::chrome::{footer_line, hairline, key_cap, modal_block, modal_rect};
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;
use std::collections::VecDeque;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone)]
pub struct PaletteItem {
    pub id: ActionId,
    pub is_recent: bool,
    pub score: i32,
}

#[derive(Debug, Default)]
pub struct CommandPaletteState {
    pub open: bool,
    pub query: String,
    pub selected: usize,
}

impl CommandPaletteState {
    pub fn open(&mut self) {
        self.open = true;
        self.query.clear();
        self.selected = 0;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.selected = 0;
    }

    pub fn filtered(
        &self,
        cfg: &AppConfig,
        recent: &VecDeque<ActionId>,
        ctx: &ActionContextSnapshot,
    ) -> Vec<PaletteItem> {
        let q = self.query.trim();
        let mut items: Vec<PaletteItem> = Vec::with_capacity(ACTIONS.len());
        for spec in ACTIONS {
            let eff_key = effective_primary_key(spec.id, cfg.keymap_profile, &cfg.custom_keybinds);
            let recent_pos = recent.iter().position(|&r| r == spec.id);
            let score = if q.is_empty() {
                let avail_bonus = if action_availability(spec.id, ctx).is_enabled() {
                    100
                } else {
                    0
                };
                let recent_bonus = recent_pos.map_or(0, |p| 200 - (p as i32) * 10);
                avail_bonus + recent_bonus
            } else {
                let Some(base) = fuzzy_score_action(spec, q, eff_key.as_deref()) else {
                    continue;
                };
                let recent_bonus = recent_pos.map_or(0, |p| 18 - (p as i32) * 2);
                base + recent_bonus
            };
            items.push(PaletteItem {
                id: spec.id,
                is_recent: recent_pos.is_some(),
                score,
            });
        }

        if q.is_empty() {
            items.sort_by(|a, b| {
                b.score
                    .cmp(&a.score)
                    .then_with(|| a.id.spec().title.cmp(b.id.spec().title))
            });
        } else {
            items.sort_by(|a, b| {
                b.score
                    .cmp(&a.score)
                    .then_with(|| a.id.spec().title.cmp(b.id.spec().title))
            });
        }
        items
    }

    pub fn move_up(&mut self, len: usize) {
        if len == 0 {
            self.selected = 0;
        } else if self.selected == 0 {
            self.selected = len - 1;
        } else {
            self.selected -= 1;
        }
    }

    pub fn move_down(&mut self, len: usize) {
        if len == 0 {
            self.selected = 0;
        } else {
            self.selected = (self.selected + 1) % len;
        }
    }

    pub fn current_action(
        &self,
        cfg: &AppConfig,
        recent: &VecDeque<ActionId>,
        ctx: &ActionContextSnapshot,
    ) -> Option<ActionId> {
        let items = self.filtered(cfg, recent, ctx);
        items
            .get(self.selected.min(items.len().saturating_sub(1)))
            .map(|i| i.id)
    }
}

pub fn render_command_palette(
    f: &mut Frame,
    state: &CommandPaletteState,
    cfg: &AppConfig,
    recent: &VecDeque<ActionId>,
    ctx: &ActionContextSnapshot,
    theme: &Theme,
) {
    let area = modal_rect(f.area(), 74, 72, 42, 10, 96, 26);
    f.render_widget(Clear, area);

    let items = state.filtered(cfg, recent, ctx);
    let title = format!("Палитра команд ({}/{})", items.len(), ACTIONS.len());
    let block = modal_block(title, theme);
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.width < 20 || inner.height < 5 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Min(1),
            Constraint::Length(2),
        ])
        .split(inner);

    // Search row with live cursor
    let prompt_prefix = " ▸ ";
    let query_display = if state.query.is_empty() {
        Span::styled(
            "Поиск на русском, English или /команда...",
            Style::default().fg(theme.c(&theme.muted)),
        )
    } else {
        Span::styled(
            state.query.clone(),
            Style::default()
                .fg(theme.c(&theme.text))
                .add_modifier(Modifier::BOLD),
        )
    };
    f.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                Span::styled(
                    prompt_prefix,
                    Style::default()
                        .fg(theme.c(&theme.accent))
                        .add_modifier(Modifier::BOLD),
                ),
                query_display,
            ]),
            hairline(chunks[0].width, theme),
        ]),
        chunks[0],
    );

    let cx = (chunks[0].x + prompt_prefix.width() as u16 + state.query.width() as u16)
        .min(chunks[0].x + chunks[0].width.saturating_sub(1));
    f.set_cursor_position((cx, chunks[0].y));

    // Scrollable action list
    let visible_h = chunks[1].height as usize;
    let selected = state.selected.min(items.len().saturating_sub(1));
    let scroll_top = if selected >= visible_h {
        selected + 1 - visible_h
    } else {
        0
    };

    let row_w = chunks[1].width as usize;
    let show_desc = row_w >= 72;
    let mut lines = Vec::with_capacity(visible_h.max(1));

    if items.is_empty() {
        lines.push(Line::from(Span::styled(
            "  Ничего не найдено. Попробуйте другой запрос.",
            Style::default().fg(theme.c(&theme.muted)),
        )));
    } else {
        for (idx, item) in items.iter().enumerate().skip(scroll_top).take(visible_h) {
            let spec = item.id.spec();
            let avail = action_availability(item.id, ctx);
            let enabled = avail.is_enabled();
            let is_sel = idx == selected;
            let eff_key = effective_primary_key(item.id, cfg.keymap_profile, &cfg.custom_keybinds);
            let bg = if is_sel {
                theme.c(&theme.hover_bg)
            } else {
                theme.c(&theme.surface)
            };
            let lead = if is_sel { "▸" } else { " " };
            let recent_mark = if item.is_recent { "★" } else { " " };
            let cat_raw = format!("[{}]", spec.category.short_label());
            let cat_pad = 8usize.saturating_sub(cat_raw.width());
            let cat_tag = format!("{cat_raw}{}", " ".repeat(cat_pad));

            let right_text = eff_key.as_deref().unwrap_or("");
            let slash_text = spec.slash_command.unwrap_or("");
            let right_reserve = if right_text.is_empty() {
                1
            } else {
                right_text.width() + 3
            };
            // " " + lead(1) + recent(1) + " " + cat_tag + " "
            let left_fixed = 5 + cat_tag.width();
            let mid_avail = row_w.saturating_sub(left_fixed + right_reserve);

            let title_col_target = if show_desc {
                34.min(mid_avail)
            } else {
                mid_avail
            };
            let title_str = truncate_chars(spec.title, title_col_target);
            let title_pad = title_col_target.saturating_sub(title_str.width());
            let mut rem = mid_avail.saturating_sub(title_str.width() + title_pad);

            let extra = if let Some(reason) = avail.disabled_reason() {
                let r = format!(" — {reason}");
                let trimmed = truncate_chars(&r, rem);
                rem = rem.saturating_sub(trimmed.width());
                (
                    trimmed,
                    Style::default().fg(theme.c(&theme.warn_color)).bg(bg),
                )
            } else if show_desc && !slash_text.is_empty() && rem >= slash_text.width() + 2 {
                let s = format!("  {slash_text}");
                rem = rem.saturating_sub(s.width());
                (s, Style::default().fg(theme.c(&theme.muted)).bg(bg))
            } else {
                (String::new(), Style::default().bg(bg))
            };

            let title_style = if !enabled {
                Style::default().fg(theme.c(&theme.muted)).bg(bg)
            } else if is_sel {
                Style::default()
                    .fg(theme.c(&theme.text))
                    .bg(bg)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme.c(&theme.text)).bg(bg)
            };

            let mut spans = vec![
                Span::styled(
                    format!(" {lead}"),
                    Style::default()
                        .fg(if is_sel {
                            theme.c(&theme.accent)
                        } else {
                            theme.c(&theme.muted)
                        })
                        .bg(bg)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{recent_mark} "),
                    Style::default()
                        .fg(if item.is_recent {
                            theme.c(&theme.warn_color)
                        } else {
                            theme.c(&theme.muted)
                        })
                        .bg(bg),
                ),
                Span::styled(
                    format!("{cat_tag} "),
                    Style::default().fg(theme.c(&theme.muted)).bg(bg),
                ),
                Span::styled(title_str, title_style),
                Span::styled(" ".repeat(title_pad), Style::default().bg(bg)),
                Span::styled(extra.0, extra.1),
                Span::styled(" ".repeat(rem), Style::default().bg(bg)),
            ];

            if !right_text.is_empty() {
                spans.push(key_cap(right_text, theme, is_sel && enabled));
                spans.push(Span::styled(" ", Style::default().bg(bg)));
            } else {
                spans.push(Span::styled(" ", Style::default().bg(bg)));
            }

            lines.push(Line::from(spans));
        }
    }

    f.render_widget(Paragraph::new(lines), chunks[1]);

    let footer_hint = if items.len() > visible_h {
        format!(
            "↑/↓: выбор ({}/{}) · Enter: выполнить · Backspace: стереть · Esc: закрыть",
            selected + 1,
            items.len()
        )
    } else {
        "↑/↓: выбор · Enter: выполнить · ★ недавние · EN/RU поиск · Esc: закрыть".to_string()
    };
    f.render_widget(
        Paragraph::new(vec![
            hairline(chunks[2].width, theme),
            footer_line(&footer_hint, chunks[2].width, theme),
        ]),
        chunks[2],
    );
}
