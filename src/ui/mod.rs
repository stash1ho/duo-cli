pub mod chat_list;
pub mod diff_modal;
pub mod keys_modal;
pub mod markdown;
pub mod model_picker;
pub mod settings_modal;
pub mod theme_picker;
pub mod usage_modal;

use crate::complete::{CompletionKind, CompletionState};
use crate::config::{AppConfig, LinkClickMode};
use crate::quota::format_tokens;
use crate::store::{is_agy_orchestrator_model, split_agy_model_effort};
use crate::theme::{
    InputBoxStyle, StatusBarLayout, TasksStyle, Theme, ThemePreset, ToolStyle, UserMessageStyle,
};
use crate::types::{
    truncate_chars, AgentKind, ChatMessage, ChatMode, DuoThread, MessageRole, OrchDirection,
    PermissionOption, QuestionItem, QuotaInfo, SafetyMode, TaskStatus, TaskStep, ToolCategory,
    ToolStatus,
};
use chat_list::{render_chat_list_modal, ChatListState};
use diff_modal::{render_diff_modal, DiffModalState};
use keys_modal::{render_keys_modal, KeysModalState};
pub use markdown::{LineWrapMeta, RowWrapJoin, SelectableRow};
use markdown::{render_markdown_rich, CodeBlockSpan, LinkSpan, RenderedMarkdown};
use model_picker::{render_model_picker_modal, ModelPickerState};
use settings_modal::{render_settings_modal, SettingsModalState};
use theme_picker::{render_theme_picker_modal, ThemePickerState};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
use usage_modal::{render_usage_modal, UsageModalState};

const SPINNER_FRAMES: &[&str] = &["⣾", "⣽", "⣻", "⢿", "⡿", "⣟", "⣯", "⣷"];

#[derive(Debug, Clone)]
pub struct ScreenLink {
    pub y: u16,
    pub x_start: u16,
    pub x_end: u16,
    pub url: String,
    pub link_id: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Osc8Cell {
    pub symbol: String,
    pub style: Style,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Osc8Run {
    pub y: u16,
    pub x_start: u16,
    pub url: String,
    pub link_id: usize,
    pub cells: Vec<Osc8Cell>,
}

#[derive(Debug, Clone)]
pub struct ScreenCopyBlock {
    pub y_start: u16,
    pub y_end: u16,
    pub btn_y: u16,
    pub btn_x_start: u16,
    pub btn_x_end: u16,
    pub text: String,
    pub label: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputRowMap {
    pub raw_row: usize,
    pub seg_start: usize,
    pub seg_end: usize,
    pub prefix_cols: usize,
}

#[derive(Debug, Default)]
pub struct FeedRenderResult {
    pub max_scroll: usize,
    pub links: Vec<ScreenLink>,
    pub copy_blocks: Vec<ScreenCopyBlock>,
    pub scroll_bottom_bar: Option<Rect>,
    pub osc8_runs: Vec<Osc8Run>,
    pub cursor_pos: Option<(u16, u16)>,
    pub area: Rect,
    pub feed_rect: Rect,
    pub feed_rows: Vec<SelectableRow>,
    pub input_rect: Rect,
    pub input_rows: Vec<SelectableRow>,
    pub input_row_map: Vec<InputRowMap>,
    pub search_matches: Vec<usize>,
}

pub struct ChatSearchView<'a> {
    pub query: &'a str,
    pub typing: bool,
    pub current: usize,
    pub total: usize,
    pub active_line: Option<usize>,
}

pub struct PermissionOverlayView<'a> {
    pub agent: AgentKind,
    pub title: &'a str,
    pub detail: &'a str,
    pub options: &'a [PermissionOption],
    pub selected: usize,
}

pub struct QuestionOverlayView<'a> {
    pub agent: AgentKind,
    pub question: &'a QuestionItem,
    pub index: usize,
    pub total: usize,
    pub selected_opt: usize,
    pub multi_selected: &'a [bool],
    pub typing_custom: bool,
    pub custom_buf: &'a str,
}

pub struct PlanConfirmOverlayView<'a> {
    pub selected: usize,
    pub typing_revision: bool,
    pub revision_buf: &'a str,
}

pub struct UiView<'a> {
    pub thread: &'a DuoThread,
    pub mode: ChatMode,
    pub bash_mode: bool,
    pub orch_dir: OrchDirection,
    pub safety: SafetyMode,
    pub config: &'a AppConfig,
    pub theme: &'a Theme,
    pub quota: &'a QuotaInfo,
    pub input_lines: &'a [String],
    pub cursor_row: usize,
    pub cursor_col: usize,
    pub busy_label: Option<&'a str>,
    pub busy_elapsed_secs: Option<u64>,
    pub live_tps: Option<f32>,
    pub spinner_tick: usize,
    pub active_plan_confirm: Option<PlanConfirmOverlayView<'a>>,
    pub active_permission: Option<PermissionOverlayView<'a>>,
    pub active_question: Option<QuestionOverlayView<'a>>,
    pub show_tool_details: bool,
    pub tasks: &'a [TaskStep],
    pub tasks_expanded: bool,
    pub queued_preview: Option<(usize, &'a str)>,
    pub scroll_anchor_top: Option<usize>,
    pub chat_list: &'a ChatListState,
    pub model_picker: &'a ModelPickerState,
    pub usage_modal: &'a UsageModalState,
    pub theme_picker: &'a ThemePickerState,
    pub settings_modal: &'a SettingsModalState,
    pub diff_modal: &'a DiffModalState,
    pub keys_modal: &'a KeysModalState,
    pub search: Option<ChatSearchView<'a>>,
    pub project_config_active: bool,
    pub completion: &'a CompletionState,
    pub pending_images: &'a [String],
    pub mouse_pos: Option<(u16, u16)>,
    pub hovered_link: Option<&'a str>,
    pub feed_selection: Option<((u16, u16), (u16, u16))>,
    pub input_mouse_selection: Option<((u16, u16), (u16, u16))>,
    pub input_key_selection: Option<((usize, usize), (usize, usize))>,
    pub notice: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct MarkdownCacheKey {
    msg_id: String,
    content_len: usize,
    content_hash: u64,
    width: usize,
    theme_hash: u64,
}

/// Per-message Markdown render cache keyed by message ID, content hash, width, and theme colors.
#[derive(Default)]
pub struct MarkdownRenderCache {
    entries: HashMap<MarkdownCacheKey, RenderedMarkdown>,
}

impl MarkdownRenderCache {
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn get_or_render(
        &mut self,
        msg_id: &str,
        content: &str,
        width: usize,
        theme: &Theme,
    ) -> &RenderedMarkdown {
        let content_hash = hash_str(content);
        let theme_hash = hash_theme_visuals(theme);
        let key = MarkdownCacheKey {
            msg_id: msg_id.to_string(),
            content_len: content.len(),
            content_hash,
            width,
            theme_hash,
        };
        if !self.entries.contains_key(&key) {
            if self.entries.len() > 512 {
                self.entries.clear();
            }
            let rendered = render_markdown_rich(content, width, theme);
            self.entries.insert(key.clone(), rendered);
        }
        &self.entries[&key]
    }
}

fn hash_str(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

fn hash_theme_visuals(t: &Theme) -> u64 {
    let mut h = DefaultHasher::new();
    t.preset.hash(&mut h);
    t.text.hash(&mut h);
    t.muted.hash(&mut h);
    t.accent.hash(&mut h);
    t.hover_bg.hash(&mut h);
    t.selection_bg.hash(&mut h);
    t.code_bg.hash(&mut h);
    t.code_fg.hash(&mut h);
    t.code_border.hash(&mut h);
    t.ok_color.hash(&mut h);
    t.warn_color.hash(&mut h);
    t.err_color.hash(&mut h);
    t.orch_color.hash(&mut h);
    t.rounded_borders.hash(&mut h);
    t.inline_code_style.hash(&mut h);
    t.code_block_style.hash(&mut h);
    t.table_style.hash(&mut h);
    h.finish()
}

pub fn render_app(
    f: &mut Frame,
    view: &UiView<'_>,
    cache: &mut MarkdownRenderCache,
) -> FeedRenderResult {
    let root = f.area();
    let border_type = if view.theme.rounded_borders {
        BorderType::Rounded
    } else {
        BorderType::Plain
    };

    f.render_widget(
        Block::default().style(Style::default().bg(view.theme.c(&view.theme.bg))),
        root,
    );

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
    let max_input_h = (root.height / 3).clamp(4, 12);
    let overlay_active = view.active_permission.is_some()
        || view.active_question.is_some()
        || view.active_plan_confirm.is_some();

    let bottom_box_height = if let Some(ref perm) = view.active_permission {
        (perm.options.len() as u16 + 5).clamp(6, 12)
    } else if let Some(ref qv) = view.active_question {
        let extra = if qv.typing_custom { 2 } else { 1 };
        (qv.question.options.len() as u16 + 5 + extra).clamp(7, 14)
    } else if let Some(ref pv) = view.active_plan_confirm {
        if pv.typing_revision {
            5
        } else {
            7
        }
    } else {
        (input_layout.lines.len() as u16 + 2).clamp(3, max_input_h)
    };

    let thinking_height = if view.busy_label.is_some() { 1 } else { 0 };
    let tasks_height = if view.tasks.is_empty() || overlay_active {
        0
    } else if view.tasks_expanded && view.theme.tasks_style == TasksStyle::Expanded {
        (1 + view.tasks.len().min(6)) as u16
    } else {
        1
    };
    let queue_height = if view.queued_preview.is_some() && !overlay_active {
        1
    } else {
        0
    };
    let search_height = if view.search.is_some() && !overlay_active {
        1
    } else {
        0
    };
    let attach_height = if view.pending_images.is_empty() || overlay_active {
        0
    } else {
        1
    };
    let completion_height = if view.completion.active && !overlay_active {
        (view.completion.items.len().min(6) as u16) + 2
    } else {
        0
    };
    let footer_height = 1u16;

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(4),
            Constraint::Length(thinking_height),
            Constraint::Length(tasks_height),
            Constraint::Length(queue_height),
            Constraint::Length(search_height),
            Constraint::Length(attach_height),
            Constraint::Length(bottom_box_height),
            Constraint::Length(completion_height),
            Constraint::Length(footer_height),
        ])
        .split(root);

    let mut feed_res = render_chat_feed(f, chunks[0], view, border_type, cache);
    if view.busy_label.is_some() {
        render_pinned_thinking_bar(f, chunks[1], view);
    }
    if tasks_height > 0 {
        render_tasks_panel(f, chunks[2], view);
    }
    if let Some((cnt, prev)) = view.queued_preview {
        if queue_height > 0 {
            render_queued_prompt_bar(f, chunks[3], cnt, prev, view.theme);
        }
    }
    if let Some(ref sr) = view.search {
        if search_height > 0 {
            render_search_bar(f, chunks[4], sr, view.theme);
        }
    }
    if attach_height > 0 {
        render_pending_images_bar(f, chunks[5], view.pending_images, view.theme);
    }
    let modal_open = view.chat_list.open
        || view.model_picker.open
        || view.usage_modal.open
        || view.theme_picker.open
        || view.settings_modal.open
        || view.diff_modal.open
        || view.keys_modal.open;
    let (cursor_pos, input_render) = if let Some(ref perm) = view.active_permission {
        render_permission_overlay(f, chunks[6], perm, view.theme, border_type);
        (None, InputRenderResult::default())
    } else if let Some(ref qv) = view.active_question {
        (
            render_question_overlay(f, chunks[6], qv, view.theme, border_type),
            InputRenderResult::default(),
        )
    } else if let Some(ref pv) = view.active_plan_confirm {
        (
            render_plan_confirm_overlay(f, chunks[6], pv, view.theme, border_type),
            InputRenderResult::default(),
        )
    } else if view.search.as_ref().is_some_and(|s| s.typing) {
        let ir = render_input_box(f, chunks[6], view, &input_layout, border_type);
        let q_w = (view.search.as_ref().map(|s| s.query.width()).unwrap_or(0) as u16) + 9;
        let cx = (chunks[4].x + q_w).min(chunks[4].x + chunks[4].width.saturating_sub(1));
        let cy = chunks[4].y;
        f.set_cursor_position((cx, cy));
        (Some((cx, cy)), ir)
    } else {
        let ir = render_input_box(f, chunks[6], view, &input_layout, border_type);
        (ir.cursor_pos, ir)
    };
    feed_res.cursor_pos = if modal_open { None } else { cursor_pos };
    feed_res.area = root;
    feed_res.input_rect = input_render.inner_rect;
    feed_res.input_rows = input_render.rows;
    feed_res.input_row_map = input_render.row_map;
    if completion_height > 0 {
        render_completion_box(f, chunks[7], view.completion, view.theme, border_type);
    }
    render_status_bar(f, chunks[8], view);

    if view.chat_list.open {
        render_chat_list_modal(f, view.chat_list, view.theme);
    } else if view.model_picker.open {
        render_model_picker_modal(f, view.model_picker, view.theme);
    } else if view.usage_modal.open {
        render_usage_modal(f, view.quota, view.usage_modal, view.theme);
    } else if view.theme_picker.open {
        render_theme_picker_modal(f, view.theme_picker, view.theme);
    } else if view.settings_modal.open {
        render_settings_modal(f, view.settings_modal, view.config, view.theme);
    } else if view.diff_modal.open {
        render_diff_modal(f, view.diff_modal, view.theme);
    } else if view.keys_modal.open {
        render_keys_modal(f, view.keys_modal, view.config, view.theme);
    }

    feed_res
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
    let tail: String = short
        .chars()
        .skip(count.saturating_sub(max_chars - 2))
        .collect();
    format!("…/{}", tail.trim_start_matches('/'))
}

