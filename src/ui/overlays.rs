use super::components::{footer_line, modal_block, row, search};
use crate::theme::Theme;
use crate::types::truncate_chars;
use crate::ui::view::{PermissionOverlayView, PlanConfirmOverlayView, QuestionOverlayView};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{BorderType, Paragraph};
use ratatui::Frame;

pub(super) fn render_plan_confirm_overlay(
    f: &mut Frame,
    area: Rect,
    pv: &PlanConfirmOverlayView<'_>,
    theme: &Theme,
    border_type: BorderType,
) -> Option<(u16, u16)> {
    let block = modal_block("Подтверждение плана".into(), theme)
        .border_type(border_type)
        .border_style(Style::default().fg(theme.c(&theme.warn_color)))
        .style(Style::default().bg(theme.c(&theme.surface)));

    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.height == 0 || inner.width < 8 {
        return None;
    }

    if pv.typing_revision {
        f.render_widget(
            Paragraph::new(" Уточните план перед запуском исполнителя")
                .style(Style::default().fg(theme.c(&theme.text))),
            row(inner, 0),
        );
        f.render_widget(
            footer_line("Enter Отправить    Esc Назад", inner.width, theme),
            row(inner, 2),
        );
        return search(
            f,
            row(inner, 1),
            "Правка",
            pv.revision_buf,
            "Комментарий к плану",
            true,
            theme,
        );
    }

    let options = [
        ("1. Запустить исполнителя", theme.c(&theme.ok_color)),
        ("2. Внести правку в план...", theme.c(&theme.accent)),
        ("3. Отменить запуск", theme.c(&theme.err_color)),
    ];
    let mut rows: Vec<Line<'static>> = Vec::with_capacity(options.len() + 1);
    for (idx, (label, sel_color)) in options.iter().enumerate() {
        let is_sel = idx == pv.selected;
        let lead = if is_sel { " › " } else { "   " };
        let st = if is_sel {
            crate::ui::components::selected(theme, true).fg(*sel_color)
        } else {
            Style::default().fg(theme.c(&theme.text))
        };
        rows.push(Line::from(vec![
            Span::styled(lead, st),
            Span::styled((*label).to_string(), st),
        ]));
    }
    rows.push(Line::from(Span::styled(
        " ↑/↓ Выбор   Enter Подтвердить   1–3 Быстро   y Запуск   Esc Отмена",
        Style::default().fg(theme.c(&theme.muted)),
    )));
    if let Some(active) = rows.get_mut(pv.selected) {
        active.style = Style::default().bg(theme.c(&theme.selection_bg));
    }
    f.render_widget(Paragraph::new(rows), inner);
    None
}

pub(super) fn render_permission_overlay(
    f: &mut Frame,
    area: Rect,
    perm: &PermissionOverlayView<'_>,
    theme: &Theme,
    border_type: BorderType,
) {
    let title = format!(
        "  Подтверждение [{}] · {}  ",
        perm.agent.label(),
        perm.title
    );
    let block = modal_block(title.trim().to_owned(), theme)
        .border_type(border_type)
        .border_style(Style::default().fg(theme.c(&theme.warn_color)))
        .style(Style::default().bg(theme.c(&theme.surface)));

    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.height == 0 || inner.width < 8 {
        return;
    }

    let max_w = inner.width.saturating_sub(2) as usize;
    let mut rows: Vec<Line<'static>> = vec![Line::from(Span::styled(
        format!(" {}", truncate_chars(perm.detail, max_w)),
        Style::default()
            .fg(theme.c(&theme.text))
            .add_modifier(Modifier::BOLD),
    ))];

    let visible = inner.height.saturating_sub(2) as usize;
    let first = (perm.selected + 1).saturating_sub(visible);
    for (idx, opt) in perm.options.iter().enumerate().skip(first).take(visible) {
        let is_sel = idx == perm.selected;
        let lead = if is_sel { " › " } else { "   " };
        let fg = if is_sel {
            if opt.is_allow {
                theme.c(&theme.ok_color)
            } else {
                theme.c(&theme.err_color)
            }
        } else {
            theme.c(&theme.text)
        };
        let mut st = Style::default().fg(fg);
        if is_sel {
            st = st
                .add_modifier(Modifier::BOLD)
                .bg(theme.c(&theme.selection_bg));
        }
        rows.push(Line::from(vec![
            Span::styled(format!("{lead}{}. ", idx + 1), st),
            Span::styled(opt.label.clone(), st),
        ]));
    }

    rows.push(Line::from(Span::styled(
        truncate_chars(
            " ↑/↓ Выбор  Enter Принять  1–9 Быстро  y Разрешить  n Отказать  Esc Отмена",
            max_w,
        ),
        Style::default().fg(theme.c(&theme.muted)),
    )));

    if visible > 0 {
        let active_row = 1 + perm.selected.saturating_sub(first);
        if active_row >= 1 && active_row < rows.len().saturating_sub(1) {
            if let Some(active) = rows.get_mut(active_row) {
                active.style = Style::default().bg(theme.c(&theme.selection_bg));
            }
        }
    }
    f.render_widget(Paragraph::new(rows), inner);
}

