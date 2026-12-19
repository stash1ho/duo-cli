use ratatui::style::Style;
use ratatui::text::Line;

/// How a visually wrapped line joins with the line immediately above it when copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RowWrapJoin {
    #[default]
    Newline,
    SoftSpace,
    SoftDirect,
}

/// Per-line wrap metadata emitted alongside `RenderedMarkdown::lines`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LineWrapMeta {
    pub join_prev: RowWrapJoin,
    pub cont_prefix_cols: usize,
    pub lead_skip_cols: usize,
}

/// Captured screen row text together with wrap metadata for clean copy extraction.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SelectableRow {
    pub text: String,
    pub join_prev: RowWrapJoin,
    pub cont_prefix_cols: usize,
    pub lead_skip_cols: usize,
}

/// Clickable link hitbox relative to a rendered Markdown block.
#[derive(Debug, Clone)]
pub struct LinkSpan {
    pub line_idx: usize,
    pub start_col: usize,
    pub end_col: usize,
    pub url: String,
    pub link_id: usize,
}

/// Metadata for a fenced code block inside rendered Markdown, with `[Копировать]` button hitbox.
#[derive(Debug, Clone)]
pub struct CodeBlockSpan {
    pub start_line: usize,
    pub end_line: usize,
    pub header_line: usize,
    pub copy_btn_start: usize,
    pub copy_btn_end: usize,
    pub code: String,
}

/// Rendered Markdown lines plus clickable links, copyable code block metadata, and wrap info.
#[derive(Clone)]
pub struct RenderedMarkdown {
    pub lines: Vec<Line<'static>>,
    pub line_meta: Vec<LineWrapMeta>,
    pub links: Vec<LinkSpan>,
    pub code_blocks: Vec<CodeBlockSpan>,
}

/// Shared styles for parsing one block of inline content.
#[derive(Clone, Copy)]
pub(super) struct InlineStyles {
    pub(super) base: Style,
    pub(super) code: Style,
    pub(super) pad_code: bool,
    pub(super) bold: Style,
    pub(super) strike: Style,
    pub(super) link: Style,
}

#[derive(Clone)]
pub(super) struct InlineSeg {
    pub(super) text: String,
    pub(super) style: Style,
    pub(super) link: Option<(String, usize)>,
}