struct DotAnchor {
    line_idx: usize,
    agent: AgentKind,
    model: Option<String>,
    time_str: String,
    response_secs: Option<f32>,
    tokens_per_sec: Option<f32>,
}

fn pad_surface_line(
    mut spans: Vec<Span<'static>>,
    target_w: usize,
    surface_bg: ratatui::style::Color,
) -> Line<'static> {
    let used: usize = spans.iter().map(|s| s.content.width()).sum();
    for s in &mut spans {
        s.style = s.style.bg(surface_bg);
    }
    if used < target_w {
        spans.push(Span::styled(
            " ".repeat(target_w - used),
            Style::default().bg(surface_bg),
        ));
    }
    Line::from(spans)
}

fn push_offset_links(
    links: &[LinkSpan],
    base_line: usize,
    col_offset: usize,
    link_id_base: &mut usize,
    all_links: &mut Vec<LinkSpan>,
) {
    let mut max_local_id = 0usize;
    for l_link in links {
        max_local_id = max_local_id.max(l_link.link_id);
        let mut adjusted = l_link.clone();
        adjusted.line_idx += base_line;
        adjusted.start_col += col_offset;
        adjusted.end_col += col_offset;
        adjusted.link_id += *link_id_base;
        all_links.push(adjusted);
    }
    if max_local_id > 0 {
        *link_id_base += max_local_id + 1;
    }
}

fn shimmer_peak_color(t: &Theme) -> Color {
    match t.c(&t.accent) {
        Color::Rgb(r, g, b) => Color::Rgb(
            r.saturating_add((255 - r) / 2),
            g.saturating_add((255 - g) / 2),
            b.saturating_add((255 - b) / 2),
        ),
        other => other,
    }
}

fn lerp_rgb(a: Color, b: Color, t: f32) -> Color {
    match (a, b) {
        (Color::Rgb(r0, g0, b0), Color::Rgb(r1, g1, b1)) => {
            let mix = |x: u8, y: u8| -> u8 {
                (x as f32 + (y as f32 - x as f32) * t)
                    .round()
                    .clamp(0.0, 255.0) as u8
            };
            Color::Rgb(mix(r0, r1), mix(g0, g1), mix(b0, b1))
        }
        _ => {
            if t >= 0.5 {
                b
            } else {
                a
            }
        }
    }
}

pub fn shimmer_spans(
    text: &str,
    tick: usize,
    base: Color,
    peak: Color,
    bg: Option<Color>,
    bold: bool,
) -> Vec<Span<'static>> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return Vec::new();
    }
    let radius = 5.0_f32;
    let span = chars.len() as f32 + 12.0;
    let center = ((tick as f32 * 0.85) % span) - 6.0;
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut cur_fg: Option<Color> = None;
    let mut buf = String::new();

    for (i, ch) in chars.into_iter().enumerate() {
        let dist = (i as f32 - center).abs();
        let w = if dist < radius {
            let x = 1.0 - dist / radius;
            x * x * (3.0 - 2.0 * x)
        } else {
            0.0
        };
        let fg = lerp_rgb(base, peak, w);
        if cur_fg == Some(fg) {
            buf.push(ch);
        } else {
            if let Some(prev_fg) = cur_fg {
                let mut st = Style::default().fg(prev_fg);
                if let Some(bgc) = bg {
                    st = st.bg(bgc);
                }
                if bold {
                    st = st.add_modifier(Modifier::BOLD);
                }
                spans.push(Span::styled(std::mem::take(&mut buf), st));
            }
            cur_fg = Some(fg);
            buf.push(ch);
        }
    }
    if let Some(prev_fg) = cur_fg {
        let mut st = Style::default().fg(prev_fg);
        if let Some(bgc) = bg {
            st = st.bg(bgc);
        }
        if bold {
            st = st.add_modifier(Modifier::BOLD);
        }
        spans.push(Span::styled(buf, st));
    }
    spans
}

fn highlight_mouse_rect_selection(
    buf: &mut ratatui::buffer::Buffer,
    clip: Rect,
    start: (u16, u16),
    end: (u16, u16),
    sel_bg: Color,
) {
    if clip.width == 0 || clip.height == 0 {
        return;
    }
    let ((sy, sx), (ey, ex)) = if (start.1, start.0) <= (end.1, end.0) {
        ((start.1, start.0), (end.1, end.0))
    } else {
        ((end.1, end.0), (start.1, start.0))
    };
    let min_y = clip.y;
    let max_y = clip.y + clip.height.saturating_sub(1);
    let min_x = clip.x;
    let max_x = clip.x + clip.width.saturating_sub(1);
    if ey < min_y || sy > max_y {
        return;
    }
    for y in sy.clamp(min_y, max_y)..=ey.clamp(min_y, max_y) {
        let row_x0 = if y == sy { sx.clamp(min_x, max_x) } else { min_x };
        let row_x1 = if y == ey { ex.clamp(min_x, max_x) } else { max_x };
        for x in row_x0..=row_x1 {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_style(cell.style().bg(sel_bg));
            }
        }
    }
}

fn infer_tool_status(msg: &ChatMessage, clean: &str) -> ToolStatus {
    if let Some(st) = msg.tool_status {
        return st;
    }
    if clean.starts_with("Thought") || clean.starts_with("Мысль") {
        ToolStatus::Thought
    } else if clean.starts_with("agy ! ")
        || clean.contains("permission")
        || clean.starts_with("error")
        || clean.starts_with("✗ ")
    {
        ToolStatus::Error
    } else {
        ToolStatus::Success
    }
}

fn infer_tool_category(msg: &ChatMessage, clean: &str) -> ToolCategory {
    if let Some(cat) = msg.tool_category {
        return cat;
    }
    let low = clean.to_ascii_lowercase();
    if low.starts_with("thought") || low.starts_with("мысль") {
        ToolCategory::Thought
    } else if low.contains("read ")
        || low.contains("grep")
        || low.contains("find")
        || low.contains("list_dir")
        || low.contains("search")
        || low.contains("view_file")
    {
        ToolCategory::Explore
    } else if low.contains("edit")
        || low.contains("write")
        || low.contains("patch")
        || low.contains("filechange")
    {
        ToolCategory::Edit
    } else if low.contains("run")
        || low.contains("command")
        || low.contains("bash")
        || low.contains("shell")
        || low.contains("exec")
    {
        ToolCategory::Command
    } else {
        ToolCategory::Other
    }
}

fn tool_dot_span(status: ToolStatus, t: &Theme) -> Span<'static> {
    match status {
        ToolStatus::Running => Span::styled("● ", Style::default().fg(t.c(&t.warn_color))),
        ToolStatus::Success => Span::styled("● ", Style::default().fg(t.c(&t.ok_color))),
        ToolStatus::Error => Span::styled("● ", Style::default().fg(t.c(&t.err_color))),
        ToolStatus::Thought => Span::styled("○ ", Style::default().fg(t.c(&t.muted))),
    }
}

struct FeedCopyBlock {
    start_line: usize,
    end_line: usize,
    btn_line: usize,
    btn_col_start: usize,
    btn_col_end: usize,
    text: String,
    label: &'static str,
}

fn push_offset_code_blocks(
    blocks: &[CodeBlockSpan],
    base_line: usize,
    col_offset: usize,
    out: &mut Vec<FeedCopyBlock>,
) {
    for cb in blocks {
        out.push(FeedCopyBlock {
            start_line: cb.start_line + base_line,
            end_line: cb.end_line + base_line,
            btn_line: cb.header_line + base_line,
            btn_col_start: cb.copy_btn_start + col_offset,
            btn_col_end: cb.copy_btn_end + col_offset,
            text: cb.code.clone(),
            label: "код",
        });
    }
}

fn resolve_feed_scroll(
    total_lines: usize,
    visible_h: usize,
    anchor_top: Option<usize>,
) -> (usize, usize, usize) {
    let max_scroll = total_lines.saturating_sub(visible_h);
    let top_offset = match anchor_top {
        Some(top) => top.min(max_scroll),
        None => max_scroll,
    };
    let lines_below = max_scroll.saturating_sub(top_offset);
    (max_scroll, top_offset, lines_below)
}

