use crate::actions::{effective_primary_key, ActionId};
use crate::types::{truncate_chars, ChatMode, SafetyMode};
use crate::ui::chrome::key_cap;
use crate::ui::view::UiView;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

/// Minimalist welcome screen rendered inside the chat feed when a conversation is empty.
/// Gracefully adapts to full (`>= 90x22`), compact (`>= 60x14`), and micro (`< 60` or `< 14`).
pub fn render_welcome(f: &mut Frame, area: Rect, view: &UiView<'_>) {
    if area.width < 12 || area.height < 3 {
        return;
    }

    let theme = view.theme;
    let bg = theme.c(&theme.bg);
    let fg = theme.c(&theme.text);
    let muted = theme.c(&theme.muted);
    let accent = theme.c(&theme.accent);
    let border = theme.c(&theme.border);

    let mode_color = match view.mode {
        ChatMode::Gemini => theme.c(&theme.gemini_color),
        ChatMode::Gpt => theme.c(&theme.gpt_color),
        ChatMode::Orch => theme.c(&theme.orch_color),
    };
    let safety_color = match view.safety {
        SafetyMode::Plan => theme.c(&theme.accent),
        SafetyMode::Safe => theme.c(&theme.ok_color),
        SafetyMode::Auto => theme.c(&theme.warn_color),
    };

    let key = |id: ActionId| -> String {
        effective_primary_key(id, view.config.keymap_profile, &view.config.custom_keybinds)
            .unwrap_or_else(|| "—".to_string())
    };

    let mut lines: Vec<Line<'static>> = Vec::new();
    let max_w = area.width.saturating_sub(4) as usize;

    if area.width >= 60 && area.height >= 12 {
        lines.push(Line::from(vec![
            Span::styled(
                "✦  ",
                Style::default()
                    .fg(theme.c(&theme.gemini_color))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "d u o",
                Style::default().fg(fg).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "  ◈",
                Style::default()
                    .fg(theme.c(&theme.gpt_color))
                    .add_modifier(Modifier::BOLD),
            ),
        ]));
        lines.push(Line::from(Span::styled(
            "Терминальный оркестратор для Gemini и OpenAI Codex",
            Style::default().fg(muted),
        )));
        lines.push(Line::from(""));

        let mode_label = match view.mode {
            ChatMode::Gemini => "Gemini (agy)".to_string(),
            ChatMode::Gpt => "GPT (codex)".to_string(),
            ChatMode::Orch => format!("Orch · {}", view.orch_dir.label()),
        };
        let active_models = format!(
            "{}  /  {}",
            truncate_chars(&view.config.agy_model, 24),
            truncate_chars(&view.config.codex_model, 22)
        );
        lines.push(Line::from(vec![
            Span::styled("Режим: ", Style::default().fg(muted)),
            Span::styled(
                mode_label,
                Style::default().fg(mode_color).add_modifier(Modifier::BOLD),
            ),
            Span::styled("   │   ", Style::default().fg(border)),
            Span::styled("Защита: ", Style::default().fg(muted)),
            Span::styled(
                view.safety.label(),
                Style::default()
                    .fg(safety_color)
                    .add_modifier(Modifier::BOLD),
            ),
        ]));

        if area.height >= 16 {
            lines.push(Line::from(vec![
                Span::styled("Модели: ", Style::default().fg(muted)),
                Span::styled(active_models, Style::default().fg(fg)),
            ]));
            lines.push(Line::from(vec![
                Span::styled("Папка: ", Style::default().fg(muted)),
                Span::styled(
                    truncate_chars(&view.thread.workspace, max_w.saturating_sub(10)),
                    Style::default().fg(muted),
                ),
            ]));
        }

        lines.push(Line::from(""));
        let sep_w = max_w.clamp(24, 58);
        lines.push(Line::from(Span::styled(
            "─".repeat(sep_w),
            Style::default().fg(border),
        )));
        lines.push(Line::from(""));

        let rows: Vec<(String, &str)> = if area.height >= 18 {
            vec![
                (
                    key(ActionId::CommandPalette),
                    "Палитра всех команд (EN/RU поиск)",
                ),
                (
                    key(ActionId::OpenChats),
                    "Открыть историю чатов (AGY / GPT / MIX)",
                ),
                (key(ActionId::OpenModels), "Выбрать модели и уровень усилий"),
                (
                    key(ActionId::CycleChatMode),
                    "Переключить Gemini / GPT / Orch",
                ),
                ("!".to_string(), "Выполнить Bash-команду прямо в чате"),
                (
                    key(ActionId::OpenKeys),
                    "Настроить горячие клавиши и профили",
                ),
            ]
        } else {
            vec![
                (key(ActionId::CommandPalette), "Палитра команд"),
                (key(ActionId::OpenChats), "История чатов"),
                (key(ActionId::OpenModels), "Выбор моделей"),
                (key(ActionId::OpenKeys), "Клавиши"),
            ]
        };

        let desc_col_w = rows
            .iter()
            .map(|(_, d)| d.chars().count())
            .max()
            .unwrap_or(24)
            .min(max_w.saturating_sub(15));
        let palette_key = key(ActionId::CommandPalette);
        for (k, desc) in rows {
            let clipped = truncate_chars(desc, desc_col_w);
            let pad = desc_col_w.saturating_sub(clipped.chars().count());
            lines.push(Line::from(vec![
                key_cap(&format!("{k:^9}"), theme, k == palette_key),
                Span::styled("  ", Style::default()),
                Span::styled(
                    format!("{clipped}{}", " ".repeat(pad)),
                    Style::default().fg(fg),
                ),
            ]));
        }

        if area.height >= 24 {
            lines.push(Line::from(""));
            lines.push(Line::from(vec![
                Span::styled("Напишите задачу ниже, ", Style::default().fg(muted)),
                Span::styled("@файл", Style::default().fg(accent)),
                Span::styled(" для контекста или ", Style::default().fg(muted)),
                Span::styled("/help", Style::default().fg(accent)),
                Span::styled(" для списка команд.", Style::default().fg(muted)),
            ]));
        }
    } else {
        // Micro / narrow layout (e.g., 40x12)
        lines.push(Line::from(vec![
            Span::styled(
                "✦ ",
                Style::default().fg(accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled("duo", Style::default().fg(fg).add_modifier(Modifier::BOLD)),
            Span::styled(
                format!(" · {}", view.mode.label()),
                Style::default().fg(mode_color),
            ),
        ]));
        if area.height >= 6 {
            lines.push(Line::from(Span::styled(
                truncate_chars(
                    &format!(
                        "{} — команды · {} — чаты",
                        key(ActionId::CommandPalette),
                        key(ActionId::OpenChats)
                    ),
                    max_w,
                ),
                Style::default().fg(muted),
            )));
        }
        if area.height >= 8 {
            lines.push(Line::from(Span::styled(
                truncate_chars("! bash · @файл · /help", max_w),
                Style::default().fg(muted),
            )));
        }
    }

    let content_h = lines.len() as u16;
    let top_pad = area.height.saturating_sub(content_h) / 2;
    let target = Rect::new(
        area.x,
        area.y.saturating_add(top_pad),
        area.width,
        area.height.saturating_sub(top_pad),
    );
    f.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .style(Style::default().bg(bg)),
        target,
    );
}
