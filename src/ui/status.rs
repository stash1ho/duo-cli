use crate::config::LinkClickMode;
use crate::store::{is_agy_orchestrator_model, split_agy_model_effort};
use crate::theme::StatusBarLayout;
use crate::types::{truncate_chars, ChatMode, SafetyMode};
use crate::ui::markdown;
use crate::ui::view::UiView;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

pub(in crate::ui) fn format_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        format!("{n}")
    }
}

fn format_short_workspace(path: &str, max_chars: usize) -> String {
    let short = if let Some(home) = dirs::home_dir() {
        let home_str = home.to_string_lossy();
        if path == home_str.as_ref() {
            "~".to_string()
        } else if let Some(rest) = path.strip_prefix(home_str.as_ref()) {
            if rest.starts_with('/') {
                format!("~{rest}")
            } else {
                path.to_string()
            }
        } else {
            path.to_string()
        }
    } else {
        path.to_string()
    };

    let count = short.chars().count();
    if count <= max_chars || max_chars < 4 {
        return truncate_chars(&short, max_chars);
    }
    if let Some(base) = std::path::Path::new(&short)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
    {
        if base.chars().count() + 2 <= max_chars {
            return format!("…/{base}");
        }
        return truncate_chars(base, max_chars);
    }
    let tail: String = short
        .chars()
        .skip(count.saturating_sub(max_chars - 2))
        .collect();
    format!("…/{}", tail.trim_start_matches('/'))
}

fn compact_model_name(model: &str) -> String {
    let s = model
        .trim_start_matches("gemini-pro-orchestrator-")
        .trim_start_matches("gemini-")
        .trim_start_matches("claude-");
    let mapped = match model {
        "gemini-pro-orchestrator" => "orch-carbon",
        "gemini-pro-orchestrator-neon" => "orch-neon",
        "gemini-pro-orchestrator-argon" => "orch-argon",
        _ => s,
    };
    truncate_chars(mapped, 16)
}

fn fmt_orch_role_badge(model: &str, effort: &str) -> String {
    let short = model
        .trim_start_matches("gemini-4-")
        .trim_start_matches("gemini-")
        .trim_start_matches("claude-");
    if effort.trim().is_empty() {
        short.to_string()
    } else {
        let eff_short = if effort == "medium" { "med" } else { effort };
        format!("{short}·{eff_short}")
    }
}