fn render_chat_feed(
    f: &mut Frame,
    area: Rect,
    view: &UiView<'_>,
    border_type: BorderType,
    cache: &mut MarkdownRenderCache,
) -> FeedRenderResult {
    let t = view.theme;
    let inner = Rect::new(
        area.x.saturating_add(1),
        area.y,
        area.width.saturating_sub(2),
        area.height,
    );
    if inner.width < 6 || inner.height == 0 {
        return FeedRenderResult::default();
    }

    let content_width = (inner.width as usize).max(12);
    let reply_width = content_width.saturating_sub(2).max(10);
    let agy_flush = t.preset == ThemePreset::Agy;
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut line_meta: Vec<LineWrapMeta> = Vec::new();
    let mut all_links: Vec<LinkSpan> = Vec::new();
    let mut all_copy_blocks: Vec<FeedCopyBlock> = Vec::new();
    let mut next_link_id_base = 1usize;
    let mut dot_anchors: Vec<DotAnchor> = Vec::new();

    if !view.thread.messages.is_empty() {
        let msgs = &view.thread.messages;
        let mut msg_idx = 0usize;
        while msg_idx < msgs.len() {
            let msg = &msgs[msg_idx];
            match &msg.role {
                MessageRole::User => {
                    let strip = t.user_msg_style == UserMessageStyle::Strip;
                    let msg_bg = if strip { t.c(&t.surface) } else { t.c(&t.bg) };
                    let chevron = Span::styled(
                        if strip { "› " } else { "> " },
                        Style::default()
                            .fg(if strip { t.c(&t.muted) } else { t.c(&t.user_color) })
                            .bg(msg_bg)
                            .add_modifier(Modifier::BOLD),
                    );
                    let user_w = content_width.saturating_sub(2).max(8);
                    let text_style = Style::default().fg(if agy_flush {
                        t.c(&t.user_color)
                    } else {
                        t.c(&t.text)
                    });
                    let push_row = |out: &mut Vec<Line<'static>>,
                                    meta_out: &mut Vec<LineWrapMeta>,
                                    row_spans: Vec<Span<'static>>,
                                    meta: LineWrapMeta| {
                        if strip {
                            out.push(pad_surface_line(row_spans, content_width, msg_bg));
                        } else {
                            out.push(Line::from(row_spans));
                        }
                        meta_out.push(meta);
                    };
                    if msg.content.trim().is_empty() {
                        push_row(
                            &mut lines,
                            &mut line_meta,
                            vec![chevron],
                            LineWrapMeta {
                                join_prev: RowWrapJoin::Newline,
                                cont_prefix_cols: 0,
                                lead_skip_cols: 2,
                            },
                        );
                    } else {
                        let mut first_visual = true;
                        for raw_line in msg.content.split('\n') {
                            for (seg_i, (part, join)) in
                                markdown::wrap_plain_with_joins(raw_line, user_w)
                                    .into_iter()
                                    .enumerate()
                            {
                                let prefix = if first_visual {
                                    chevron.clone()
                                } else {
                                    Span::styled("  ", Style::default().bg(msg_bg))
                                };
                                first_visual = false;
                                let meta = LineWrapMeta {
                                    join_prev: if seg_i == 0 {
                                        RowWrapJoin::Newline
                                    } else {
                                        join
                                    },
                                    cont_prefix_cols: if seg_i == 0 { 0 } else { 2 },
                                    lead_skip_cols: 2,
                                };
                                push_row(
                                    &mut lines,
                                    &mut line_meta,
                                    vec![prefix, Span::styled(part, text_style.bg(msg_bg))],
                                    meta,
                                );
                            }
                        }
                    }
                    if !msg.images.is_empty() {
                        let names: Vec<String> = msg
                            .images
                            .iter()
                            .map(|p| {
                                std::path::Path::new(p)
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or(p)
                                    .to_string()
                            })
                            .collect();
                        for part in
                            markdown::wrap_plain(&format!("  🖼 {}", names.join(" · ")), content_width)
                        {
                            push_row(
                                &mut lines,
                                &mut line_meta,
                                vec![Span::styled(part, Style::default().fg(t.c(&t.accent)))],
                                LineWrapMeta::default(),
                            );
                        }
                    }
                    lines.push(Line::from(""));
                    line_meta.push(LineWrapMeta::default());
                    msg_idx += 1;
                }
                MessageRole::Assistant(agent) => {
                    let dot_color = match agent {
                        AgentKind::Gemini => t.c(&t.gemini_color),
                        AgentKind::Gpt => t.c(&t.gpt_color),
                    };
                    let dot_span = Span::styled(
                        "• ",
                        Style::default().fg(dot_color).add_modifier(Modifier::BOLD),
                    );
                    let line_idx = lines.len();
                    let time_str = msg
                        .timestamp
                        .with_timezone(&chrono::Local)
                        .format("%H:%M")
                        .to_string();

                    dot_anchors.push(DotAnchor {
                        line_idx,
                        agent: *agent,
                        model: msg.model.clone(),
                        time_str: time_str.clone(),
                        response_secs: msg.response_secs,
                        tokens_per_sec: msg.tokens_per_sec,
                    });

                    let asst_width = if agy_flush { content_width } else { reply_width };
                    let asst_col_off = if agy_flush { 0 } else { 2 };
                    let rich = cache.get_or_render(&msg.id, &msg.content, asst_width, t);
                    let base_line = lines.len();
                    push_offset_links(
                        &rich.links,
                        base_line,
                        asst_col_off,
                        &mut next_link_id_base,
                        &mut all_links,
                    );
                    push_offset_code_blocks(
                        &rich.code_blocks,
                        base_line,
                        asst_col_off,
                        &mut all_copy_blocks,
                    );
                    if rich.lines.is_empty() {
                        if !agy_flush {
                            lines.push(Line::from(vec![dot_span]));
                            line_meta.push(LineWrapMeta {
                                join_prev: RowWrapJoin::Newline,
                                cont_prefix_cols: 0,
                                lead_skip_cols: 2,
                            });
                        }
                    } else if agy_flush {
                        for (i, l) in rich.lines.iter().enumerate() {
                            lines.push(l.clone());
                            line_meta.push(rich.line_meta.get(i).copied().unwrap_or_default());
                        }
                    } else {
                        for (idx, l) in rich.lines.iter().enumerate() {
                            let mut row_spans = if idx == 0 {
                                vec![dot_span.clone()]
                            } else {
                                vec![Span::raw("  ")]
                            };
                            row_spans.extend(l.spans.iter().cloned());
                            lines.push(Line::from(row_spans));
                            let mut meta = rich.line_meta.get(idx).copied().unwrap_or_default();
                            meta.lead_skip_cols = 2;
                            if idx > 0 {
                                meta.cont_prefix_cols += 2;
                            }
                            line_meta.push(meta);
                        }
                    }

                    if view.config.show_response_stats
                        && (!msg.content.trim().is_empty()
                            || msg.response_secs.is_some()
                            || msg.tokens_per_sec.is_some())
                    {
                        let lead = if agy_flush { "" } else { "  " };
                        let mut stats = format!("{lead}{time_str}");
                        if let Some(secs) = msg.response_secs {
                            stats.push_str(&format!(" · {secs:.1}s"));
                        }
                        if let Some(tps) = msg.tokens_per_sec {
                            stats.push_str(&format!(" · {tps:.1} tok/s"));
                        }
                        lines.push(Line::from(Span::styled(
                            stats,
                            Style::default().fg(t.c(&t.muted)),
                        )));
                        line_meta.push(LineWrapMeta::default());
                    }
                    lines.push(Line::from(""));
                    line_meta.push(LineWrapMeta::default());
                    msg_idx += 1;
                }
                MessageRole::Tool(_) => {
                    let group_start = msg_idx;
                    while msg_idx < msgs.len() && matches!(msgs[msg_idx].role, MessageRole::Tool(_)) {
                        msg_idx += 1;
                    }
                    let group = &msgs[group_start..msg_idx];
                    let is_active_tail_group = view.busy_label.is_some()
                        && msgs[msg_idx..].iter().all(|m| {
                            matches!(m.role, MessageRole::Assistant(_))
                                && m.content.trim().is_empty()
                        });

                    fn strip_prefix(mut s: &str) -> &str {
                        loop {
                            if let Some(rest) = s.strip_prefix("agy: ") {
                                s = rest;
                            } else if let Some(rest) = s.strip_prefix("codex: ") {
                                s = rest;
                            } else {
                                return s;
                            }
                        }
                    }

                    match t.tool_style {
                        ToolStyle::Agy => {
                            struct AgyFeedRow {
                                status: ToolStatus,
                                cat: ToolCategory,
                                count: usize,
                                rows: Vec<(Line<'static>, LineWrapMeta)>,
                            }
                            let mut agy_rows: Vec<AgyFeedRow> = Vec::new();
                            let spinner_frame =
                                SPINNER_FRAMES[view.spinner_tick % SPINNER_FRAMES.len()];
                            let peak_color = shimmer_peak_color(t);
                            let mut idx = 0usize;
                            while idx < group.len() {
                                let item = &group[idx];
                                let clean = strip_prefix(&item.content);
                                let status = infer_tool_status(item, clean);
                                let cat = infer_tool_category(item, clean);
                                let groupable = matches!(
                                    cat,
                                    ToolCategory::Explore | ToolCategory::Command | ToolCategory::Edit
                                ) && status != ToolStatus::Error
                                    && !view.show_tool_details;

                                if groupable {
                                    let run_start = idx;
                                    let mut run_status = status;
                                    while idx < group.len() {
                                        let next = &group[idx];
                                        let nc = strip_prefix(&next.content);
                                        let nst = infer_tool_status(next, nc);
                                        let ncat = infer_tool_category(next, nc);
                                        if ncat != cat || nst == ToolStatus::Error {
                                            break;
                                        }
                                        if nst == ToolStatus::Running {
                                            run_status = ToolStatus::Running;
                                        }
                                        idx += 1;
                                    }
                                    let run = &group[run_start..idx];
                                    let count = run.len();
                                    let verb = match (cat, run_status == ToolStatus::Running) {
                                        (ToolCategory::Explore, true) => "Exploring",
                                        (ToolCategory::Explore, false) => "Explored",
                                        (ToolCategory::Command, true) => "Running",
                                        (ToolCategory::Command, false) => "Ran",
                                        (ToolCategory::Edit, true) => "Editing",
                                        (ToolCategory::Edit, false) => "Edited",
                                        (_, true) => "Running",
                                        (_, false) => "Actions",
                                    };
                                    let unit = match cat {
                                        ToolCategory::Explore => {
                                            if count == 1 { "file" } else { "files" }
                                        }
                                        ToolCategory::Command => {
                                            if count == 1 { "command" } else { "commands" }
                                        }
                                        ToolCategory::Edit => {
                                            if count == 1 { "file" } else { "files" }
                                        }
                                        _ => "",
                                    };
                                    let mut targets: Vec<String> = Vec::new();
                                    for r in run {
                                        let rc = strip_prefix(&r.content);
                                        let raw_t = r
                                            .tool_target
                                            .as_deref()
                                            .filter(|s| !s.is_empty())
                                            .unwrap_or(rc);
                                        let short_t = std::path::Path::new(raw_t)
                                            .file_name()
                                            .and_then(|s| s.to_str())
                                            .filter(|_| raw_t.contains('/') && !raw_t.contains(' '))
                                            .unwrap_or(raw_t);
                                        let clipped = truncate_chars(short_t, 28);
                                        if !clipped.is_empty() && !targets.contains(&clipped) {
                                            targets.push(clipped);
                                        }
                                        if targets.len() >= 3 {
                                            break;
                                        }
                                    }
                                    let count_noun = if unit.is_empty() {
                                        format!(" {count}")
                                    } else {
                                        format!(" {count} {unit}")
                                    };
                                    let tail = if targets.is_empty() {
                                        String::new()
                                    } else {
                                        let extra = count.saturating_sub(targets.len());
                                        if extra > 0 && cat == ToolCategory::Command {
                                            format!(" (+{extra} · {})", targets.join(", "))
                                        } else {
                                            format!(" ({})", targets.join(", "))
                                        }
                                    };
                                    let budget = content_width.saturating_sub(2);
                                    let head_w = verb.width() + count_noun.width();
                                    let tail_budget = budget.saturating_sub(head_w);
                                    let clipped_tail = if tail_budget > 3 && !tail.is_empty() {
                                        truncate_chars(&tail, tail_budget)
                                    } else {
                                        String::new()
                                    };

                                    let mut spans = if run_status == ToolStatus::Running
                                        && view.busy_label.is_some()
                                    {
                                        let mut out_s = vec![Span::styled(
                                            format!("{spinner_frame} "),
                                            Style::default().fg(t.c(&t.warn_color)),
                                        )];
                                        let full = format!("{verb}{count_noun}{clipped_tail}");
                                        out_s.extend(shimmer_spans(
                                            &truncate_chars(&full, budget),
                                            view.spinner_tick,
                                            t.c(&t.muted),
                                            peak_color,
                                            None,
                                            false,
                                        ));
                                        out_s
                                    } else {
                                        let dot = tool_dot_span(run_status, t);
                                        let mut out_s = vec![
                                            dot,
                                            Span::styled(
                                                verb,
                                                Style::default().fg(t.c(&t.warn_color)),
                                            ),
                                            Span::styled(
                                                count_noun,
                                                Style::default().fg(t.c(&t.text)),
                                            ),
                                        ];
                                        if !clipped_tail.is_empty() {
                                            out_s.push(Span::styled(
                                                clipped_tail,
                                                Style::default().fg(t.c(&t.muted)),
                                            ));
                                        }
                                        out_s
                                    };
                                    if spans.is_empty() {
                                        spans.push(Span::raw(""));
                                    }
                                    agy_rows.push(AgyFeedRow {
                                        status: run_status,
                                        cat,
                                        count,
                                        rows: vec![(
                                            Line::from(spans),
                                            LineWrapMeta {
                                                join_prev: RowWrapJoin::Newline,
                                                cont_prefix_cols: 0,
                                                lead_skip_cols: 2,
                                            },
                                        )],
                                    });
                                } else {
                                    let is_active_item = is_active_tail_group
                                        && (status == ToolStatus::Running
                                            || (cat == ToolCategory::Thought
                                                && idx + 1 == group.len()));
                                    let dot = if is_active_item {
                                        Span::styled(
                                            format!("{spinner_frame} "),
                                            Style::default().fg(t.c(&t.warn_color)),
                                        )
                                    } else {
                                        tool_dot_span(status, t)
                                    };
                                    let text_style = match status {
                                        ToolStatus::Error => Style::default().fg(t.c(&t.err_color)),
                                        ToolStatus::Thought => Style::default().fg(t.c(&t.muted)),
                                        ToolStatus::Running => Style::default().fg(t.c(&t.warn_color)),
                                        ToolStatus::Success => Style::default().fg(t.c(&t.tool_color)),
                                    };
                                    let mut row_items: Vec<(Line<'static>, LineWrapMeta)> = Vec::new();
                                    if view.show_tool_details {
                                        for (w_i, (part, join)) in markdown::wrap_plain_with_joins(
                                            clean,
                                            content_width.saturating_sub(2),
                                        )
                                        .into_iter()
                                        .enumerate()
                                        {
                                            let prefix = if w_i == 0 {
                                                dot.clone()
                                            } else {
                                                Span::raw("  ")
                                            };
                                            let mut spans = vec![prefix];
                                            if is_active_item {
                                                spans.extend(shimmer_spans(
                                                    &part,
                                                    view.spinner_tick,
                                                    t.c(&t.muted),
                                                    peak_color,
                                                    None,
                                                    false,
                                                ));
                                            } else {
                                                spans.push(Span::styled(part, text_style));
                                            }
                                            row_items.push((
                                                Line::from(spans),
                                                LineWrapMeta {
                                                    join_prev: if w_i == 0 {
                                                        RowWrapJoin::Newline
                                                    } else {
                                                        join
                                                    },
                                                    cont_prefix_cols: if w_i == 0 { 0 } else { 2 },
                                                    lead_skip_cols: 2,
                                                },
                                            ));
                                        }
                                        if let Some(ref diff) = item.tool_diff {
                                            let mut d_lines = Vec::new();
                                            let mut d_meta = Vec::new();
                                            push_inline_diff_preview(
                                                &mut d_lines,
                                                &mut d_meta,
                                                diff,
                                                content_width,
                                                t,
                                            );
                                            for (dl, dm) in d_lines.into_iter().zip(d_meta) {
                                                row_items.push((dl, dm));
                                            }
                                        }
                                    } else {
                                        let err_hint = if status == ToolStatus::Error {
                                            " (Ctrl+T — детали)"
                                        } else {
                                            ""
                                        };
                                        let budget = content_width
                                            .saturating_sub(2 + err_hint.width())
                                            .max(8);
                                        let trunc = truncate_chars(clean, budget);
                                        let mut spans = vec![dot];
                                        if is_active_item {
                                            spans.extend(shimmer_spans(
                                                &trunc,
                                                view.spinner_tick,
                                                t.c(&t.muted),
                                                peak_color,
                                                None,
                                                false,
                                            ));
                                        } else {
                                            spans.push(Span::styled(trunc, text_style));
                                        }
                                        if !err_hint.is_empty() {
                                            spans.push(Span::styled(
                                                err_hint,
                                                Style::default().fg(t.c(&t.muted)),
                                            ));
                                        }
                                        row_items.push((
                                            Line::from(spans),
                                            LineWrapMeta {
                                                join_prev: RowWrapJoin::Newline,
                                                cont_prefix_cols: 0,
                                                lead_skip_cols: 2,
                                            },
                                        ));
                                    }
                                    agy_rows.push(AgyFeedRow {
                                        status,
                                        cat,
                                        count: 1,
                                        rows: row_items,
                                    });
                                    idx += 1;
                                }
                            }

                            if view.show_tool_details || agy_rows.len() <= 5 {
                                for r in agy_rows {
                                    for (line, meta) in r.rows {
                                        lines.push(line);
                                        line_meta.push(meta);
                                    }
                                }
                            } else {
                                for r in &agy_rows[..2] {
                                    for (line, meta) in &r.rows {
                                        lines.push(line.clone());
                                        line_meta.push(*meta);
                                    }
                                }
                                let len = agy_rows.len();
                                let mut total_hidden = 0usize;
                                let mut reads = 0usize;
                                let mut edits = 0usize;
                                let mut commands = 0usize;
                                let mut other = 0usize;
                                let mut failed = 0usize;
                                for r in &agy_rows[2..len - 2] {
                                    total_hidden += r.count;
                                    if r.status == ToolStatus::Error {
                                        failed += r.count;
                                    } else {
                                        match r.cat {
                                            ToolCategory::Explore => reads += r.count,
                                            ToolCategory::Edit => edits += r.count,
                                            ToolCategory::Command => commands += r.count,
                                            ToolCategory::Thought | ToolCategory::Other => {
                                                other += r.count
                                            }
                                        }
                                    }
                                }
                                let mut parts = Vec::new();
                                if reads > 0 {
                                    parts.push(format!("{reads} reads"));
                                }
                                if edits > 0 {
                                    parts.push(format!("{edits} edits"));
                                }
                                if commands > 0 {
                                    parts.push(format!("{commands} commands"));
                                }
                                if other > 0 {
                                    parts.push(format!("{other} tools"));
                                }
                                if failed > 0 {
                                    parts.push(format!("{failed} failed"));
                                }
                                let summary = if parts.is_empty() {
                                    format!("… {total_hidden} more actions … (Ctrl+T)")
                                } else {
                                    format!(
                                        "… {total_hidden} more actions ({}) … (Ctrl+T)",
                                        parts.join(", ")
                                    )
                                };
                                lines.push(Line::from(Span::styled(
                                    truncate_chars(&summary, content_width),
                                    Style::default().fg(t.c(&t.muted)),
                                )));
                                line_meta.push(LineWrapMeta::default());
                                for r in &agy_rows[len - 2..] {
                                    for (line, meta) in &r.rows {
                                        lines.push(line.clone());
                                        line_meta.push(*meta);
                                    }
                                }
                            }
                            lines.push(Line::from(""));
                            line_meta.push(LineWrapMeta::default());
                        }
                        ToolStyle::Tree => {
                            let only_explore = group.iter().all(|m| {
                                infer_tool_category(m, strip_prefix(&m.content)) == ToolCategory::Explore
                            });
                            let header = if only_explore {
                                format!("• Изучено ({})", group.len())
                            } else {
                                format!("• Действия ({})", group.len())
                            };
                            lines.push(Line::from(Span::styled(
                                header,
                                Style::default()
                                    .fg(t.c(&t.muted))
                                    .add_modifier(Modifier::BOLD),
                            )));
                            line_meta.push(LineWrapMeta::default());

                            let show_all = view.show_tool_details || group.len() <= 3;
                            let render_item = |out: &mut Vec<Line<'static>>,
                                               meta_out: &mut Vec<LineWrapMeta>,
                                               item: &ChatMessage| {
                                let clean_item = strip_prefix(&item.content);
                                let status = infer_tool_status(item, clean_item);
                                let st = match status {
                                    ToolStatus::Error => Style::default().fg(t.c(&t.err_color)),
                                    ToolStatus::Thought => Style::default().fg(t.c(&t.muted)),
                                    ToolStatus::Running => Style::default().fg(t.c(&t.warn_color)),
                                    ToolStatus::Success => Style::default().fg(t.c(&t.tool_color)),
                                };
                                let dot = tool_dot_span(status, t);
                                for (i, (part, join)) in markdown::wrap_plain_with_joins(
                                    clean_item,
                                    content_width.saturating_sub(6),
                                )
                                .into_iter()
                                .enumerate()
                                {
                                    if i == 0 {
                                        out.push(Line::from(vec![
                                            Span::styled("  └ ", Style::default().fg(t.c(&t.muted))),
                                            dot.clone(),
                                            Span::styled(part, st),
                                        ]));
                                        meta_out.push(LineWrapMeta {
                                            join_prev: RowWrapJoin::Newline,
                                            cont_prefix_cols: 0,
                                            lead_skip_cols: 6,
                                        });
                                    } else {
                                        out.push(Line::from(vec![
                                            Span::styled("      ", Style::default().fg(t.c(&t.muted))),
                                            Span::styled(part, st),
                                        ]));
                                        meta_out.push(LineWrapMeta {
                                            join_prev: join,
                                            cont_prefix_cols: 6,
                                            lead_skip_cols: 6,
                                        });
                                    }
                                }
                                if let Some(ref diff) = item.tool_diff {
                                    if view.show_tool_details {
                                        push_inline_diff_preview(
                                            out,
                                            meta_out,
                                            diff,
                                            content_width,
                                            t,
                                        );
                                    }
                                }
                            };

                            if show_all {
                                for item in group {
                                    render_item(&mut lines, &mut line_meta, item);
                                }
                            } else {
                                render_item(&mut lines, &mut line_meta, &group[0]);
                                render_item(&mut lines, &mut line_meta, &group[1]);
                                let hidden = group.len() - 3;
                                lines.push(Line::from(Span::styled(
                                    format!("    … ещё {hidden} (Ctrl+T — показать все)"),
                                    Style::default().fg(t.c(&t.muted)),
                                )));
                                line_meta.push(LineWrapMeta::default());
                                render_item(&mut lines, &mut line_meta, &group[group.len() - 1]);
                            }
                            lines.push(Line::from(""));
                            line_meta.push(LineWrapMeta::default());
                        }
                        ToolStyle::Detailed => {
                            for item in group {
                                let clean_item = strip_prefix(&item.content);
                                let status = infer_tool_status(item, clean_item);
                                let cat = infer_tool_category(item, clean_item);
                                let tag = match cat {
                                    ToolCategory::Thought => "[thought] ",
                                    ToolCategory::Explore => "[explore] ",
                                    ToolCategory::Command => "[run] ",
                                    ToolCategory::Edit => "[edit] ",
                                    ToolCategory::Other => "[tool] ",
                                };
                                let st = match status {
                                    ToolStatus::Error => Style::default().fg(t.c(&t.err_color)),
                                    ToolStatus::Thought => Style::default().fg(t.c(&t.muted)),
                                    ToolStatus::Running => Style::default().fg(t.c(&t.warn_color)),
                                    ToolStatus::Success => Style::default().fg(t.c(&t.tool_color)),
                                };
                                let dot = tool_dot_span(status, t);
                                let full_text = format!("{tag}{clean_item}");
                                for (i, (part, join)) in markdown::wrap_plain_with_joins(
                                    &full_text,
                                    content_width.saturating_sub(2),
                                )
                                .into_iter()
                                .enumerate()
                                {
                                    let prefix = if i == 0 { dot.clone() } else { Span::raw("  ") };
                                    lines.push(Line::from(vec![prefix, Span::styled(part, st)]));
                                    line_meta.push(LineWrapMeta {
                                        join_prev: if i == 0 { RowWrapJoin::Newline } else { join },
                                        cont_prefix_cols: if i == 0 { 0 } else { 2 },
                                        lead_skip_cols: 2,
                                    });
                                }
                                if let Some(ref diff) = item.tool_diff {
                                    push_inline_diff_preview(
                                        &mut lines,
                                        &mut line_meta,
                                        diff,
                                        content_width,
                                        t,
                                    );
                                }
                            }
                            lines.push(Line::from(""));
                            line_meta.push(LineWrapMeta::default());
                        }
                    }
                }
                MessageRole::OrchStep { from, to, phase } => {
                    let text = format!(
                        "── {} Оркестратор: {} → {} · {} ──",
                        t.orch_icon,
                        from.label(),
                        to.label(),
                        phase
                    );
                    for (part, join) in markdown::wrap_plain_with_joins(&text, content_width) {
                        lines.push(Line::from(Span::styled(
                            part,
                            Style::default()
                                .fg(t.c(&t.orch_color))
                                .add_modifier(Modifier::BOLD),
                        )));
                        line_meta.push(LineWrapMeta {
                            join_prev: join,
                            cont_prefix_cols: 0,
                            lead_skip_cols: 0,
                        });
                    }
                    msg_idx += 1;
                }
                MessageRole::Bash { command, exit_code } => {
                    let bash_line_start = lines.len();
                    let (badge, badge_color) = match exit_code {
                        Some(0) => (" ✓ 0".to_string(), t.c(&t.ok_color)),
                        Some(code) => (format!(" ✗ {code}"), t.c(&t.err_color)),
                        None => (" …".to_string(), t.c(&t.muted)),
                    };
                    let time_part = msg
                        .response_secs
                        .map(|s| format!(" · {s:.1}s"))
                        .unwrap_or_default();
                    let copy_btn = "[Копировать]";
                    let cmd_budget = content_width
                        .saturating_sub(
                            2 + badge.width() + time_part.width() + 1 + copy_btn.width(),
                        )
                        .max(8);
                    let trunc_cmd = truncate_chars(command, cmd_budget);
                    let btn_col_start =
                        2 + trunc_cmd.width() + badge.width() + time_part.width() + 1;
                    let btn_col_end = btn_col_start + copy_btn.width();
                    let mut header = vec![
                        Span::styled(
                            "$ ",
                            Style::default()
                                .fg(t.c(&t.warn_color))
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            trunc_cmd,
                            Style::default()
                                .fg(t.c(&t.text))
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(badge, Style::default().fg(badge_color)),
                    ];
                    if !time_part.is_empty() {
                        header.push(Span::styled(time_part, Style::default().fg(t.c(&t.muted))));
                    }
                    header.push(Span::raw(" "));
                    header.push(Span::styled(
                        copy_btn,
                        Style::default()
                            .fg(t.c(&t.accent))
                            .add_modifier(Modifier::BOLD),
                    ));
                    lines.push(Line::from(header));
                    line_meta.push(LineWrapMeta::default());

                    if !msg.content.trim().is_empty() {
                        let out_border = Style::default().fg(t.c(&t.code_border));
                        let out_style = Style::default()
                            .fg(t.c(&t.code_fg))
                            .bg(t.c(&t.code_bg));
                        for raw_line in msg.content.lines() {
                            for (w_i, (wrapped, join)) in markdown::wrap_plain_with_joins(
                                raw_line,
                                content_width.saturating_sub(3),
                            )
                            .into_iter()
                            .enumerate()
                            {
                                lines.push(Line::from(vec![
                                    Span::styled("│ ", out_border),
                                    Span::styled(wrapped, out_style),
                                ]));
                                line_meta.push(LineWrapMeta {
                                    join_prev: if w_i == 0 { RowWrapJoin::Newline } else { join },
                                    cont_prefix_cols: if w_i == 0 { 0 } else { 2 },
                                    lead_skip_cols: 0,
                                });
                            }
                        }
                    }
                    let bash_line_end = lines.len().saturating_sub(1);
                    let copy_payload = if msg.content.trim().is_empty() {
                        command.clone()
                    } else {
                        format!("$ {command}\n{}", msg.content.trim_end())
                    };
                    all_copy_blocks.push(FeedCopyBlock {
                        start_line: bash_line_start,
                        end_line: bash_line_end,
                        btn_line: bash_line_start,
                        btn_col_start,
                        btn_col_end,
                        text: copy_payload,
                        label: "bash",
                    });
                    lines.push(Line::from(""));
                    line_meta.push(LineWrapMeta::default());
                    msg_idx += 1;
                }
                MessageRole::System => {
                    for (s_i, (part, join)) in
                        markdown::wrap_plain_with_joins(&format!("• {}", msg.content), content_width)
                            .into_iter()
                            .enumerate()
                    {
                        lines.push(Line::from(Span::styled(
                            part,
                            Style::default().fg(t.c(&t.muted)),
                        )));
                        line_meta.push(LineWrapMeta {
                            join_prev: if s_i == 0 { RowWrapJoin::Newline } else { join },
                            cont_prefix_cols: 0,
                            lead_skip_cols: 0,
                        });
                    }
                    msg_idx += 1;
                }
            }
        }
    }

    let search_matches: Vec<usize> = if let Some(ref sr) = view.search {
        let q = sr.query.trim().to_lowercase();
        if q.is_empty() {
            Vec::new()
        } else {
            lines
                .iter()
                .enumerate()
                .filter_map(|(i, l)| {
                    let row: String = l.spans.iter().map(|s| s.content.as_ref()).collect();
                    row.to_lowercase().contains(&q).then_some(i)
                })
                .collect()
        }
    } else {
        Vec::new()
    };

    let total_lines = lines.len();
    let visible_h = inner.height as usize;
    let (max_scroll, top_offset, lines_below) =
        resolve_feed_scroll(total_lines, visible_h, view.scroll_anchor_top);
    let visible_end = (top_offset + visible_h).min(total_lines);

    let visible_slice = lines[top_offset..visible_end].to_vec();
    f.render_widget(Paragraph::new(visible_slice), inner);

    // Capture exact rendered rows before overlays so text selection copies clean feed text.
    let mut feed_rows: Vec<SelectableRow> = Vec::with_capacity(inner.height as usize);
    {
        let buf = f.buffer_mut();
        for (rel_y, y) in (inner.y..inner.y.saturating_add(inner.height)).enumerate() {
            let mut row = String::new();
            let mut x = inner.x;
            while x < inner.x.saturating_add(inner.width) {
                let Some(cell) = buf.cell((x, y)) else {
                    break;
                };
                let sym = cell.symbol();
                let w = sym.width();
                row.push_str(sym);
                x = x.saturating_add(w.max(1) as u16);
            }
            let meta = line_meta
                .get(top_offset + rel_y)
                .copied()
                .unwrap_or_default();
            feed_rows.push(SelectableRow {
                text: row.trim_end().to_string(),
                join_prev: meta.join_prev,
                cont_prefix_cols: meta.cont_prefix_cols,
                lead_skip_cols: meta.lead_skip_cols,
            });
        }
    }

    // Highlight in-chat search matches across visible feed rows.
    if let Some(ref sr) = view.search {
        let q = sr.query.trim().to_lowercase();
        if !q.is_empty() {
            let buf = f.buffer_mut();
            let norm_bg = t.c(&t.hover_bg);
            let norm_fg = t.c(&t.warn_color);
            let cur_bg = t.c(&t.accent);
            let cur_fg = t.c(&t.bg);
            for (rel_y, row) in feed_rows.iter().enumerate() {
                let abs_idx = top_offset + rel_y;
                let y = inner.y + rel_y as u16;
                let is_cur = sr.active_line == Some(abs_idx);
                for (c0, c1) in find_query_col_ranges(&row.text, &q) {
                    for dx in c0..c1 {
                        let x = inner.x + dx as u16;
                        if x < inner.x + inner.width {
                            if let Some(cell) = buf.cell_mut((x, y)) {
                                let mut st = cell
                                    .style()
                                    .bg(if is_cur { cur_bg } else { norm_bg })
                                    .fg(if is_cur { cur_fg } else { norm_fg });
                                if is_cur {
                                    st = st.add_modifier(Modifier::BOLD);
                                }
                                cell.set_style(st);
                            }
                        }
                    }
                }
            }
        }
    }

    // Subtle scroll-to-bottom indicator pill when scrolled up.
    let mut scroll_bottom_bar = None;
    if lines_below > 0 && inner.height >= 4 && inner.width >= 24 {
        let label = format!(" ↓ К концу (↑ {lines_below}) · End ");
        let pill_w = (label.width() as u16).min(inner.width);
        let pill_x = inner.x + inner.width.saturating_sub(pill_w) / 2;
        let pill_y = inner.y + inner.height - 1;
        let pill_rect = Rect::new(pill_x, pill_y, pill_w, 1);
        f.render_widget(Clear, pill_rect);
        f.render_widget(
            Paragraph::new(Span::styled(
                label,
                Style::default()
                    .fg(t.c(&t.accent))
                    .bg(t.c(&t.surface))
                    .add_modifier(Modifier::BOLD),
            )),
            pill_rect,
        );
        scroll_bottom_bar = Some(pill_rect);
    }

    // Hover tooltip strictly over the assistant dot `•`
    let modal_open = view.chat_list.open
        || view.model_picker.open
        || view.usage_modal.open
        || view.theme_picker.open
        || view.settings_modal.open
        || view.diff_modal.open
        || view.keys_modal.open;
    let no_modal = !modal_open
        && view.active_permission.is_none()
        && view.active_question.is_none()
        && view.active_plan_confirm.is_none();
    let mut tooltip_rect: Option<Rect> = None;
    if no_modal {
        if let Some((mx, my)) = view.mouse_pos {
            if my >= inner.y
                && my < inner.y + inner.height
                && mx >= inner.x
                && mx <= inner.x.saturating_add(1)
            {
                if let Some(anchor) = dot_anchors.iter().find(|a| {
                    a.line_idx >= top_offset
                        && a.line_idx < visible_end
                        && inner.y + (a.line_idx - top_offset) as u16 == my
                }) {
                    tooltip_rect = render_dot_tooltip(f, inner, anchor, my, t, border_type);
                }
            }
        }
    }

    let span_overlaps_rect = |x0: u16, x1: u16, y: u16, r: Rect| -> bool {
        y >= r.y && y < r.y.saturating_add(r.height) && x0 < r.x.saturating_add(r.width) && x1 > r.x
    };

    // Map visible links to screen coordinates (excluding areas covered by overlays/pills/modals).
    let screen_links: Vec<ScreenLink> = if modal_open {
        Vec::new()
    } else {
        all_links
            .into_iter()
            .filter(|l| l.line_idx >= top_offset && l.line_idx < visible_end)
            .filter_map(|l| {
                let y = inner.y + (l.line_idx - top_offset) as u16;
                let x_start = inner.x + l.start_col as u16;
                let x_end = (inner.x + l.end_col as u16).min(inner.x + inner.width);
                if x_start >= x_end {
                    return None;
                }
                if scroll_bottom_bar.is_some_and(|r| span_overlaps_rect(x_start, x_end, y, r)) {
                    return None;
                }
                if tooltip_rect.is_some_and(|r| span_overlaps_rect(x_start, x_end, y, r)) {
                    return None;
                }
                Some(ScreenLink {
                    y,
                    x_start,
                    x_end,
                    url: l.url,
                    link_id: l.link_id,
                })
            })
            .collect()
    };

    // Map visible copyable blocks ([Копировать] button & Ctrl+Click block bounds).
    let screen_copy_blocks: Vec<ScreenCopyBlock> = if modal_open || visible_end == 0 {
        Vec::new()
    } else {
        all_copy_blocks
            .into_iter()
            .filter(|b| b.end_line >= top_offset && b.start_line < visible_end)
            .map(|b| {
                let y_start = inner.y + b.start_line.saturating_sub(top_offset) as u16;
                let y_end = inner.y
                    + (b.end_line.min(visible_end.saturating_sub(1)) - top_offset) as u16;
                let (btn_y, btn_x_start, btn_x_end) =
                    if b.btn_line >= top_offset && b.btn_line < visible_end {
                        let by = inner.y + (b.btn_line - top_offset) as u16;
                        let bx0 = inner.x + b.btn_col_start as u16;
                        let bx1 = (inner.x + b.btn_col_end as u16).min(inner.x + inner.width);
                        let occluded = bx0 >= bx1
                            || scroll_bottom_bar
                                .is_some_and(|r| span_overlaps_rect(bx0, bx1, by, r))
                            || tooltip_rect.is_some_and(|r| span_overlaps_rect(bx0, bx1, by, r));
                        if occluded {
                            (by, 0, 0)
                        } else {
                            (by, bx0, bx1)
                        }
                    } else {
                        (y_start, 0, 0)
                    };
                ScreenCopyBlock {
                    y_start,
                    y_end,
                    btn_y,
                    btn_x_start,
                    btn_x_end,
                    text: b.text,
                    label: b.label,
                }
            })
            .collect()
    };

    // Visually highlight active mouse text selection.
    if !modal_open {
        if let Some((a, b)) = view.feed_selection {
            highlight_mouse_rect_selection(f.buffer_mut(), inner, a, b, t.c(&t.selection_bg));
        }
    }

    // Visually highlight all screen segments of the currently hovered link or copy button.
    if !modal_open {
        let hover_fg = t.c(&t.text);
        let hover_bg = t.c(&t.hover_bg);
        let hovered_id = view.mouse_pos.and_then(|(mx, my)| {
            screen_links
                .iter()
                .find(|l| my == l.y && mx >= l.x_start && mx < l.x_end)
                .map(|l| l.link_id)
        });
        if let Some(hid) = hovered_id {
            let buf = f.buffer_mut();
            for l in screen_links.iter().filter(|l| l.link_id == hid) {
                for x in l.x_start..l.x_end {
                    if let Some(cell) = buf.cell_mut((x, l.y)) {
                        let st = cell
                            .style()
                            .fg(hover_fg)
                            .bg(hover_bg)
                            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED);
                        cell.set_style(st);
                    }
                }
            }
        } else if let Some((mx, my)) = view.mouse_pos {
            if let Some(cb) = screen_copy_blocks.iter().find(|b| {
                b.btn_x_start < b.btn_x_end
                    && my == b.btn_y
                    && mx >= b.btn_x_start
                    && mx < b.btn_x_end
            }) {
                let buf = f.buffer_mut();
                for x in cb.btn_x_start..cb.btn_x_end {
                    if let Some(cell) = buf.cell_mut((x, cb.btn_y)) {
                        let st = cell
                            .style()
                            .fg(hover_fg)
                            .bg(hover_bg)
                            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED);
                        cell.set_style(st);
                    }
                }
            }
        }
    }

    // Capture exact styled cells for OSC 8 native hyperlink overlays.
    let mut osc8_runs: Vec<Osc8Run> = Vec::with_capacity(screen_links.len());
    if !screen_links.is_empty() {
        let buf = f.buffer_mut();
        for l in &screen_links {
            let mut cells = Vec::new();
            let mut x = l.x_start;
            while x < l.x_end {
                let Some(cell) = buf.cell((x, l.y)) else {
                    break;
                };
                let sym = cell.symbol().to_string();
                let step = (sym.width().max(1)) as u16;
                cells.push(Osc8Cell {
                    symbol: sym,
                    style: cell.style(),
                });
                x = x.saturating_add(step);
            }
            if !cells.is_empty() {
                osc8_runs.push(Osc8Run {
                    y: l.y,
                    x_start: l.x_start,
                    url: l.url.clone(),
                    link_id: l.link_id,
                    cells,
                });
            }
        }
    }

    FeedRenderResult {
        max_scroll,
        links: screen_links,
        copy_blocks: screen_copy_blocks,
        scroll_bottom_bar,
        osc8_runs,
        cursor_pos: None,
        area: Rect::default(),
        feed_rect: inner,
        feed_rows,
        input_rect: Rect::default(),
        input_rows: Vec::new(),
        input_row_map: Vec::new(),
        search_matches,
    }
}

fn push_inline_diff_preview(
    out: &mut Vec<Line<'static>>,
    meta_out: &mut Vec<LineWrapMeta>,
    diff: &str,
    content_width: usize,
    t: &Theme,
) {
    let max_preview = 18usize;
    let total = diff.lines().count();
    for raw in diff.lines().take(max_preview) {
        let st = if raw.starts_with("+++") || raw.starts_with("---") || raw.starts_with("diff ") {
            Style::default()
                .fg(t.c(&t.muted))
                .add_modifier(Modifier::BOLD)
        } else if raw.starts_with("@@") {
            Style::default().fg(t.c(&t.accent))
        } else if raw.starts_with('+') {
            Style::default().fg(t.c(&t.ok_color))
        } else if raw.starts_with('-') {
            Style::default().fg(t.c(&t.err_color))
        } else {
            Style::default().fg(t.c(&t.muted))
        };
        out.push(Line::from(Span::styled(
            format!("    {}", truncate_chars(raw, content_width.saturating_sub(5))),
            st,
        )));
        meta_out.push(LineWrapMeta::default());
    }
    if total > max_preview {
        out.push(Line::from(Span::styled(
            format!("    … ещё {} строк diff (/diff или Ctrl+D — весь diff)", total - max_preview),
            Style::default().fg(t.c(&t.muted)),
        )));
        meta_out.push(LineWrapMeta::default());
    }
}

fn find_query_col_ranges(row: &str, q_low: &str) -> Vec<(usize, usize)> {
    let q_chars: Vec<char> = q_low.chars().collect();
    if q_chars.is_empty() {
        return Vec::new();
    }
    let mut row_chars: Vec<(usize, usize, char)> = Vec::new();
    let mut col = 0usize;
    for ch in row.chars() {
        let w = ch.width().unwrap_or(1).max(1);
        let lc = ch.to_lowercase().next().unwrap_or(ch);
        row_chars.push((col, col + w, lc));
        col += w;
    }
    if row_chars.len() < q_chars.len() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + q_chars.len() <= row_chars.len() {
        if (0..q_chars.len()).all(|k| row_chars[i + k].2 == q_chars[k]) {
            out.push((row_chars[i].0, row_chars[i + q_chars.len() - 1].1));
            i += q_chars.len();
        } else {
            i += 1;
        }
    }
    out
}

fn render_search_bar(
    f: &mut Frame,
    area: Rect,
    sr: &ChatSearchView<'_>,
    t: &Theme,
) {
    if area.height == 0 || area.width < 12 {
        return;
    }
    let bg = t.c(&t.surface);
    let count_str = if sr.total == 0 {
        if sr.query.is_empty() {
            String::new()
        } else {
            "  0/0".to_string()
        }
    } else {
        format!("  {}/{}", sr.current + 1, sr.total)
    };
    let hint = if sr.typing {
        "  Enter/↓: след · ↑: пред · Tab: к тексту · Esc"
    } else {
        "  n/↓: след · N/↑: пред · /: ввод · Esc"
    };
    let head = " Поиск: ";
    let avail = (area.width as usize)
        .saturating_sub(head.width() + count_str.width() + hint.width() + 2)
        .max(4);
    let spans = vec![
        Span::styled(
            head,
            Style::default()
                .fg(t.c(&t.accent))
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            truncate_chars(sr.query, avail),
            Style::default().fg(t.c(&t.text)).bg(bg),
        ),
        Span::styled(
            count_str,
            Style::default()
                .fg(if sr.total == 0 && !sr.query.is_empty() {
                    t.c(&t.err_color)
                } else {
                    t.c(&t.ok_color)
                })
                .bg(bg),
        ),
        Span::styled(hint, Style::default().fg(t.c(&t.muted)).bg(bg)),
    ];
    f.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(bg)),
        area,
    );
}

