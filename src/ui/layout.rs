use crate::theme::{InputBoxStyle, TasksStyle};
use crate::ui::cache::MarkdownRenderCache;
use crate::ui::chat_feed::render_chat_feed;
use crate::ui::chat_list::render_chat_list_modal;
use crate::ui::command_palette::render_command_palette;
use crate::ui::diff_modal::render_diff_modal;
use crate::ui::header::render_header;
use crate::ui::hints::render_hint_bar;
use crate::ui::input::{
    layout_input_lines, render_completion_box, render_input_box, InputRenderResult,
};
use crate::ui::keys_modal::render_keys_modal;
use crate::ui::model_picker::render_model_picker_modal;
use crate::ui::overlays::{
    render_permission_overlay, render_plan_confirm_overlay, render_question_overlay,
};
use crate::ui::panels::{
    render_pending_images_bar, render_pinned_thinking_bar, render_queued_prompt_bar,
    render_search_bar, render_tasks_panel,
};
use crate::ui::settings_modal::render_settings_modal;
use crate::ui::status::render_status_bar;
use crate::ui::theme_picker::render_theme_picker_modal;
use crate::ui::usage_modal::render_usage_modal;
use crate::ui::view::{FeedRenderResult, UiView};
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::Style;
use ratatui::widgets::{Block, BorderType};
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

