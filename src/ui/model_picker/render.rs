use super::*;
use crate::{
    types::ChatMode,
    ui::{components::*, UiView},
};
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    widgets::Paragraph,
    Frame,
};

pub fn render_model_picker_modal(f: &mut Frame, v: &UiView<'_>, hits: &mut Hits) {
    let s = v.model_picker;
    let t = v.theme;
    let (models, idx, effort) = s.active();
    let ids = s.filtered();
    let gem = s.active_tab == AgentKind::Gemini;
    let is_orch = s.is_agy_orchestrator_selected() && !ids.is_empty();
    let role = if v.mode != ChatMode::Orch {
        ""
    } else if v.orch_dir.planner() == s.active_tab {
        "   ·   Orch / план и ревью"
    } else {
        "   ·   Orch / исполнение"
    };
    let levels = models
        .get(idx)
        .map(|m| m.efforts.as_slice())
        .unwrap_or_default();
    let effort_rows = if is_orch {
        2
    } else {
        u16::from(!levels.is_empty() && !ids.is_empty())
    };
    let desired = ids.len().clamp(2, 14) as u16 + 11 + effort_rows;
    let r = window(f, &format!("Выбор модели{role}"), 88, desired, t);
    if r.height < 5 || r.width < 12 {
        return;
    }
    let muted = Style::default().fg(t.c(&t.muted));
    let accent = Style::default()
        .fg(t.c(&t.accent))
        .add_modifier(Modifier::BOLD);
    let mut x = 0;
    for (agent, label) in [
        (AgentKind::Gemini, "1  Gemini / agy"),
        (AgentKind::Gpt, "2  GPT / Codex"),
    ] {
        x += token(
            f,
            cols(row(r, 0), x, r.width),
            label,
            agent == s.active_tab,
            t,
            Hit::Provider(agent),
            hits,
        ) + 1;
    }
    let dense = r.height < 10 + effort_rows;
    let search_y = if dense { 1 } else { 2 };
    search(
        f,
        row(r, search_y),
        "Поиск",
        &s.query,
        "Название или ID модели",
        true,
        t,
    );
    let first = search_y + if dense { 1 } else { 2 };
    let bottom = if dense { 1 } else { 3 };
    let body = Rect::new(
        r.x,
        r.y + first,
        r.width,
        r.height.saturating_sub(first + bottom + effort_rows),
    );
    let pos = ids.iter().position(|&i| i == idx).unwrap_or(0);
    let top = (pos + 1).saturating_sub(body.height as usize);
    let current = if gem {
        split_agy_model_effort(&v.config.agy_model).0
    } else {
        v.config.codex_model.clone()
    };
    if ids.is_empty() {
        empty(f, body, "Модели не найдены", t);
    }
    for (j, &i) in ids.iter().skip(top).take(body.height as usize).enumerate() {
        let m = &models[i];
        let saved = m.id == current
            || (gem && is_agy_orchestrator_model(&current) && is_agy_orchestrator_model(&m.id));
        let a = cols(row(body, j as u16), 0, r.width - 1);
        let id_col = if r.width >= 72 && m.id != m.display_name {
            (r.width * 2 / 5).min(36)
        } else {
            0
        };
        let end = if r.width >= 44 { 13 } else { 3 };
        let title = if m.display_name.is_empty() {
            &m.id
        } else {
            &m.display_name
        };
        let left = a.width.saturating_sub(id_col + end + 3);
        let prefix = if i == idx { "›" } else { " " };
        f.render_widget(
            Paragraph::new(format!(" {prefix} {}", clip(title, left))).style(selected(t, i == idx)),
            a,
        );
        if id_col > 0 {
            f.render_widget(
                Paragraph::new(clip(&m.id, id_col - 1)).style(muted),
                cols(a, left + 3, id_col),
            );
        }
        if saved {
            f.render_widget(
                Paragraph::new(if end == 3 {
                    "✓"
                } else {
                    "✓ Активна "
                })
                .right_aligned()
                .style(Style::default().fg(t.c(&t.ok_color))),
                cols(a, a.width.saturating_sub(end), end),
            );
        }
        hits.push((a, Hit::Model(i)));
    }
    scrollbar(f, body, top, ids.len(), body.height as usize, t);
    let start = r.height.saturating_sub(bottom + effort_rows);
    if is_orch {
        use OrchPickerField::*;
        let roles = s.agy_role_models();
        for (j, (label, mi, ei, model, level)) in [
            (
                "План",
                s.orch_planner_idx,
                s.orch_planner_effort_idx,
                PlannerModel,
                PlannerEffort,
            ),
            (
                "Исполнение",
                s.orch_executor_idx,
                s.orch_executor_effort_idx,
                ExecutorModel,
                ExecutorEffort,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let a = row(r, start + j as u16);
            let Some(m) = roles.get(mi) else { continue };
            let text = format!("{label}   ‹ {} ›", m.display_name);
            let w = token(
                f,
                a,
                &text,
                s.orch_focus == model,
                t,
                Hit::Role(model),
                hits,
            );
            if let Some(value) = m.efforts.get(ei) {
                token(
                    f,
                    cols(a, w + 1, r.width),
                    &format!("‹ {value} ›"),
                    s.orch_focus == level,
                    t,
                    Hit::Role(level),
                    hits,
                );
            }
        }
    } else if effort_rows > 0 {
        let a = row(r, start);
        let mut x = if a.width >= 59 { 16 } else { 0 };
        if x > 0 {
            f.render_widget(Paragraph::new(" Рассуждение").style(muted), cols(a, 0, x));
        }
        let total = levels
            .iter()
            .map(|l| unicode_width::UnicodeWidthStr::width(l.as_str()) + 2)
            .sum::<usize>();
        let compact = total > usize::from(a.width.saturating_sub(x));
        for (i, label) in levels.iter().enumerate() {
            if compact && i != effort {
                continue;
            }
            x += token(
                f,
                cols(a, x, a.width),
                label,
                i == effort,
                t,
                Hit::Effort(i),
                hits,
            );
        }
    }
    if !dense {
        let q = v.quota;
        let (short, long) = if !gem {
            (
                q.codex_5h_used.map(|n| (100.0 - n).max(0.0)),
                q.codex_7d_used.map(|n| (100.0 - n).max(0.0)),
            )
        } else if models.get(idx).is_some_and(|m| m.id.contains("claude")) {
            (q.agy_claude_5h_rem, q.agy_claude_7d_rem)
        } else {
            (q.agy_gemini_5h_rem, q.agy_gemini_7d_rem)
        };
        let mut parts = vec![];
        if let Some(n) = short {
            parts.push(format!("5 ч   {n:.0}%"));
        }
        if let Some(n) = long {
            parts.push(format!("7 дней   {n:.0}%"));
        }
        if !parts.is_empty() && !ids.is_empty() && !is_orch {
            f.render_widget(
                Paragraph::new(format!(" Осталось      {}", parts.join("     "))).style(muted),
                row(r, r.height - 3),
            );
        }
        f.render_widget(hairline(r.width, t), row(r, r.height - 2));
    }
    let foot = row(r, r.height - 1);
    controls(
        f,
        foot,
        &[("Enter Применить", Hit::Apply), ("Esc Отмена", Hit::Cancel)],
        t,
        hits,
    );
    if r.width >= 56 {
        let help = if is_orch {
            "Tab поле   Alt+1/2 агент   ← → значение"
        } else if effort_rows > 0 {
            "Tab провайдер   ← → уровень"
        } else {
            "Tab провайдер"
        };
        f.render_widget(
            Paragraph::new(help).right_aligned().style(accent),
            cols(foot, 29, r.width),
        );
    }
}