fn render_dot_tooltip(
    f: &mut Frame,
    inner: Rect,
    anchor: &DotAnchor,
    screen_y: u16,
    theme: &Theme,
    border_type: BorderType,
) -> Option<Rect> {
    if inner.width < 12 || inner.height < 4 {
        return None;
    }
    let dot_color = match anchor.agent {
        AgentKind::Gemini => theme.c(&theme.gemini_color),
        AgentKind::Gpt => theme.c(&theme.gpt_color),
    };
    let model_name = anchor.model.as_deref().unwrap_or("default");
    let title_str = format!(" • {} · {} ", anchor.agent.label(), model_name);
    let mut meta_str = format!(" {} ", anchor.time_str);
    if let Some(secs) = anchor.response_secs {
        meta_str.push_str(&format!("· {secs:.1}s "));
    }
    if let Some(tps) = anchor.tokens_per_sec {
        meta_str.push_str(&format!("· {tps:.1} tok/s "));
    }

    let content_w = title_str.width().max(meta_str.width()) as u16 + 2;
    let avail_w = inner.width.saturating_sub(3);
    let box_w = content_w.min(avail_w).max(10).min(inner.width);
    let box_h = 4u16.min(inner.height);
    let x = (inner.x + 3).min(inner.x + inner.width.saturating_sub(box_w));
    let y = screen_y.min(inner.y + inner.height.saturating_sub(box_h));
    let rect = Rect::new(x, y, box_w, box_h);

    f.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(Style::default().fg(dot_color))
        .style(Style::default().bg(theme.c(&theme.surface)));

    let lines = vec![
        Line::from(Span::styled(
            truncate_chars(title_str.trim(), box_w.saturating_sub(2) as usize),
            Style::default().fg(dot_color).add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            truncate_chars(meta_str.trim(), box_w.saturating_sub(2) as usize),
            Style::default().fg(theme.c(&theme.muted)),
        )),
    ];
    f.render_widget(Paragraph::new(lines).block(block), rect);
    Some(rect)
}

