use crate::types::AgentKind;
use crate::ui::markdown::{LineWrapMeta, LinkSpan};
use ratatui::text::Line;

mod cache;
pub(in crate::ui) use cache::FeedRenderCache;
mod render;
pub(super) use render::render_chat_feed;
mod links;
mod messages;
pub(super) mod scrolling;
mod search;
mod selection;
mod tools;

#[derive(Default)]
struct FeedLines {
    lines: Vec<Line<'static>>,
    line_meta: Vec<LineWrapMeta>,
    all_links: Vec<LinkSpan>,
    all_copy_blocks: Vec<FeedCopyBlock>,
    next_link_id_base: usize,
    dot_anchors: Vec<DotAnchor>,
    tool_group_header: Option<(usize, String)>,
}

struct DotAnchor {
    line_idx: usize,
    agent: AgentKind,
    model: Option<String>,
    time_str: String,
    response_secs: Option<f32>,
    tokens_per_sec: Option<f32>,
}

#[derive(Clone)]
struct FeedCopyBlock {
    start_line: usize,
    end_line: usize,
    btn_line: usize,
    btn_col_start: usize,
    btn_col_end: usize,
    text: String,
    label: &'static str,
}
