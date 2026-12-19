use super::{compact_agy_role_short, ModelPickerState, OrchPickerField};
use crate::store::is_agy_orchestrator_model;
use crate::theme::Theme;
use crate::types::{truncate_chars, AgentKind, ModelOption};
use crate::ui::chat_list::centered_rect;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, List, ListItem, ListState, Paragraph};
use ratatui::Frame;

pub fn render_model_picker_modal(f: &mut Frame, state: &ModelPickerState, theme: &Theme) {
    let area = centered_rect(76, 72, f.area());
    f.render_widget(Clear, area);

    let border_type = if theme.rounded_borders {
        BorderType::Rounded
    } else {
        BorderType::Plain
    };

    let outer = Block::default()
        .title(" Выбор моделей и Effort ")
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(Style::default().fg(theme.c(&theme.border_active)))
        .style(
            Style::default()
                .bg(theme.c(&theme.surface))
                .fg(theme.c(&theme.text)),
        );

    let inner = outer.inner(area);
    f.render_widget(outer, area);

    let orch_selected = state.is_agy_orchestrator_selected();
    let bottom_h = if orch_selected { 5 } else { 3 };
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Min(5),
            Constraint::Length(bottom_h),
            Constraint::Length(1),
        ])
        .split(inner);

    // Provider tabs
    let gem_style = if state.active_tab == AgentKind::Gemini {
        Style::default()
            .fg(theme.c(&theme.gemini_color))
            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
    } else {
        Style::default().fg(theme.c(&theme.muted))
    };
    let gpt_style = if state.active_tab == AgentKind::Gpt {
        Style::default()
            .fg(theme.c(&theme.gpt_color))
            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
    } else {
        Style::default().fg(theme.c(&theme.muted))
    };
    let tabs = Paragraph::new(Line::from(vec![
        Span::styled("  [1] AGY (Gemini / Claude)  ", gem_style),
        Span::raw("  |  "),
        Span::styled("[2] Codex (GPT)  ", gpt_style),
    ]));
    f.render_widget(tabs, chunks[0]);

    let (models, idx, eidx) = match state.active_tab {
        AgentKind::Gemini => (&state.agy_models, state.agy_idx, state.agy_effort_idx),
        AgentKind::Gpt => (&state.codex_models, state.codex_idx, state.codex_effort_idx),
    };

    let orch_pair = state.selected_agy_orchestrator();
    let max_name_w = (inner.width as usize).saturating_sub(32).clamp(14, 24);
    let max_id_w = (inner.width as usize)
        .saturating_sub(max_name_w + 5)
        .max(10);
    let items: Vec<ListItem> = models
        .iter()
        .map(|m| {
            let detail =
                if state.active_tab == AgentKind::Gemini && is_agy_orchestrator_model(&m.id) {
                    if let Some((ref pb, ref pe, ref eb, ref ee)) = orch_pair {
                        format!(
                            "{} → {}",
                            compact_agy_role_short(pb, pe),
                            compact_agy_role_short(eb, ee)
                        )
                    } else {
                        m.id.clone()
                    }
                } else {
                    m.id.clone()
                };
            ListItem::new(Line::from(vec![
                Span::styled(
                    format!(
                        "{:<width$}",
                        truncate_chars(&m.display_name, max_name_w),
                        width = max_name_w
                    ),
                    Style::default().fg(theme.c(&theme.text)),
                ),
                Span::styled(
                    format!(" ({})", truncate_chars(&detail, max_id_w)),
                    Style::default().fg(theme.c(&theme.muted)),
                ),
            ]))
        })
        .collect();

    let mut list_state = ListState::default();
    let clamped_idx = if models.is_empty() {
        0
    } else {
        let c = idx.min(models.len() - 1);
        list_state.select(Some(c));
        c
    };
    let list = List::new(items).highlight_style(
        Style::default()
            .bg(theme.c(&theme.border))
            .add_modifier(Modifier::BOLD),
    );
    f.render_stateful_widget(list, chunks[1], &mut list_state);

    let box_block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(Style::default().fg(theme.c(&theme.border)));

    if orch_selected {
        let roles = state.agy_role_models();
        let mut inner_lines: Vec<Line<'static>> = Vec::with_capacity(3);
        if let (Some(pm), Some(em)) = (
            roles
                .get(state.orch_planner_idx.min(roles.len().saturating_sub(1)))
                .copied(),
            roles
                .get(state.orch_executor_idx.min(roles.len().saturating_sub(1)))
                .copied(),
        ) {
            inner_lines.push(build_orch_role_line(
                "Planner: ",
                pm,
                state.orch_planner_effort_idx,
                state.orch_focus == OrchPickerField::PlannerModel,
                state.orch_focus == OrchPickerField::PlannerEffort,
                theme,
                max_name_w,
            ));
            inner_lines.push(build_orch_role_line(
                "Executor:",
                em,
                state.orch_executor_effort_idx,
                state.orch_focus == OrchPickerField::ExecutorModel,
                state.orch_focus == OrchPickerField::ExecutorEffort,
                theme,
                max_name_w,
            ));
            let pe = pm
                .efforts
                .get(
                    state
                        .orch_planner_effort_idx
                        .min(pm.efforts.len().saturating_sub(1)),
                )
                .map(String::as_str)
                .unwrap_or("");
            let ee = em
                .efforts
                .get(
                    state
                        .orch_executor_effort_idx
                        .min(em.efforts.len().saturating_sub(1)),
                )
                .map(String::as_str)
                .unwrap_or("");
            let same_pair = pm.id == em.id && pe == ee;
            inner_lines.push(if same_pair {
                Line::from(Span::styled(
                    "Одинаковые модель и effort → прямой запуск без оркестратора",
                    Style::default().fg(theme.c(&theme.warn_color)),
                ))
            } else {
                Line::from(Span::styled(
                    "Tab / Shift+Tab: переключить поле · ←/→: изменить",
                    Style::default().fg(theme.c(&theme.muted)),
                ))
            });
        } else {
            inner_lines.push(Line::from("Нет доступных моделей AGY"));
        }
        f.render_widget(Paragraph::new(inner_lines).block(box_block), chunks[2]);

        let hint = Paragraph::new(truncate_chars(
            "Tab/Shift+Tab: поле · ←/→: выбор · ↑/↓: модель · 1/2: провайдер · Enter: применить · Esc: закрыть",
            inner.width as usize,
        ))
        .style(Style::default().fg(theme.c(&theme.muted)));
        f.render_widget(hint, chunks[3]);
    } else {
        // Effort bar
        let effort_spans: Vec<Span> = if let Some(m) = models.get(clamped_idx) {
            let mut s = vec![Span::styled(
                "Effort: ",
                Style::default().fg(theme.c(&theme.muted)),
            )];
            if m.efforts.is_empty() {
                s.push(Span::styled(
                    "фиксированный (вшит в модель)",
                    Style::default().fg(theme.c(&theme.muted)),
                ));
            } else {
                for (i, ef) in m.efforts.iter().enumerate() {
                    let active = i == eidx.min(m.efforts.len().saturating_sub(1));
                    let st = if active {
                        Style::default()
                            .fg(theme.c(&theme.accent))
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(theme.c(&theme.muted))
                    };
                    s.push(Span::styled(
                        if active {
                            format!("[{ef}] ")
                        } else {
                            format!(" {ef}  ")
                        },
                        st,
                    ));
                }
            }
            s
        } else {
            vec![Span::raw("Нет моделей")]
        };
        f.render_widget(
            Paragraph::new(Line::from(effort_spans)).block(box_block),
            chunks[2],
        );

        let hint = Paragraph::new(truncate_chars(
            "Tab/1/2: провайдер · ↑/↓: модель · ←/→: effort · Enter: применить · Esc: закрыть",
            inner.width as usize,
        ))
        .style(Style::default().fg(theme.c(&theme.muted)));
        f.render_widget(hint, chunks[3]);
    }
}