fn render_tasks_panel(f: &mut Frame, area: Rect, view: &UiView<'_>) {
    if view.tasks.is_empty() || area.height == 0 || area.width < 12 {
        return;
    }
    let t = view.theme;
    let total = view.tasks.len();
    let done_cnt = view
        .tasks
        .iter()
        .filter(|s| s.status == TaskStatus::Done)
        .count();
    let active_step = view
        .tasks
        .iter()
        .find(|s| s.status == TaskStatus::InProgress)
        .or_else(|| view.tasks.iter().find(|s| s.status == TaskStatus::Pending));

    let bg = t.c(&t.bg);
    let max_w = area.width.saturating_sub(2) as usize;
    let mut out_lines: Vec<Line<'static>> = Vec::new();
    let label_core = format!("{done_cnt}/{total} steps");
    let shimmer_full = if let Some(step) = active_step {
        let step_avail = max_w.saturating_sub(label_core.width() + 8);
        if step_avail > 4 {
            format!("{label_core} · {}", truncate_chars(&step.title, step_avail))
        } else {
            label_core
        }
    } else {
        label_core
    };

    let mut head_spans = Vec::new();
    let used;
    if view.busy_label.is_some() {
        let frame = SPINNER_FRAMES[view.spinner_tick % SPINNER_FRAMES.len()];
        head_spans.push(Span::styled(
            format!(" {frame} "),
            Style::default().fg(t.c(&t.warn_color)).bg(bg),
        ));
        let clipped_shimmer = truncate_chars(&shimmer_full, max_w.saturating_sub(3));
        used = 3 + clipped_shimmer.width();
        head_spans.extend(shimmer_spans(
            &clipped_shimmer,
            view.spinner_tick,
            t.c(&t.muted),
            shimmer_peak_color(t),
            Some(bg),
            false,
        ));
    } else {
        let clipped_head = truncate_chars(&format!(" ⠿ {shimmer_full}"), max_w);
        used = clipped_head.width();
        head_spans.push(Span::styled(
            clipped_head,
            Style::default()
                .fg(t.c(&t.text))
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ));
    }
    let toggle_hint = if t.tasks_style == TasksStyle::Compact {
        ""
    } else if view.tasks_expanded {
        "  (Ctrl+G — свернуть)"
    } else {
        "  (Ctrl+G — развернуть)"
    };
    if !toggle_hint.is_empty() && used + toggle_hint.width() <= max_w {
        head_spans.push(Span::styled(
            toggle_hint,
            Style::default().fg(t.c(&t.muted)).bg(bg),
        ));
    }
    out_lines.push(Line::from(head_spans));

    if area.height > 1 && view.tasks_expanded && t.tasks_style == TasksStyle::Expanded {
        let max_rows = (area.height - 1) as usize;
        for (i, step) in view.tasks.iter().take(max_rows).enumerate() {
            let (glyph, g_col) = match step.status {
                TaskStatus::Done => ("✓ ", t.c(&t.ok_color)),
                TaskStatus::InProgress => ("● ", t.c(&t.warn_color)),
                TaskStatus::Pending => ("○ ", t.c(&t.muted)),
                TaskStatus::Failed => ("✗ ", t.c(&t.err_color)),
                TaskStatus::Skipped => ("– ", t.c(&t.muted)),
            };
            let prefix = if i == 0 { "  └ " } else { "    " };
            let title_style = match step.status {
                TaskStatus::InProgress => Style::default().fg(t.c(&t.warn_color)).bg(bg),
                TaskStatus::Pending => Style::default().fg(t.c(&t.text)).bg(bg),
                TaskStatus::Failed => Style::default().fg(t.c(&t.err_color)).bg(bg),
                TaskStatus::Done | TaskStatus::Skipped => {
                    Style::default().fg(t.c(&t.muted)).bg(bg)
                }
            };
            out_lines.push(Line::from(vec![
                Span::styled(prefix, Style::default().fg(t.c(&t.muted)).bg(bg)),
                Span::styled(glyph, Style::default().fg(g_col).bg(bg)),
                Span::styled(
                    truncate_chars(&step.title, max_w.saturating_sub(6)),
                    title_style,
                ),
            ]));
        }
    }

    f.render_widget(
        Paragraph::new(out_lines).style(Style::default().bg(bg)),
        area,
    );
}

