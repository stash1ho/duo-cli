use crate::backend::bash::{parse_plain_cd, run_bash_command, BashEvent};
use crate::backend::{build_prompt_with_handoff_opts, run_agent_turn, RunOptions};
use crate::complete::{
    complete_commands, complete_files, detect_token_at_cursor, discover_local_skills,
    CompletionItem, CompletionKind, CompletionState,
};
use crate::config::{
    find_project_config, sync_agy_orchestrator_settings, write_project_config_template, AppConfig,
    BusySendMode, KeymapProfile, LinkClickMode, NewChatModePolicy, StartupAction,
    TasksPanelBehavior,
};
use crate::orchestrator::{run_orchestration, OrchEvent, OrchRequest, PlanDecision};
use crate::quota::{apply_agy_quota, fetch_agy_usage, load_all_quotas, AgyQuotaSnapshot};
use crate::store::{
    chat_entry_key, delete_duo_thread, fallback_agy_models, fork_thread, is_agy_orchestrator_model,
    is_empty_thread, list_all_chats, load_agy_models, load_chat_meta, load_codex_models,
    load_duo_thread, load_input_history, load_native_agy_messages, load_native_codex_messages,
    normalize_workspace_path, save_chat_meta, save_input_history, save_thread, save_thread_export,
    sync_thread_with_native,
};
use crate::theme::{Theme, ThemePreset};
use crate::types::{
    truncate_chars, AgentKind, BackendEvent, ChatListEntry, ChatMessage, ChatMode, DuoThread,
    MessageRole, ModelOption, OrchDirection, PermissionRequest, QuestionAnswer, QuestionRequest,
    QuotaInfo, SafetyMode, SteerMessage, TaskStep, ToolCallUpdate,
};
use crate::ui::chat_list::ChatListState;
use crate::ui::diff_modal::{DiffEntry, DiffModalState};
use crate::ui::keys_modal::{match_custom_action, KeysModalState, KeysTab};
use crate::ui::markdown::short_link_label;
use crate::ui::model_picker::{compact_agy_role_short, AgyModelSelection, ModelPickerState};
use crate::ui::settings_modal::{SettingsAction, SettingsModalState, SettingsTab};
use crate::ui::theme_picker::{ThemePickerState, ThemePickerTab};
use crate::ui::usage_modal::UsageModalState;
use crate::ui::{
    render_app, ChatSearchView, InputRowMap, MarkdownRenderCache, Osc8Run, PermissionOverlayView,
    PlanConfirmOverlayView, QuestionOverlayView, RowWrapJoin, ScreenCopyBlock, ScreenLink,
    SelectableRow, UiView,
};
use chrono::Utc;
use crossterm::event::{
    Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use futures::StreamExt;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::Terminal;
use std::collections::{HashSet, VecDeque};
use std::fs;
use std::io::Stdout;
use std::path::{Path, PathBuf};
use std::process::Command as StdCommand;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, oneshot, watch};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::platform::{
    maybe_notify_user, read_clipboard_image, read_clipboard_text, set_pointer, spawn_open_link,
    write_clipboard_text, write_osc8_overlay,
};
mod state;
use state::*;
pub(crate) use state::{App, AppEvent};
mod agents;
mod chat;
mod commands;
mod events;
mod input;
mod modals;
mod render;
mod runtime;
#[cfg(test)]
mod tests;
use agents::lifecycle::compute_effective_tps;
use agents::lifecycle::estimate_tokens;
use input::attachments::extract_at_images;
#[cfg(test)]
use input::selection::extract_selected_text;