fn build_orch_role_line(
    role_label: &str,
    model: &ModelOption,
    effort_idx: usize,
    model_focused: bool,
    effort_focused: bool,
    theme: &Theme,
    max_name_w: usize,
) -> Line<'static> {
    let mut spans = vec![Span::styled(
        format!("{role_label} "),
        Style::default().fg(theme.c(&theme.muted)),
    )];
    let name = truncate_chars(&model.display_name, max_name_w.clamp(12, 20));
    let model_style = if model_focused {
        Style::default()
            .fg(theme.c(&theme.accent))
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme.c(&theme.text))
    };
    spans.push(Span::styled(
        if model_focused {
            format!("‹ {name} ›  ")
        } else {
            format!("  {name}    ")
        },
        model_style,
    ));

    spans.push(Span::styled(
        "Effort: ",
        Style::default().fg(if effort_focused {
            theme.c(&theme.accent)
        } else {
            theme.c(&theme.muted)
        }),
    ));
    if model.efforts.is_empty() {
        spans.push(Span::styled(
            "авто",
            Style::default().fg(theme.c(&theme.muted)),
        ));
    } else {
        let clamped = effort_idx.min(model.efforts.len() - 1);
        for (i, ef) in model.efforts.iter().enumerate() {
            let active = i == clamped;
            let st = if active && effort_focused {
                Style::default()
                    .fg(theme.c(&theme.accent))
                    .add_modifier(Modifier::BOLD)
            } else if active {
                Style::default()
                    .fg(theme.c(&theme.text))
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme.c(&theme.muted))
            };
            spans.push(Span::styled(
                if active {
                    format!("[{ef}] ")
                } else {
                    format!("{ef} ")
                },
                st,
            ));
        }
    }
    Line::from(spans)
}