fn render_queued_prompt_bar(
    f: &mut Frame,
    area: Rect,
    count: usize,
    preview: &str,
    t: &Theme,
) {
    if area.height == 0 || area.width < 12 {
        return;
    }
    let bg = t.c(&t.bg);
    let head = format!(" ↳ В очереди ({count}): ");
    let hint = "  (Alt+↑ — вернуть)";
    let one_line = preview.replace(['\r', '\n'], " ");
    let avail = (area.width as usize)
        .saturating_sub(head.width() + hint.width() + 2)
        .max(4);
    let clipped = format!("«{}»", truncate_chars(one_line.trim(), avail));
    let mut spans = vec![
        Span::styled(
            head,
            Style::default()
                .fg(t.c(&t.accent))
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(clipped, Style::default().fg(t.c(&t.text)).bg(bg)),
    ];
    if area.width as usize >= 36 {
        spans.push(Span::styled(hint, Style::default().fg(t.c(&t.muted)).bg(bg)));
    }
    f.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(bg)),
        area,
    );
}

fn render_pinned_thinking_bar(f: &mut Frame, area: Rect, view: &UiView<'_>) {
    let Some(label) = view.busy_label else {
        return;
    };
    let t = view.theme;
    let bg = t.c(&t.bg);
    let frame = SPINNER_FRAMES[view.spinner_tick % SPINNER_FRAMES.len()];
    let secs = view.busy_elapsed_secs.unwrap_or(0);
    let tps_part = view
        .live_tps
        .map(|tps| format!(" · {tps:.1} tok/s"))
        .unwrap_or_default();

    let send_part = format!(" · Alt+I: {}", view.config.busy_send_mode.short_label());
    let suffix = format!(" ({secs}s{tps_part}{send_part} · esc — стоп)");
    let label_budget = (area.width as usize)
        .saturating_sub(3 + suffix.width())
        .max(6);
    let clipped_label = truncate_chars(label, label_budget);
    let mut spans = vec![Span::styled(
        format!(" {frame} "),
        Style::default().fg(t.c(&t.warn_color)).bg(bg),
    )];
    spans.extend(shimmer_spans(
        &clipped_label,
        view.spinner_tick,
        t.c(&t.muted),
        shimmer_peak_color(t),
        Some(bg),
        false,
    ));
    let used = 3 + clipped_label.width();
    let rem = (area.width as usize).saturating_sub(used);
    if rem > 3 {
        spans.push(Span::styled(
            truncate_chars(&suffix, rem),
            Style::default().fg(t.c(&t.muted)).bg(bg),
        ));
    }

    f.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(bg)),
        area,
    );
}

fn render_pending_images_bar(
    f: &mut Frame,
    area: Rect,
    images: &[String],
    theme: &Theme,
) {
    let names: Vec<String> = images
        .iter()
        .map(|p| {
            std::path::Path::new(p)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(p)
                .to_string()
        })
        .collect();
    let max_names = area.width.saturating_sub(32).max(8) as usize;
    let line = Line::from(vec![
        Span::styled(
            format!(" 🖼 Фото ({}): ", images.len()),
            Style::default()
                .fg(theme.c(&theme.accent))
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            truncate_chars(&names.join(", "), max_names),
            Style::default().fg(theme.c(&theme.text)),
        ),
        Span::styled(
            "  ·  Ctrl+X — очистить",
            Style::default().fg(theme.c(&theme.muted)),
        ),
    ]);
    f.render_widget(
        Paragraph::new(line).style(Style::default().bg(theme.c(&theme.surface))),
        area,
    );
}

