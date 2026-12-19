use crate::complete::{CompletionKind, CompletionState};
use crate::theme::Theme;
use crate::types::truncate_chars;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

pub(in crate::ui) fn render_completion_box(
    f: &mut Frame,
    area: Rect,
    completion: &CompletionState,
    theme: &Theme,
    border_type: BorderType,
) {
    let title = match completion.kind {
        CompletionKind::Command => " Команды (Tab — вставить · ↑/↓ — выбор · Esc — скрыть) ",
        CompletionKind::File => " Файлы @ (Tab — вставить · ↑/↓ — выбор · Esc — скрыть) ",
    };

    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(Style::default().fg(theme.c(&theme.border_active)))
        .style(Style::default().bg(theme.c(&theme.surface)));

    let inner = block.inner(area);
    f.render_widget(block, area);

    let visible_rows = inner.height as usize;
    if visible_rows == 0 || completion.items.is_empty() {
        return;
    }

    let total = completion.items.len();
    let sel = completion.selected.min(total - 1);
    let start = if sel >= visible_rows {
        sel + 1 - visible_rows
    } else {
        0
    };

    let lines: Vec<Line<'static>> = completion
        .items
        .iter()
        .enumerate()
        .skip(start)
        .take(visible_rows)
        .map(|(idx, item)| {
            let is_sel = idx == sel;
            let lead = if is_sel { "▸ " } else { "  " };
            let primary_color = if item.is_dir {
                theme.c(&theme.gemini_color)
            } else {
                theme.c(&theme.accent)
            };
            let bg = if is_sel {
                theme.c(&theme.border)
            } else {
                theme.c(&theme.surface)
            };
            let mut primary_style = Style::default().fg(primary_color).bg(bg);
            if is_sel {
                primary_style = primary_style.add_modifier(Modifier::BOLD);
            }
            let desc_style = Style::default().fg(theme.c(&theme.muted)).bg(bg);
            let disp = truncate_chars(&item.display, 24);
            let pad = " ".repeat(26usize.saturating_sub(disp.width()));

            Line::from(vec![
                Span::styled(lead, primary_style),
                Span::styled(disp, primary_style),
                Span::styled(pad, desc_style),
                Span::styled(format!(" {}", item.description), desc_style),
            ])
        })
        .collect();

    f.render_widget(Paragraph::new(lines), inner);
}
