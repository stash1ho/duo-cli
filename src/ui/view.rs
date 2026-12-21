use crate::actions::ActionContextSnapshot;
use crate::actions::ActionId;
use crate::complete::CompletionState;
use crate::config::AppConfig;
pub(crate) use crate::platform::{Osc8Cell, Osc8Run};
use crate::theme::Theme;
use crate::types::{
    AgentKind, ChatMode, DuoThread, OrchDirection, PermissionOption, QuestionItem, QuotaInfo,
    SafetyMode, TaskStep,
};
use crate::ui::chat_list::ChatListState;
use crate::ui::command_palette::CommandPaletteState;
use crate::ui::diff_modal::DiffModalState;
use crate::ui::keys_modal::KeysModalState;
use crate::ui::markdown::SelectableRow;
use crate::ui::model_picker::ModelPickerState;
use crate::ui::settings_modal::SettingsModalState;
use crate::ui::theme_picker::ThemePickerState;
use crate::ui::usage_modal::UsageModalState;
use ratatui::layout::Rect;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct ScreenLink {
    pub y: u16,
    pub x_start: u16,
    pub x_end: u16,
    pub url: String,
    pub link_id: usize,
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
pub struct ScreenDotAnchor {
    pub y: u16,
    pub x_start: u16,
    pub x_end: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenToolGroup {
    pub y: u16,
    pub x_start: u16,
    pub x_end: u16,
    pub group_id: String,
    pub abs_line: usize,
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
    pub hits: super::components::Hits,
    pub max_scroll: usize,
    pub links: Vec<ScreenLink>,
    pub copy_blocks: Vec<ScreenCopyBlock>,
    pub dot_anchors: Vec<ScreenDotAnchor>,
    pub tool_groups: Vec<ScreenToolGroup>,
    pub all_tool_group_lines: Arc<[(String, usize)]>,
    pub resolved_anchor_top: Option<Option<usize>>,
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
    pub confirmation: Option<super::Confirmation>,
    pub thread: &'a DuoThread,
    pub thread_rev: Option<u64>,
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
    pub expanded_tool_groups: &'a HashMap<String, bool>,
    pub tool_groups_ui_rev: u64,
    pub focused_tool_group: Option<&'a str>,
    pub scroll_pin_group: Option<(&'a str, usize)>,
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
    pub command_palette: &'a CommandPaletteState,
    pub recent_actions: &'a VecDeque<ActionId>,
    pub action_ctx: ActionContextSnapshot,
    pub compact_ui: bool,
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

impl UiView<'_> {
    pub fn any_modal_open(&self) -> bool {
        self.confirmation.is_some()
            || self.chat_list.open
            || self.model_picker.open
            || self.usage_modal.open
            || self.theme_picker.open
            || self.settings_modal.open
            || self.diff_modal.open
            || self.keys_modal.open
            || self.command_palette.open
    }

    pub fn any_overlay_open(&self) -> bool {
        self.active_permission.is_some()
            || self.active_question.is_some()
            || self.active_plan_confirm.is_some()
    }
}