fn render_plan_confirm_overlay(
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
        let x = (inner.x + 3 + pv.revision_buf.width() as u16).min(inner.x + inner.width.saturating_sub(1));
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

fn render_permission_overlay(
    f: &mut Frame,
    area: Rect,
    perm: &PermissionOverlayView<'_>,
    theme: &Theme,
    border_type: BorderType,
) {
    let title = format!(" ⚠ Подтверждение [{}] · {} ", perm.agent.label(), perm.title);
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

fn render_question_overlay(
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
        let x = (inner.x + 14 + qv.custom_buf.width() as u16).min(inner.x + inner.width.saturating_sub(1));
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
        let mut spans = vec![Span::styled(format!("{lead}{check}{}. {}", idx + 1, opt.label), st)];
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

fn render_completion_box(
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct InputVisualLine {
    has_lead_prefix: bool,
    indent_cols: usize,
    text: String,
    raw_row: usize,
    seg_start: usize,
    seg_end: usize,
    join_prev: RowWrapJoin,
}

struct InputLayout {
    lines: Vec<InputVisualLine>,
    cursor_row: usize,
    cursor_col: usize,
}

#[derive(Default)]
struct InputRenderResult {
    cursor_pos: Option<(u16, u16)>,
    inner_rect: Rect,
    rows: Vec<SelectableRow>,
    row_map: Vec<InputRowMap>,
}

fn char_display_width(c: char) -> usize {
    if c == '\t' {
        4
    } else {
        c.width().unwrap_or(1)
    }
}

fn layout_input_lines(
    raw_lines: &[String],
    inner_width: usize,
    _bash_mode: bool,
    cur_row: usize,
    cur_col: usize,
    indent_cont: bool,
) -> InputLayout {
    let w = inner_width.max(4);
    let mut out_lines: Vec<InputVisualLine> = Vec::new();
    let mut vis_cur_row = 0usize;
    let mut vis_cur_col = 2usize;

    for (row_idx, line) in raw_lines.iter().enumerate() {
        let mut is_first_seg = true;
        let chars: Vec<char> = line.chars().collect();
        let mut seg_start = 0usize;

        loop {
            let has_lead_prefix = row_idx == 0 && is_first_seg;
            let indent_cols = if has_lead_prefix || indent_cont { 2 } else { 0 };
            let cap_w = w.saturating_sub(indent_cols).max(2);

            let mut raw_end = seg_start;
            let mut raw_w = 0usize;
            while raw_end < chars.len() {
                let cw = char_display_width(chars[raw_end]);
                if raw_w + cw > cap_w && raw_end > seg_start {
                    break;
                }
                raw_w += cw;
                raw_end += 1;
            }

            let seg_end = if raw_end < chars.len() {
                if chars[raw_end].is_whitespace() && !chars[raw_end - 1].is_whitespace() {
                    // Word filled cap_w right up to a separator space: absorb the single space
                    // so the next visual line starts flush-left at the next word.
                    raw_end + 1
                } else if let Some(ws_idx) =
                    (seg_start..raw_end).rfind(|&i| chars[i].is_whitespace())
                {
                    if chars[seg_start..ws_idx].iter().any(|c| !c.is_whitespace()) {
                        ws_idx + 1
                    } else {
                        raw_end
                    }
                } else {
                    raw_end
                }
            } else {
                raw_end
            };

            let used_w: usize = chars[seg_start..seg_end]
                .iter()
                .copied()
                .map(char_display_width)
                .sum();

            let vis_idx = out_lines.len();
            let mut seg_str = String::new();
            let mut disp_end = seg_end;
            if used_w > cap_w && disp_end > seg_start && chars[disp_end - 1].is_whitespace() {
                disp_end -= 1;
            }
            for &ch in &chars[seg_start..disp_end] {
                if ch == '\t' {
                    seg_str.push_str("    ");
                } else {
                    seg_str.push(ch);
                }
            }
            let join_prev = if is_first_seg {
                RowWrapJoin::Newline
            } else if seg_start > 0 && chars[seg_start - 1].is_whitespace() {
                RowWrapJoin::SoftSpace
            } else {
                RowWrapJoin::SoftDirect
            };
            out_lines.push(InputVisualLine {
                has_lead_prefix,
                indent_cols,
                text: seg_str,
                raw_row: row_idx,
                seg_start,
                seg_end: disp_end,
                join_prev,
            });

            if row_idx == cur_row {
                let at_end = seg_end == chars.len();
                if cur_col >= seg_start && (cur_col < seg_end || (at_end && cur_col == seg_end)) {
                    if at_end && cur_col == seg_end && indent_cols + used_w >= w {
                        let next_indent = if indent_cont { 2 } else { 0 };
                        out_lines.push(InputVisualLine {
                            has_lead_prefix: false,
                            indent_cols: next_indent,
                            text: String::new(),
                            raw_row: row_idx,
                            seg_start: seg_end,
                            seg_end,
                            join_prev: if seg_end > 0 && chars[seg_end - 1].is_whitespace() {
                                RowWrapJoin::SoftSpace
                            } else {
                                RowWrapJoin::SoftDirect
                            },
                        });
                        vis_cur_row = out_lines.len() - 1;
                        vis_cur_col = next_indent;
                    } else {
                        let cols_before: usize = chars[seg_start..cur_col]
                            .iter()
                            .copied()
                            .map(char_display_width)
                            .sum();
                        vis_cur_row = vis_idx;
                        vis_cur_col = indent_cols + cols_before;
                    }
                }
            }

            is_first_seg = false;
            if seg_end >= chars.len() {
                break;
            }
            seg_start = seg_end;
        }
    }

    if out_lines.is_empty() {
        out_lines.push(InputVisualLine {
            has_lead_prefix: true,
            indent_cols: 2,
            text: String::new(),
            raw_row: 0,
            seg_start: 0,
            seg_end: 0,
            join_prev: RowWrapJoin::Newline,
        });
        vis_cur_col = 2;
    }

    InputLayout {
        lines: out_lines,
        cursor_row: vis_cur_row,
        cursor_col: vis_cur_col,
    }
}

fn render_input_box(
    f: &mut Frame,
    area: Rect,
    view: &UiView<'_>,
    layout: &InputLayout,
    border_type: BorderType,
) -> InputRenderResult {
    let t = view.theme;
    let surface_bg = match t.input_style {
        InputBoxStyle::Surface | InputBoxStyle::Boxed => t.c(&t.surface),
        InputBoxStyle::Dividers => t.c(&t.bg),
    };

    if area.width < 4 || area.height == 0 {
        return InputRenderResult::default();
    }

    let inner = match t.input_style {
        InputBoxStyle::Surface => {
            f.render_widget(Block::default().style(Style::default().bg(surface_bg)), area);
            let (top_pad, bot_pad) = if area.height >= 3 { (1u16, 1u16) } else { (0, 0) };
            Rect::new(
                area.x.saturating_add(1),
                area.y.saturating_add(top_pad),
                area.width.saturating_sub(2),
                area.height.saturating_sub(top_pad + bot_pad).max(1),
            )
        }
        InputBoxStyle::Dividers => {
            let block = if area.height >= 3 {
                Block::default()
                    .borders(Borders::TOP | Borders::BOTTOM)
                    .border_style(Style::default().fg(t.c(&t.border)))
                    .style(Style::default().bg(surface_bg))
            } else {
                Block::default().style(Style::default().bg(surface_bg))
            };
            let b_inner = block.inner(area);
            f.render_widget(block, area);
            Rect::new(
                area.x.saturating_add(1),
                b_inner.y,
                area.width.saturating_sub(2),
                b_inner.height.max(1),
            )
        }
        InputBoxStyle::Boxed => {
            let block = if area.height >= 3 {
                Block::default()
                    .borders(Borders::ALL)
                    .border_type(border_type)
                    .border_style(Style::default().fg(t.c(&t.border_active)))
                    .style(Style::default().bg(surface_bg))
            } else {
                Block::default().style(Style::default().bg(surface_bg))
            };
            let b_inner = block.inner(area);
            f.render_widget(block, area);
            Rect::new(
                b_inner.x.max(area.x.saturating_add(1)),
                b_inner.y,
                area.width.saturating_sub(2),
                b_inner.height.max(1),
            )
        }
    };

    let visible_rows = inner.height.max(1) as usize;
    let start_row = layout
        .cursor_row
        .saturating_sub(visible_rows.saturating_sub(1));

    let (lead_sym, lead_color) = if view.bash_mode {
        ("$ ", t.c(&t.warn_color))
    } else if t.preset == ThemePreset::Agy || t.input_style == InputBoxStyle::Dividers {
        ("> ", t.c(&t.user_color))
    } else {
        ("› ", t.c(&t.muted))
    };
    let lead_span = Span::styled(
        lead_sym,
        Style::default()
            .fg(lead_color)
            .bg(surface_bg)
            .add_modifier(Modifier::BOLD),
    );

    let placeholder = if view.bash_mode {
        "команда bash... (Enter — выполнить, Esc или Backspace — выход)"
    } else {
        "Напиши запрос, ! bash или /команду..."
    };

    let is_empty_input = view.input_lines.len() == 1 && view.input_lines[0].is_empty();
    let visible_slice: Vec<&InputVisualLine> = layout
        .lines
        .iter()
        .skip(start_row)
        .take(visible_rows)
        .collect();

    let mut rows: Vec<SelectableRow> = Vec::with_capacity(visible_slice.len());
    let mut row_map: Vec<InputRowMap> = Vec::with_capacity(visible_slice.len());

    let display_lines: Vec<Line<'static>> = if is_empty_input {
        vec![Line::from(vec![
            lead_span,
            Span::styled(
                truncate_chars(placeholder, inner.width.saturating_sub(2) as usize),
                Style::default().fg(t.c(&t.muted)).bg(surface_bg),
            ),
        ])]
    } else {
        visible_slice
            .iter()
            .map(|vl| {
                let prefix_str = if vl.has_lead_prefix {
                    lead_sym
                } else if vl.indent_cols > 0 {
                    "  "
                } else {
                    ""
                };
                rows.push(SelectableRow {
                    text: format!("{prefix_str}{}", vl.text),
                    join_prev: vl.join_prev,
                    cont_prefix_cols: vl.indent_cols,
                    lead_skip_cols: vl.indent_cols,
                });
                row_map.push(InputRowMap {
                    raw_row: vl.raw_row,
                    seg_start: vl.seg_start,
                    seg_end: vl.seg_end,
                    prefix_cols: vl.indent_cols,
                });
                if vl.has_lead_prefix {
                    Line::from(vec![
                        lead_span.clone(),
                        Span::styled(
                            vl.text.clone(),
                            Style::default().fg(t.c(&t.text)).bg(surface_bg),
                        ),
                    ])
                } else if vl.indent_cols > 0 {
                    Line::from(vec![
                        Span::styled("  ", Style::default().bg(surface_bg)),
                        Span::styled(
                            vl.text.clone(),
                            Style::default().fg(t.c(&t.text)).bg(surface_bg),
                        ),
                    ])
                } else {
                    Line::from(Span::styled(
                        vl.text.clone(),
                        Style::default().fg(t.c(&t.text)).bg(surface_bg),
                    ))
                }
            })
            .collect()
    };

    f.render_widget(Paragraph::new(display_lines), inner);

    // Highlight active prompt selection (mouse or Shift+arrows / Alt+A).
    if !is_empty_input
        && !view.chat_list.open
        && !view.model_picker.open
        && !view.usage_modal.open
        && !view.theme_picker.open
        && !view.settings_modal.open
        && !view.diff_modal.open
        && !view.keys_modal.open
    {
        let sel_bg = t.c(&t.selection_bg);
        if let Some(((r0, c0), (r1, c1))) = view.input_key_selection {
            let buf = f.buffer_mut();
            for (vis_idx, vl) in visible_slice.iter().enumerate() {
                if vl.raw_row < r0 || vl.raw_row > r1 {
                    continue;
                }
                let raw_line = view
                    .input_lines
                    .get(vl.raw_row)
                    .map(String::as_str)
                    .unwrap_or("");
                let raw_chars: Vec<char> = raw_line.chars().collect();
                let seg_end = vl.seg_end.min(raw_chars.len());
                let seg_start = vl.seg_start.min(seg_end);
                let sel_start = if vl.raw_row == r0 { c0 } else { 0 };
                let sel_end = if vl.raw_row == r1 { c1 } else { raw_chars.len() };
                let a = sel_start.max(seg_start).min(seg_end);
                let b = sel_end.max(seg_start).min(seg_end);
                let col_a: usize = raw_chars[seg_start..a]
                    .iter()
                    .copied()
                    .map(char_display_width)
                    .sum();
                let col_b: usize = raw_chars[seg_start..b]
                    .iter()
                    .copied()
                    .map(char_display_width)
                    .sum();
                let y = inner.y + vis_idx as u16;
                if a < b {
                    let x0 = (inner.x + (vl.indent_cols + col_a) as u16)
                        .min(inner.x + inner.width.saturating_sub(1));
                    let x1 = (inner.x + (vl.indent_cols + col_b) as u16)
                        .min(inner.x + inner.width);
                    for x in x0..x1 {
                        if let Some(cell) = buf.cell_mut((x, y)) {
                            cell.set_style(cell.style().bg(sel_bg));
                        }
                    }
                } else if vl.raw_row < r1 && seg_start == seg_end {
                    let x0 = (inner.x + vl.indent_cols as u16)
                        .min(inner.x + inner.width.saturating_sub(1));
                    if let Some(cell) = buf.cell_mut((x0, y)) {
                        cell.set_style(cell.style().bg(sel_bg));
                    }
                }
            }
        }
        if let Some((ma, mb)) = view.input_mouse_selection {
            highlight_mouse_rect_selection(f.buffer_mut(), inner, ma, mb, sel_bg);
        }
    }

    let cursor_pos = if !view.chat_list.open
        && !view.model_picker.open
        && !view.usage_modal.open
        && !view.theme_picker.open
        && !view.settings_modal.open
        && !view.diff_modal.open
        && !view.keys_modal.open
    {
        let x_off = layout.cursor_col as u16;
        let y_off = layout.cursor_row.saturating_sub(start_row) as u16;
        let cx = (inner.x + x_off).min(inner.x + inner.width.saturating_sub(1));
        let cy = (inner.y + y_off).min(inner.y + inner.height.saturating_sub(1));
        f.set_cursor_position((cx, cy));
        Some((cx, cy))
    } else {
        None
    };

    InputRenderResult {
        cursor_pos,
        inner_rect: inner,
        rows,
        row_map,
    }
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

fn render_status_bar(f: &mut Frame, area: Rect, view: &UiView<'_>) {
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
            ChatMode::Gemini => ("Gemini", t.c(&t.text)),
            ChatMode::Gpt => ("GPT", t.c(&t.text)),
            ChatMode::Orch => (view.orch_dir.label(), t.c(&t.text)),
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

    let agy_is_claude = view.config.agy_model.to_ascii_lowercase().contains("claude")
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
    let agy_rem_str = if !view.quota.agy_status.is_empty() {
        view.quota.agy_status.clone()
    } else if let (Some(r5), Some(r7)) = (agy_r5, agy_r7) {
        format!("5h:{r5:.0}% 7d:{r7:.0}%")
    } else if view.quota.agy_5h_tokens > 0 {
        format!("5h:{}", format_tokens(view.quota.agy_5h_tokens))
    } else {
        "OK".to_string()
    };

    let mut base_right_spans = vec![Span::styled(
        view.safety.label().to_ascii_lowercase(),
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
            base_right_spans.push(Span::styled(gem_compact, Style::default().fg(t.c(&t.muted))));
            base_right_spans.push(Span::styled(" · ", Style::default().fg(t.c(&t.muted))));
            base_right_spans.push(Span::styled(
                format!("{gpt_compact} "),
                Style::default().fg(t.c(&t.muted)),
            ));
        }
    }

    let base_right_w: usize = base_right_spans.iter().map(|s| s.content.width()).sum();
    let inline_note = view.notice.map(str::to_string).or_else(|| {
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
            .min(40);
        if notice_budget >= 8 {
            right_spans.push(Span::styled(
                truncate_chars(&msg, notice_budget),
                Style::default().fg(t.c(&t.muted)),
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

    let model_tok = format!(" · {model_label}");
    if used_mode + model_tok.width() <= left_budget {
        used_mode += model_tok.width();
        mode_spans.push(Span::styled(" · ", Style::default().fg(t.c(&t.muted))));
        mode_spans.push(Span::styled(model_label, Style::default().fg(t.c(&t.muted))));
    }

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
            Style::default().fg(t.c(&t.muted)).add_modifier(Modifier::BOLD),
        ));
        mode_spans.push(Span::styled(title_short, Style::default().fg(t.c(&t.text))));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_layout_input_lines_exact_width_cursor_wraps() {
        // inner_width = 10 -> first line has prefix `› ` (2 cols) + 8 chars = full width.
        let lines = vec!["12345678".to_string()];
        let layout = layout_input_lines(&lines, 10, false, 0, 8, false);
        assert_eq!(layout.lines.len(), 2);
        assert!(layout.lines[0].has_lead_prefix);
        assert_eq!(layout.lines[0].text, "12345678");
        assert!(!layout.lines[1].has_lead_prefix);
        assert_eq!(layout.lines[1].text, "");
        assert_eq!(layout.cursor_row, 1);
        assert_eq!(layout.cursor_col, 0);
    }

    #[test]
    fn test_layout_input_lines_tab_expansion_cursor_alignment() {
        let lines = vec!["a\tb".to_string()];
        let layout = layout_input_lines(&lines, 20, false, 0, 2, false);
        assert!(layout.lines[0].has_lead_prefix);
        assert_eq!(layout.lines[0].text, "a    b");
        // prefix (2) + 'a' (1) + '\t' (4) = 7
        assert_eq!(layout.cursor_row, 0);
        assert_eq!(layout.cursor_col, 7);
    }

    #[test]
    fn test_resolve_feed_scroll_stays_anchored_while_streaming() {
        // Following bottom (`None`) advances automatically as lines stream in.
        assert_eq!(resolve_feed_scroll(50, 20, None), (30, 30, 0));
        assert_eq!(resolve_feed_scroll(65, 20, None), (45, 45, 0));

        // Anchored at line 20 (`Some(20)`): viewport stays on line 20 as content grows!
        assert_eq!(resolve_feed_scroll(50, 20, Some(20)), (30, 20, 10));
        assert_eq!(resolve_feed_scroll(65, 20, Some(20)), (45, 20, 25));
        assert_eq!(resolve_feed_scroll(100, 20, Some(20)), (80, 20, 60));

        // Clamps cleanly if content shrinks (e.g., terminal resized taller or cleared).
        assert_eq!(resolve_feed_scroll(25, 20, Some(20)), (5, 5, 0));
        assert_eq!(resolve_feed_scroll(10, 20, Some(20)), (0, 0, 0));
    }

    #[test]
    fn test_layout_input_lines_word_wrap_and_cursor_mapping() {
        // Width 16 -> first row cap = 14 (`› ` takes 2 cols), second row cap = 16.
        // "нужно реализовать отправление" must wrap at spaces without splitting words.
        let lines = vec!["нужно реализовать отправление".to_string()];
        let layout = layout_input_lines(&lines, 16, false, 0, 6, false);
        let pairs: Vec<(bool, String)> = layout
            .lines
            .iter()
            .map(|v| (v.has_lead_prefix, v.text.clone()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                (true, "нужно ".to_string()),
                (false, "реализовать ".to_string()),
                (false, "отправление".to_string()),
            ]
        );
        // Cursor at char 6 ('р' of "реализовать") -> row 1, col 0.
        assert_eq!((layout.cursor_row, layout.cursor_col), (1, 0));

        // Exact cap_w boundary before space: "и у меня сломалось", width = 10 -> row 0 cap = 8.
        let exact = vec!["и у меня сломалось".to_string()];
        let l2 = layout_input_lines(&exact, 10, false, 0, 9, false);
        let pairs2: Vec<(bool, String)> = l2
            .lines
            .iter()
            .map(|v| (v.has_lead_prefix, v.text.clone()))
            .collect();
        assert_eq!(
            pairs2,
            vec![
                (true, "и у меня".to_string()),
                (false, "сломалось".to_string()),
            ]
        );
        assert_eq!((l2.cursor_row, l2.cursor_col), (1, 0));

        // Super-long single word without spaces still wraps cleanly at width.
        let long_word = vec!["супердлинноесловобезпробелов".to_string()];
        let l3 = layout_input_lines(&long_word, 12, false, 0, 0, false);
        assert_eq!(l3.lines.len(), 3);
    }

    #[test]
    fn test_shimmer_spans_wave_progression() {
        let base = Color::Rgb(100, 100, 100);
        let peak = Color::Rgb(200, 220, 255);
        let s0 = shimmer_spans("Exploring 4 files", 2, base, peak, None, false);
        let s1 = shimmer_spans("Exploring 4 files", 12, base, peak, None, false);
        assert!(!s0.is_empty());
        assert_ne!(s0, s1);
        let joined: String = s0.iter().map(|sp| sp.content.as_ref()).collect();
        assert_eq!(joined, "Exploring 4 files");
    }

    #[test]
    fn test_layout_input_lines_agy_indent_and_wrap_joins() {
        let lines = vec![
            "нужно реализовать отправление".to_string(),
            "второй абзац".to_string(),
        ];
        let layout = layout_input_lines(&lines, 18, false, 0, 6, true);
        assert!(layout.lines.len() >= 3);
        assert_eq!(layout.lines[0].indent_cols, 2);
        assert_eq!(layout.lines[0].join_prev, RowWrapJoin::Newline);
        assert_eq!(layout.lines[1].indent_cols, 2);
        assert_eq!(layout.lines[1].join_prev, RowWrapJoin::SoftSpace);
        assert_eq!(layout.cursor_row, 1);
        assert_eq!(layout.cursor_col, 2);
        let second_para = layout
            .lines
            .iter()
            .find(|v| v.raw_row == 1)
            .expect("second raw row present");
        assert_eq!(second_para.join_prev, RowWrapJoin::Newline);
        assert_eq!(second_para.indent_cols, 2);
    }

    #[test]
    fn terminal_frames_with_search_unicode_and_code() {
        use ratatui::{backend::TestBackend, Terminal};
        let theme = Theme::default();
        let config = AppConfig { show_response_stats: false, ..AppConfig::default() };
        let mut thread = DuoThread::new("/work/example".into());
        thread.messages = vec![
            ChatMessage::basic(MessageRole::User, "界🙂 вопрос ".repeat(18)),
            ChatMessage::basic(MessageRole::Assistant(AgentKind::Gpt),
                "**пример** [link](https://example.org)\n\n```rust\nlet n = 1;\n```"),
        ];
        for msg in &mut thread.messages {
            msg.timestamp = chrono::DateTime::UNIX_EPOCH;
        }
        let view = UiView {
            thread: &thread,
            mode: ChatMode::Gpt,
            bash_mode: false,
            orch_dir: OrchDirection::GeminiToGpt,
            safety: SafetyMode::Safe,
            config: &config,
            theme: &theme,
            quota: &Default::default(),
            input_lines: &["ввод 🐈".into()],
            cursor_row: 0,
            cursor_col: 4,
            busy_label: None,
            busy_elapsed_secs: None,
            live_tps: None,
            spinner_tick: 0,
            active_plan_confirm: None,
            active_permission: None,
            active_question: None,
            show_tool_details: false,
            tasks: &[],
            tasks_expanded: false,
            queued_preview: None,
            scroll_anchor_top: None,
            chat_list: &Default::default(),
            model_picker: &Default::default(),
            usage_modal: &Default::default(),
            theme_picker: &Default::default(),
            settings_modal: &Default::default(),
            diff_modal: &Default::default(),
            keys_modal: &Default::default(),
            search: Some(ChatSearchView { query: "пример", typing: false, current: 0, total: 1, active_line: None }),
            project_config_active: false,
            completion: &Default::default(),
            pending_images: &[],
            mouse_pos: None,
            hovered_link: None,
            feed_selection: None,
            input_mouse_selection: None,
            input_key_selection: None,
            notice: None,

        };
        let mut cache = MarkdownRenderCache::default();
        let mut frames = Vec::new();
        for (width, height) in [(80,24),(120,40),(160,50)] {
            let mut terminal = Terminal::new(TestBackend::new(width,height)).unwrap();
            for _ in 0..2 {
                terminal.draw(|f| {
                    let result = render_app(f, &view, &mut cache);
                    assert!(!result.search_matches.is_empty());
                    assert!(!result.copy_blocks.is_empty());
                    assert!(!result.links.is_empty());
                }).unwrap();
                // FNV-1a over the entire cell grid, including styles.
                frames.push(format!("{:?}", terminal.backend().buffer().content)
                    .bytes().fold(0xcbf29ce484222325u64, |h,b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3)));
            }
        }
        assert_eq!(frames, [3449582066648944875, 3449582066648944875, 7756137659533419471, 7756137659533419471, 2714315383014468841, 2714315383014468841]);
    }
}
