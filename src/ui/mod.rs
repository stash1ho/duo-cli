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
use markdown::{render_markdown_rich, CodeBlockSpan, LinkSpan, RenderedMarkdown};
pub use markdown::{LineWrapMeta, RowWrapJoin, SelectableRow};
use model_picker::{render_model_picker_modal, ModelPickerState};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;
use settings_modal::{render_settings_modal, SettingsModalState};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use theme_picker::{render_theme_picker_modal, ThemePickerState};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
use usage_modal::{render_usage_modal, UsageModalState};

const SPINNER_FRAMES: &[&str] = &["⣾", "⣽", "⣻", "⢿", "⡿", "⣟", "⣯", "⣷"];

mod view;
pub use view::*;
mod layout;
pub use layout::render_app;
mod cache;
pub use cache::MarkdownRenderCache;
mod effects;
use effects::shimmer_peak_color;
pub use effects::shimmer_spans;
mod selection;
use selection::highlight_mouse_rect_selection;
mod status;
use status::render_status_bar;
mod overlays;
use overlays::*;
mod panels;
use panels::*;
mod input;
use input::*;
mod chat_feed;
use chat_feed::render_chat_feed;
#[cfg(test)]
mod tests;