pub fn render_app(
    f: &mut Frame,
    view: &UiView<'_>,
    cache: &mut MarkdownRenderCache,
) -> FeedRenderResult {
    let root = f.area();
    if root.width == 0 || root.height == 0 {
        return FeedRenderResult::default();
    }
    let border_type = if view.theme.rounded_borders {
        BorderType::Rounded
    } else {
        BorderType::Plain
    };

    f.render_widget(
        Block::default().style(Style::default().bg(view.theme.c(&view.theme.bg))),
        root,
    );

    let header_height = if view.config.display_mode() == crate::config::DisplayMode::Focus
        || view.compact_ui
        || root.height < 16
        || root.width < 32
    {
        0u16
    } else {
        1u16
    };
    let hint_height = if view.config.display_mode() != crate::config::DisplayMode::Standard
        || view.compact_ui
        || view.any_modal_open()
        || view.any_overlay_open()
        || root.height < 14
        || root.width < 36
    {
        0u16
    } else {
        1u16
    };

    let inner_input_w = root.width.saturating_sub(2).max(4) as usize;
    let indent_cont = view.theme.input_style == InputBoxStyle::Dividers;
    let input_layout = layout_input_lines(
        view.input_lines,
        inner_input_w,
        view.bash_mode,
        view.cursor_row,
        view.cursor_col,
        indent_cont,
    );
    let max_input_h = (root.height / 3).clamp(3, 12);
    let overlay_active = view.any_overlay_open();

    let bottom_box_height = if let Some(ref perm) = view.active_permission {
        (perm.options.len() as u16 + 5)
            .clamp(5, 12)
            .min(root.height.saturating_sub(4).max(3))
    } else if let Some(ref qv) = view.active_question {
        let extra = if qv.typing_custom { 2 } else { 1 };
        (qv.question.options.len() as u16 + 5 + extra)
            .clamp(6, 14)
            .min(root.height.saturating_sub(4).max(3))
    } else if let Some(ref pv) = view.active_plan_confirm {
        let desired = if pv.typing_revision { 5 } else { 7 };
        desired.min(root.height.saturating_sub(4).max(3))
    } else {
        (input_layout.lines.len() as u16 + 2).clamp(3, max_input_h)
    };

    let thinking_height = if view.busy_label.is_some() && root.height >= 10 {
        1
    } else {
        0
    };
    let tasks_height = if view.tasks.is_empty() || overlay_active || root.height < 14 {
        0
    } else if view.tasks_expanded && view.theme.tasks_style == TasksStyle::Expanded {
        (1 + view.tasks.len().min(6)).min(root.height.saturating_sub(8) as usize) as u16
    } else {
        1
    };
    let queue_height = if view.queued_preview.is_some() && !overlay_active && root.height >= 10 {
        1
    } else {
        0
    };
    let search_height = if view.search.is_some() && !overlay_active && root.height >= 8 {
        1
    } else {
        0
    };
    let attach_height = if view.pending_images.is_empty() || overlay_active || root.height < 10 {
        0
    } else {
        1
    };
    let completion_height = if view.completion.active && !overlay_active && root.height >= 12 {
        (view.completion.items.len().min(6) as u16 + 2).min(root.height.saturating_sub(8))
    } else {
        0
    };
    let footer_height = 1u16;

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(header_height),
            Constraint::Min(2),
            Constraint::Length(thinking_height),
            Constraint::Length(tasks_height),
            Constraint::Length(queue_height),
            Constraint::Length(search_height),
            Constraint::Length(attach_height),
            Constraint::Length(bottom_box_height),
            Constraint::Length(completion_height),
            Constraint::Length(footer_height),
            Constraint::Length(hint_height),
        ])
        .split(root);

    if header_height > 0 {
        render_header(f, chunks[0], view);
    }

    let mut feed_res = render_chat_feed(f, chunks[1], view, border_type, cache);
    if thinking_height > 0 {
        render_pinned_thinking_bar(f, chunks[2], view);
    }
    if tasks_height > 0 {
        render_tasks_panel(f, chunks[3], view);
    }
    if let Some((cnt, prev)) = view.queued_preview {
        if queue_height > 0 {
            render_queued_prompt_bar(f, chunks[4], cnt, prev, view.theme);
        }
    }
    if attach_height > 0 {
        render_pending_images_bar(f, chunks[6], view.pending_images, view.theme);
    }
    let modal_open = view.any_modal_open();
    let (cursor_pos, input_render) = if let Some(ref perm) = view.active_permission {
        render_permission_overlay(f, chunks[7], perm, view.theme, border_type);
        (None, InputRenderResult::default())
    } else if let Some(ref qv) = view.active_question {
        (
            render_question_overlay(f, chunks[7], qv, view.theme, border_type),
            InputRenderResult::default(),
        )
    } else if let Some(ref pv) = view.active_plan_confirm {
        (
            render_plan_confirm_overlay(f, chunks[7], pv, view.theme, border_type),
            InputRenderResult::default(),
        )
    } else {
        let ir = render_input_box(f, chunks[7], view, &input_layout, border_type);
        (ir.cursor_pos, ir)
    };
    let search_cursor = if search_height > 0 {
        view.search
            .as_ref()
            .and_then(|sr| render_search_bar(f, chunks[5], sr, view.theme))
    } else {
        None
    };
    feed_res.cursor_pos = if modal_open {
        None
    } else {
        search_cursor.or(cursor_pos)
    };
    feed_res.area = root;
    feed_res.input_rect = input_render.inner_rect;
    feed_res.input_rows = input_render.rows;
    feed_res.input_row_map = input_render.row_map;
    if completion_height > 0 {
        render_completion_box(f, chunks[8], view.completion, view.theme, border_type);
    }
    render_status_bar(f, chunks[9], view, header_height > 0);
    if hint_height > 0 {
        render_hint_bar(f, chunks[10], view);
    }

    if modal_open {
        feed_res.osc8_runs.clear();
        // Keep context visible while de-emphasising the feed behind the dialog.
        let shade = view.theme.c(&view.theme.border);
        for cell in f.buffer_mut().content.iter_mut() {
            if cell.symbol() != " " {
                cell.set_fg(shade);
            }
        }
    }
    let hits = &mut feed_res.hits;
    if view.command_palette.open {
        render_command_palette(
            f,
            view.command_palette,
            view.config,
            view.recent_actions,
            &view.action_ctx,
            view.theme,
        );
    } else if view.chat_list.open {
        render_chat_list_modal(f, view, hits);
    } else if view.model_picker.open {
        render_model_picker_modal(f, view, hits);
    } else if view.usage_modal.open {
        render_usage_modal(f, view.quota, view.usage_modal, view.theme);
    } else if view.theme_picker.open {
        render_theme_picker_modal(f, view.theme_picker, view.theme);
    } else if view.settings_modal.open {
        render_settings_modal(f, view.settings_modal, view.config, view.theme, hits);
    } else if view.diff_modal.open {
        render_diff_modal(f, view.diff_modal, view.theme);
    } else if view.keys_modal.open {
        render_keys_modal(f, view.keys_modal, view.config, view.theme);
    }
    if let Some(c) = view.confirmation {
        let had_underlay = view.command_palette.open
            || view.chat_list.open
            || view.model_picker.open
            || view.usage_modal.open
            || view.theme_picker.open
            || view.settings_modal.open
            || view.diff_modal.open
            || view.keys_modal.open;
        if had_underlay {
            hits.clear();
            let shade = view.theme.c(&view.theme.border);
            for cell in f.buffer_mut().content.iter_mut() {
                if cell.symbol() != " " {
                    cell.set_fg(shade);
                }
            }
        }
        let detail_override = if c.action == super::Destructive::DeleteChat {
            view.chat_list.pending_delete.as_ref().map(|e| {
                format!(
                    "Чат «{}» будет скрыт из списка и удалён из локальной истории Duo.",
                    super::components::clip(&e.title, 44)
                )
            })
        } else {
            None
        };
        super::components::render_confirmation(f, c, detail_override.as_deref(), view.theme, hits);
    }

    if modal_open {
        if let Some(note) = view
            .notice
            .filter(|_| chunks[9].height > 0 && root.width >= 16)
        {
            let t = view.theme;
            let lower = note.to_lowercase();
            let color = if lower.contains("ошиб") || lower.contains("не удалось") {
                &t.err_color
            } else if lower.contains("недоступно") || lower.contains("черновик") {
                &t.warn_color
            } else {
                &t.accent
            };
            let max_w = (chunks[9].width as usize).saturating_sub(2).min(64);
            let width = (note.width() + 2).min(max_w) as u16;
            let a = ratatui::layout::Rect::new(
                chunks[9].right().saturating_sub(width),
                chunks[9].y,
                width,
                1,
            );
            let text = super::components::clip(note, width.saturating_sub(2));
            f.render_widget(
                ratatui::widgets::Paragraph::new(format!(" {text} "))
                    .right_aligned()
                    .style(Style::default().fg(t.c(color)).bg(t.c(&t.selection_bg))),
                a,
            );
        }
    }
    feed_res
}