pub(super) fn render_status_bar(
    f: &mut Frame,
    area: Rect,
    view: &UiView<'_>,
    header_visible: bool,
) {
    let t = view.theme;
    let safety_color = match view.safety {
        SafetyMode::Plan => t.c(&t.accent),
        SafetyMode::Safe => t.c(&t.ok_color),
        SafetyMode::Auto => t.c(&t.warn_color),
    };

    let (agy_base, agy_suffix_eff) = split_agy_model_effort(&view.config.agy_model);
    let agy_eff_shown = agy_suffix_eff
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&view.config.agy_effort);
    let agy_label = if is_agy_orchestrator_model(&view.config.agy_model) {
        format!(
            "orch({}→{})",
            fmt_orch_role_badge(
                &view.config.agy_orch_planner_model,
                &view.config.agy_orch_planner_effort,
            ),
            fmt_orch_role_badge(
                &view.config.agy_orch_executor_model,
                &view.config.agy_orch_executor_effort,
            ),
        )
    } else if !agy_eff_shown.is_empty() {
        format!("{} · {}", compact_model_name(&agy_base), agy_eff_shown)
    } else {
        compact_model_name(&agy_base)
    };

    let (mode_label, mode_color, model_label) = if view.bash_mode {
        ("BASH !", t.c(&t.warn_color), "shell".to_string())
    } else {
        match view.mode {
            ChatMode::Gemini => ("✦ Gemini", t.c(&t.gemini_color)),
            ChatMode::Gpt => ("◈ GPT", t.c(&t.gpt_color)),
            ChatMode::Orch => (view.orch_dir.label(), t.c(&t.orch_color)),
        }
        .pipe_model(match view.mode {
            ChatMode::Gemini => agy_label,
            ChatMode::Gpt => format!(
                "{} · {}",
                compact_model_name(&view.config.codex_model),
                view.config.codex_effort
            ),
            ChatMode::Orch => format!(
                "{} + {}",
                compact_model_name(&agy_base),
                compact_model_name(&view.config.codex_model)
            ),
        })
    };

    let gpt_rem_str = match (view.quota.codex_5h_used, view.quota.codex_7d_used) {
        (Some(u5), Some(u7)) => {
            let r5 = (100.0 - u5).max(0.0);
            let r7 = (100.0 - u7).max(0.0);
            format!("5h:{r5:.0}% 7d:{r7:.0}%")
        }
        _ => "5h:n/a".to_string(),
    };

    let agy_is_claude = view
        .config
        .agy_model
        .to_ascii_lowercase()
        .contains("claude")
        || (is_agy_orchestrator_model(&view.config.agy_model)
            && view
                .config
                .agy_orch_planner_model
                .to_ascii_lowercase()
                .contains("claude"));
    let (agy_r5, agy_r7) = if agy_is_claude {
        (view.quota.agy_claude_5h_rem, view.quota.agy_claude_7d_rem)
    } else {
        (view.quota.agy_gemini_5h_rem, view.quota.agy_gemini_7d_rem)
    };
    let agy_rem_str = if let (Some(r5), Some(r7)) = (agy_r5, agy_r7) {
        format!("5h:{r5:.0}% 7d:{r7:.0}%")
    } else if !view.quota.agy_status.is_empty() {
        view.quota.agy_status.clone()
    } else if view.quota.agy_5h_tokens > 0 {
        format!("5h:{}", format_tokens(view.quota.agy_5h_tokens))
    } else {
        "—".to_string()
    };

    let mut base_right_spans = vec![Span::styled(
        view.safety.label(),
        Style::default()
            .fg(safety_color)
            .add_modifier(Modifier::BOLD),
    )];
    base_right_spans.push(Span::styled(" · ", Style::default().fg(t.c(&t.muted))));

    match view.mode {
        ChatMode::Gemini => {
            base_right_spans.push(Span::styled(
                format!("{agy_rem_str} "),
                Style::default().fg(t.c(&t.muted)),
            ));
        }
        ChatMode::Gpt => {
            base_right_spans.push(Span::styled(
                format!("{gpt_rem_str} "),
                Style::default().fg(t.c(&t.muted)),
            ));
        }
        ChatMode::Orch => {
            let gem_compact = match (agy_r5, agy_r7) {
                (Some(r5), Some(r7)) => format!("Gem {r5:.0}%/{r7:.0}%"),
                _ => format!("Gem {agy_rem_str}"),
            };
            let gpt_compact = match (view.quota.codex_5h_used, view.quota.codex_7d_used) {
                (Some(u5), Some(u7)) => format!(
                    "GPT {:.0}%/{:.0}%",
                    (100.0 - u5).max(0.0),
                    (100.0 - u7).max(0.0)
                ),
                _ => "GPT n/a".to_string(),
            };
            base_right_spans.push(Span::styled(
                gem_compact,
                Style::default().fg(t.c(&t.muted)),
            ));
            base_right_spans.push(Span::styled(" · ", Style::default().fg(t.c(&t.muted))));
            base_right_spans.push(Span::styled(
                format!("{gpt_compact} "),
                Style::default().fg(t.c(&t.muted)),
            ));
        }
    }

    let base_right_w: usize = base_right_spans.iter().map(|s| s.content.width()).sum();
    let inline_note = view.notice.map(str::to_owned).or_else(|| {
        view.hovered_link.map(|u| {
            let act = match view.config.link_click_mode {
                LinkClickMode::PlainClick => "Клик",
                LinkClickMode::CtrlClick => "Ctrl+клик",
            };
            format!("{act}: {}", markdown::short_link_label(u))
        })
    });
    let mut right_spans = Vec::new();
    if let Some(msg) = inline_note {
        let min_left = if area.width >= 48 { 16 } else { 8 };
        let notice_budget = (area.width as usize)
            .saturating_sub(base_right_w + min_left + 3)
            .min(48);
        if notice_budget >= 8 {
            let lower = msg.to_lowercase();
            let note_color = if lower.contains("ошибка") || lower.contains("недоступно")
            {
                t.c(&t.err_color)
            } else if lower.contains("черновик")
                || lower.contains("ctrl+c ещё раз")
                || lower.contains("предупреж")
            {
                t.c(&t.warn_color)
            } else {
                t.c(&t.accent)
            };
            right_spans.push(Span::styled(
                truncate_chars(&msg, notice_budget),
                Style::default().fg(note_color),
            ));
            right_spans.push(Span::styled(" · ", Style::default().fg(t.c(&t.muted))));
        }
    }
    right_spans.extend(base_right_spans.clone());

    let right_w: usize = right_spans.iter().map(|s| s.content.width()).sum();
    let left_budget = (area.width as usize).saturating_sub(right_w + 1);

    let mut mode_spans = Vec::new();
    let mut used_mode = 0usize;

    let mode_tok = format!(" {mode_label}");
    if used_mode + mode_tok.width() <= left_budget || left_budget >= 6 {
        let clipped = truncate_chars(&mode_tok, left_budget.max(4));
        used_mode += clipped.width();
        mode_spans.push(Span::styled(
            clipped,
            Style::default().fg(mode_color).add_modifier(Modifier::BOLD),
        ));
    }

    let model_label = super::components::clip(
        &model_label,
        left_budget.saturating_sub(used_mode + 3) as u16,
    );
    let model_tok = format!(" · {model_label}");
    if !model_label.is_empty() && used_mode + model_tok.width() <= left_budget {
        used_mode += model_tok.width();
        mode_spans.push(Span::styled(" · ", Style::default().fg(t.c(&t.muted))));
        mode_spans.push(Span::styled(
            model_label,
            Style::default().fg(t.c(&t.muted)),
        ));
    }

    if !header_visible {
        let ws_short = format_short_workspace(&view.thread.workspace, 22);
        let ws_tok = format!(" · {ws_short}");
        if used_mode + ws_tok.width() <= left_budget {
            used_mode += ws_tok.width();
            mode_spans.push(Span::styled(" · ", Style::default().fg(t.c(&t.muted))));
            mode_spans.push(Span::styled(ws_short, Style::default().fg(t.c(&t.muted))));
        }
        if view.project_config_active {
            let proj_tok = " · .duo.toml";
            if used_mode + proj_tok.width() <= left_budget {
                used_mode += proj_tok.width();
                mode_spans.push(Span::styled(" · ", Style::default().fg(t.c(&t.muted))));
                mode_spans.push(Span::styled(
                    ".duo.toml",
                    Style::default().fg(t.c(&t.accent)),
                ));
            }
        }

        let badge = format!("[{}] ", view.thread.kind().badge());
        let title_budget = left_budget.saturating_sub(used_mode + 3 + badge.width());
        if title_budget >= 6 {
            let title_short = truncate_chars(&view.thread.title, title_budget.min(26));
            used_mode += 3 + badge.width() + title_short.width();
            mode_spans.push(Span::styled(" · ", Style::default().fg(t.c(&t.muted))));
            mode_spans.push(Span::styled(
                badge,
                Style::default()
                    .fg(t.c(&t.muted))
                    .add_modifier(Modifier::BOLD),
            ));
            mode_spans.push(Span::styled(title_short, Style::default().fg(t.c(&t.text))));
        }
    }

    let row1 = match t.status_layout {
        StatusBarLayout::Split => {
            let pad = (area.width as usize).saturating_sub(used_mode + right_w);
            let mut r = mode_spans;
            if pad > 0 {
                r.push(Span::raw(" ".repeat(pad)));
            }
            r.extend(right_spans);
            r
        }
        StatusBarLayout::Right => {
            let total_w = used_mode + 3 + right_w;
            if total_w <= area.width as usize {
                let pad = (area.width as usize).saturating_sub(total_w);
                let mut r = Vec::new();
                if pad > 0 {
                    r.push(Span::raw(" ".repeat(pad)));
                }
                r.extend(mode_spans);
                r.push(Span::styled(" · ", Style::default().fg(t.c(&t.muted))));
                r.extend(right_spans);
                r
            } else {
                let pad = (area.width as usize).saturating_sub(right_w);
                let mut r = Vec::new();
                if pad > 0 {
                    r.push(Span::raw(" ".repeat(pad)));
                }
                r.extend(right_spans);
                r
            }
        }
        StatusBarLayout::Left => {
            let mut r = mode_spans;
            if used_mode + 3 + base_right_w <= area.width as usize {
                r.push(Span::styled(" · ", Style::default().fg(t.c(&t.muted))));
                r.extend(base_right_spans);
            }
            r
        }
    };

    f.render_widget(Paragraph::new(Line::from(row1)), area);
}

trait TuplePipeModel {
    fn pipe_model(self, model: String) -> (&'static str, ratatui::style::Color, String);
}

impl TuplePipeModel for (&'static str, ratatui::style::Color) {
    fn pipe_model(self, model: String) -> (&'static str, ratatui::style::Color, String) {
        (self.0, self.1, model)
    }
}