pub(super) fn render_question_overlay(
    f: &mut Frame,
    area: Rect,
    qv: &QuestionOverlayView<'_>,
    theme: &Theme,
    border_type: BorderType,
) -> Option<(u16, u16)> {
    let hdr = if qv.question.header.is_empty() {
        "Вопрос".to_string()
    } else {
        qv.question.header.clone()
    };
    let title = format!(
        " ? {} · {} ({}/{}) ",
        qv.agent.label(),
        hdr,
        qv.index + 1,
        qv.total.max(1)
    );
    let block = modal_block(title.trim().to_owned(), theme)
        .border_type(border_type)
        .border_style(Style::default().fg(theme.c(&theme.accent)))
        .style(Style::default().bg(theme.c(&theme.surface)));

    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.height == 0 || inner.width < 8 {
        return None;
    }

    let max_w = inner.width.saturating_sub(2) as usize;
    let mut rows: Vec<Line<'static>> = vec![Line::from(Span::styled(
        format!(" {}", truncate_chars(&qv.question.prompt, max_w)),
        Style::default()
            .fg(theme.c(&theme.text))
            .add_modifier(Modifier::BOLD),
    ))];

    if qv.typing_custom {
        f.render_widget(Paragraph::new(rows), row(inner, 0));
        f.render_widget(
            footer_line("Enter Отправить    Esc К вариантам", inner.width, theme),
            row(inner, 2),
        );
        return search(
            f,
            row(inner, 1),
            "Свой ответ",
            qv.custom_buf,
            "Введите ответ",
            true,
            theme,
        );
    }

    let visible = inner.height.saturating_sub(2) as usize;
    let first = (qv.selected_opt + 1).saturating_sub(visible);
    for (idx, opt) in qv
        .question
        .options
        .iter()
        .enumerate()
        .skip(first)
        .take(visible)
    {
        let is_sel = idx == qv.selected_opt;
        let lead = if is_sel { " › " } else { "   " };
        let check = if qv.question.multi_select {
            if qv.multi_selected.get(idx).copied().unwrap_or(false) {
                "[x] "
            } else {
                "[ ] "
            }
        } else {
            ""
        };
        let mut st = Style::default().fg(if is_sel {
            theme.c(&theme.accent)
        } else {
            theme.c(&theme.text)
        });
        if is_sel {
            st = st
                .add_modifier(Modifier::BOLD)
                .bg(theme.c(&theme.selection_bg));
        }
        let mut spans = vec![Span::styled(
            format!("{lead}{check}{}. {}", idx + 1, opt.label),
            st,
        )];
        if !opt.description.is_empty() {
            spans.push(Span::styled(
                format!(" — {}", truncate_chars(&opt.description, max_w / 2)),
                Style::default().fg(theme.c(&theme.muted)),
            ));
        }
        rows.push(Line::from(spans));
    }

    let custom_idx = qv.question.options.len();
    let custom_sel = qv.selected_opt == custom_idx;
    if rows.len() <= visible {
        rows.push(Line::from(Span::styled(
            format!(
                "{}{}. Свой ответ...",
                if custom_sel { " ▸ " } else { "   " },
                custom_idx + 1
            ),
            Style::default().fg(if custom_sel {
                theme.c(&theme.accent)
            } else {
                theme.c(&theme.muted)
            }),
        )));
    }

    let hint = if qv.question.multi_select {
        " ↑/↓ — выбор · Space — отметить · Enter — далее · Esc — отмена"
    } else {
        " ↑/↓ — выбор · 1..9 — быстро · Enter — ответить · Esc — отмена"
    };
    rows.push(Line::from(Span::styled(
        truncate_chars(hint, max_w),
        Style::default().fg(theme.c(&theme.muted)),
    )));

    if visible > 0 {
        let active_row = 1 + qv.selected_opt.saturating_sub(first);
        if active_row >= 1 && active_row < rows.len().saturating_sub(1) {
            if let Some(active) = rows.get_mut(active_row) {
                active.style = Style::default().bg(theme.c(&theme.selection_bg));
            }
        }
    }
    f.render_widget(Paragraph::new(rows), inner);
    None
}
