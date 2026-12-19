use crate::theme::Theme;
use crate::types::truncate_chars;
use crate::ui::view::{PermissionOverlayView, PlanConfirmOverlayView, QuestionOverlayView};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

pub(super) fn render_plan_confirm_overlay(
    f: &mut Frame,
    area: Rect,
    pv: &PlanConfirmOverlayView<'_>,
    theme: &Theme,
    border_type: BorderType,
) -> Option<(u16, u16)> {
    let block = Block::default()
        .title(" ⏸ Подтверждение плана оркестратора ")
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(Style::default().fg(theme.c(&theme.warn_color)))
        .style(Style::default().bg(theme.c(&theme.surface)));

    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.height == 0 || inner.width < 8 {
        return None;
    }

    if pv.typing_revision {
        let rows = vec![
            Line::from(Span::styled(
                " Уточни или поправь план для оркестратора:",
                Style::default().fg(theme.c(&theme.text)),
            )),
            Line::from(vec![
                Span::styled(
                    " › ",
                    Style::default()
                        .fg(theme.c(&theme.accent))
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    pv.revision_buf.to_string(),
                    Style::default().fg(theme.c(&theme.text)),
                ),
            ]),
            Line::from(Span::styled(
                " Enter — отправить правку · Esc — назад",
                Style::default().fg(theme.c(&theme.muted)),
            )),
        ];
        f.render_widget(Paragraph::new(rows), inner);
        let x = (inner.x + 3 + pv.revision_buf.width() as u16)
            .min(inner.x + inner.width.saturating_sub(1));
        let y = (inner.y + 1).min(inner.y + inner.height.saturating_sub(1));
        f.set_cursor_position((x, y));
        return Some((x, y));
    }

    let options = [
        ("1. Запустить исполнителя", theme.c(&theme.ok_color)),
        ("2. Внести правку в план...", theme.c(&theme.accent)),
        ("3. Отменить запуск", theme.c(&theme.err_color)),
    ];
    let mut rows: Vec<Line<'static>> = Vec::with_capacity(options.len() + 1);
    for (idx, (label, sel_color)) in options.iter().enumerate() {
        let is_sel = idx == pv.selected;
        let lead = if is_sel { " ▸ " } else { "   " };
        let st = if is_sel {
            Style::default().fg(*sel_color).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.c(&theme.text))
        };
        rows.push(Line::from(vec![
            Span::styled(lead, st),
            Span::styled((*label).to_string(), st),
        ]));
    }
    rows.push(Line::from(Span::styled(
        " ↑/↓ — выбор · 1..3 — быстро · Enter / y — запуск · Esc / n — отмена",
        Style::default().fg(theme.c(&theme.muted)),
    )));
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
        " ⚠ Подтверждение [{}] · {} ",
        perm.agent.label(),
        perm.title
    );
    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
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

    for (idx, opt) in perm.options.iter().enumerate() {
        let is_sel = idx == perm.selected;
        let lead = if is_sel { " ▸ " } else { "   " };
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
            st = st.add_modifier(Modifier::BOLD);
        }
        rows.push(Line::from(vec![
            Span::styled(format!("{lead}{}. ", idx + 1), st),
            Span::styled(opt.label.clone(), st),
        ]));
    }

    rows.push(Line::from(Span::styled(
        truncate_chars(
            " ↑/↓ — выбор · 1..9 — быстро · Enter / y — подтвердить · Esc / n — отмена",
            max_w,
        ),
        Style::default().fg(theme.c(&theme.muted)),
    )));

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
    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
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
        rows.push(Line::from(vec![
            Span::styled(
                " Свой ответ: ",
                Style::default()
                    .fg(theme.c(&theme.accent))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                qv.custom_buf.to_string(),
                Style::default().fg(theme.c(&theme.text)),
            ),
        ]));
        rows.push(Line::from(Span::styled(
            " Enter — отправить · Esc — вернуться к вариантам",
            Style::default().fg(theme.c(&theme.muted)),
        )));
        f.render_widget(Paragraph::new(rows), inner);
        let x = (inner.x + 14 + qv.custom_buf.width() as u16)
            .min(inner.x + inner.width.saturating_sub(1));
        let y = (inner.y + 1).min(inner.y + inner.height.saturating_sub(1));
        f.set_cursor_position((x, y));
        return Some((x, y));
    }

    for (idx, opt) in qv.question.options.iter().enumerate() {
        let is_sel = idx == qv.selected_opt;
        let lead = if is_sel { " ▸ " } else { "   " };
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
            st = st.add_modifier(Modifier::BOLD);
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

    let hint = if qv.question.multi_select {
        " ↑/↓ — выбор · Space — отметить · Enter — далее · Esc — отмена"
    } else {
        " ↑/↓ — выбор · 1..9 — быстро · Enter — ответить · Esc — отмена"
    };
    rows.push(Line::from(Span::styled(
        truncate_chars(hint, max_w),
        Style::default().fg(theme.c(&theme.muted)),
    )));

    f.render_widget(Paragraph::new(rows), inner);
    None
}
