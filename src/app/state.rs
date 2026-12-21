use crate::actions::{ActionContextSnapshot, ActionId};
use crate::backend::bash::BashEvent;
use crate::complete::{discover_local_skills, CompletionItem, CompletionState};
use crate::config::{find_project_config, AppConfig, StartupAction, TasksPanelBehavior};
use crate::orchestrator::{OrchEvent, PlanDecision};
use crate::quota::{AgyQuotaSnapshot, DiskQuotaSnapshot};
use crate::store::{
    fallback_agy_models, list_all_chats_in, load_agy_models, load_codex_models, load_input_history,
    HistoryStore, StorePaths,
};
use crate::theme::Theme;
use crate::types::{
    AgentKind, BackendEvent, ChatListEntry, ChatMode, DuoThread, ModelOption, OrchDirection,
    PermissionRequest, QuestionAnswer, QuestionRequest, QuotaInfo, SafetyMode, SteerMessage,
    TaskStep,
};
use crate::ui::chat_list::ChatListState;
use crate::ui::command_palette::CommandPaletteState;
use crate::ui::diff_modal::{DiffEntry, DiffModalState};
use crate::ui::keys_modal::KeysModalState;
use crate::ui::model_picker::ModelPickerState;
use crate::ui::settings_modal::SettingsModalState;
use crate::ui::theme_picker::ThemePickerState;
use crate::ui::usage_modal::UsageModalState;
use crate::ui::{
    InputRowMap, MarkdownRenderCache, Osc8Run, ScreenCopyBlock, ScreenDotAnchor, ScreenLink,
    ScreenToolGroup, SelectableRow,
};
use ratatui::layout::Rect;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::Instant;
use tokio::sync::{mpsc, oneshot, watch};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SelectionTarget {
    Feed,
    Input,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TextSelection {
    pub(super) target: SelectionTarget,
    pub(super) start: (u16, u16),
    pub(super) end: (u16, u16),
    pub(super) active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct QueuedPrompt {
    pub(super) text: String,
    pub(super) images: Vec<String>,
    pub(super) bash: bool,
}

pub(super) struct ActivePermissionOverlay {
    pub(super) req: PermissionRequest,
    pub(super) selected: usize,
}

pub(super) struct ActiveQuestionOverlay {
    pub(super) req: QuestionRequest,
    pub(super) current_q: usize,
    pub(super) selected_opt: usize,
    pub(super) multi_selected: Vec<bool>,
    pub(super) collected: Vec<QuestionAnswer>,
    pub(super) typing_custom: bool,
    pub(super) custom_buf: String,
}

pub(super) struct ActivePlanConfirmOverlay {
    pub(super) responder: oneshot::Sender<PlanDecision>,
    pub(super) selected: usize,
    pub(super) typing_revision: bool,
    pub(super) revision_buf: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClipboardPasteContext {
    pub(crate) req_id: u64,
    pub(crate) thread_id: String,
    pub(crate) input_epoch: u64,
}

pub(crate) enum AppEvent {
    SingleBackend(u64, AgentKind, BackendEvent),
    Orch(u64, OrchEvent),
    Bash(u64, BashEvent),
    ChatsLoaded(Vec<ChatListEntry>),
    ContinueLatestLoaded(Vec<ChatListEntry>),
    AgyModelsLoaded(Vec<ModelOption>),
    AgyUsageLoaded(AgyQuotaSnapshot),
    // Keep the infrequent full snapshot out of every queued streaming event.
    QuotasLoaded(Box<DiskQuotaSnapshot>),
    SaveError(String),
    FilesCompleted {
        req_id: u64,
        items: Vec<CompletionItem>,
    },
    ClipboardPasted {
        ctx: ClipboardPasteContext,
        payload: crate::platform::ClipboardReadResult,
    },
    DiffLoaded {
        req_id: u64,
        entries: Vec<DiffEntry>,
        notice: Option<String>,
    },
    BashCdResult {
        turn_id: u64,
        command: String,
        result: Option<Result<String, String>>,
    },
}

#[derive(Default)]
pub(super) struct SearchState {
    pub(super) active: bool,
    pub(super) typing: bool,
    pub(super) query: String,
    pub(super) matches: Vec<usize>,
    pub(super) current: usize,
    pub(super) pending_jump: bool,
}

#[derive(Default)]
pub(super) struct ScrollState {
    pub(super) anchor_top: Option<usize>,
    pub(super) max: usize,
    pub(super) anim_target: Option<usize>,
    pub(super) anim_pos: Option<f64>,
    pub(super) bottom_bar: Option<Rect>,
    pub(super) pin_tool_group: Option<(String, usize)>,
}

#[derive(Default)]
pub(super) struct SelectionState {
    pub(super) input_anchor: Option<(usize, usize)>,
    pub(super) mouse: Option<TextSelection>,
}

pub(super) struct InputState {
    pub(super) lines: Vec<String>,
    pub(super) cursor_row: usize,
    pub(super) cursor_col: usize,
    pub(super) prompt_history: Vec<String>,
    pub(super) bash_history: Vec<String>,
    pub(super) global_prompt_history: Vec<String>,
    pub(super) global_bash_history: Vec<String>,
    pub(super) history_idx: Option<usize>,
    pub(super) history_draft: Option<Vec<String>>,
    pub(super) completion: CompletionState,
    pub(super) completion_req_id: u64,
    pub(super) paste_req_id: u64,
    pub(super) input_epoch: u64,
    pub(super) pending_images: Vec<String>,
    pub(super) draft_attachments: std::collections::HashSet<String>,
    pub(super) bash_mode: bool,
}

#[derive(Default)]
pub(super) struct TurnMetrics {
    pub(super) turn_started_at: Option<Instant>,
    pub(super) prompt_sent_at: Option<Instant>,
    pub(super) last_delta_at: Option<Instant>,
    pub(super) active_stream_secs: f32,
    pub(super) active_stream_chars: usize,
    pub(super) active_stream_est_tokens: f32,
    pub(super) delta_chunks: usize,
    pub(super) stream_chars: usize,
    pub(super) live_tps: Option<f32>,
    pub(super) turn_agy_in: u64,
    pub(super) turn_agy_out: u64,
}

#[derive(Default)]
pub(super) struct AgentRuntimeState {
    pub(super) busy_label: Option<String>,
    pub(super) streaming_msg_idx: Option<usize>,
    pub(super) active_turn_uid: Option<String>,
    pub(super) active_turn_start_idx: Option<usize>,
    pub(super) active_turn_model: Option<String>,
    pub(super) active_turn_agent: Option<AgentKind>,
    pub(super) streaming_item_id: Option<String>,
    pub(super) streamed_turn_text: String,
    pub(super) metrics: TurnMetrics,
    pub(super) cancel_tx: Option<watch::Sender<bool>>,
    pub(super) steer_tx: Option<mpsc::UnboundedSender<SteerMessage>>,
    pub(super) active_agent: Option<AgentKind>,
    pub(super) active_turn_id: u64,
    pub(super) queued_prompts: VecDeque<QueuedPrompt>,
    pub(super) active_task: Option<tokio::task::JoinHandle<()>>,
    pub(super) active_forwarder: Option<tokio::task::JoinHandle<()>>,
    pub(super) draining_tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl AgentRuntimeState {
    pub(super) fn is_busy(&self) -> bool {
        self.busy_label.is_some()
    }

    pub(super) fn next_turn_id(&mut self) -> u64 {
        self.active_turn_id = self.active_turn_id.wrapping_add(1);
        self.active_turn_id
    }

    pub(super) fn is_current_turn(&self, turn_id: u64) -> bool {
        turn_id == self.active_turn_id
    }

    pub(super) fn set_active_tasks(
        &mut self,
        runner: tokio::task::JoinHandle<()>,
        forwarder: tokio::task::JoinHandle<()>,
    ) {
        self.move_active_to_draining();
        self.active_task = Some(runner);
        self.active_forwarder = Some(forwarder);
    }

    pub(super) fn move_active_to_draining(&mut self) {
        self.draining_tasks.retain(|h| !h.is_finished());
        if let Some(h) = self.active_task.take() {
            if !h.is_finished() {
                self.draining_tasks.push(h);
            }
        }
        if let Some(h) = self.active_forwarder.take() {
            if !h.is_finished() {
                self.draining_tasks.push(h);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct ViewportState {
    pub(super) hits: crate::ui::components::Hits,
    pub(super) rendered_links: Vec<ScreenLink>,
    pub(super) copy_blocks: Vec<ScreenCopyBlock>,
    pub(super) dot_anchors: Vec<ScreenDotAnchor>,
    pub(super) tool_groups: Vec<ScreenToolGroup>,
    pub(super) all_tool_group_lines: std::sync::Arc<[(String, usize)]>,
    pub(super) hovered_copy_btn: bool,
    pub(super) hovered_dot: Option<u16>,
    pub(super) hovered_tool_group: Option<String>,
    pub(super) feed_rect: Rect,
    pub(super) feed_rows: Vec<SelectableRow>,
    pub(super) input_rect: Rect,
    pub(super) input_rows: Vec<SelectableRow>,
    pub(super) input_row_map: Vec<InputRowMap>,
    pub(super) mouse_pos: Option<(u16, u16)>,
    pub(super) hovered_link: Option<String>,
    pub(super) pointer_cursor_active: bool,
    pub(super) last_osc8_runs: Vec<Osc8Run>,
    pub(super) last_osc8_area: Rect,
    pub(super) md_cache: MarkdownRenderCache,
}

impl ViewportState {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply_feed_geometry(
        &mut self,
        links: Vec<ScreenLink>,
        copy_blocks: Vec<ScreenCopyBlock>,
        dot_anchors: Vec<ScreenDotAnchor>,
        tool_groups: Vec<ScreenToolGroup>,
        all_tool_group_lines: std::sync::Arc<[(String, usize)]>,
        feed_rect: Rect,
        feed_rows: Vec<SelectableRow>,
        input_rect: Rect,
        input_rows: Vec<SelectableRow>,
        input_row_map: Vec<InputRowMap>,
    ) {
        self.rendered_links = links;
        self.copy_blocks = copy_blocks;
        self.dot_anchors = dot_anchors;
        self.tool_groups = tool_groups;
        self.all_tool_group_lines = all_tool_group_lines;
        self.feed_rect = feed_rect;
        self.feed_rows = feed_rows;
        self.input_rect = input_rect;
        self.input_rows = input_rows;
        self.input_row_map = input_row_map;
    }

    pub(super) fn update_hover(&mut self, blocked: bool, bottom_bar: Option<Rect>) {
        if blocked {
            self.hovered_link = None;
            self.hovered_copy_btn = false;
            self.hovered_dot = None;
            self.hovered_tool_group = None;
            return;
        }
        let Some((mx, my)) = self.mouse_pos else {
            self.hovered_link = None;
            self.hovered_copy_btn = false;
            self.hovered_dot = None;
            self.hovered_tool_group = None;
            return;
        };
        if let Some(bar) = bottom_bar {
            if my == bar.y && mx >= bar.x && mx < bar.x + bar.width {
                self.hovered_link = None;
                self.hovered_copy_btn = false;
                self.hovered_dot = None;
                self.hovered_tool_group = None;
                return;
            }
        }
        self.hovered_link = self
            .rendered_links
            .iter()
            .find(|l| my == l.y && mx >= l.x_start && mx < l.x_end)
            .map(|l| l.url.clone());
        self.hovered_copy_btn = self.copy_blocks.iter().any(|b| {
            b.btn_x_start < b.btn_x_end && my == b.btn_y && mx >= b.btn_x_start && mx < b.btn_x_end
        });
        self.hovered_dot = self
            .dot_anchors
            .iter()
            .find(|d| my == d.y && mx >= d.x_start && mx < d.x_end)
            .map(|d| d.y);
        self.hovered_tool_group = self
            .tool_groups
            .iter()
            .find(|g| my == g.y && mx >= g.x_start && mx < g.x_end)
            .map(|g| g.group_id.clone());
    }

    pub(super) fn want_pointer(&self) -> bool {
        self.hovered_link.is_some() || self.hovered_copy_btn || self.hovered_tool_group.is_some()
    }

    pub(super) fn contains_feed(&self, col: u16, row: u16) -> bool {
        rect_contains(self.feed_rect, col, row)
    }

    pub(super) fn contains_input(&self, col: u16, row: u16) -> bool {
        rect_contains(self.input_rect, col, row)
    }

    pub(super) fn clear_cache(&mut self) {
        self.md_cache.clear();
    }
}

fn rect_contains(r: Rect, col: u16, row: u16) -> bool {
    r.width > 0
        && r.height > 0
        && col >= r.x
        && col < r.x.saturating_add(r.width)
        && row >= r.y
        && row < r.y.saturating_add(r.height)
}

#[derive(Default)]
pub(super) struct NoticeState {
    pub(super) text: Option<String>,
    pub(super) at: Option<Instant>,
}

impl NoticeState {
    pub(super) fn set(&mut self, msg: impl Into<String>) {
        self.text = Some(msg.into());
        self.at = Some(Instant::now());
    }

    pub(super) fn clear(&mut self) {
        self.text = None;
        self.at = None;
    }

    pub(super) fn as_deref(&self) -> Option<&str> {
        self.text.as_deref()
    }

    pub(super) fn expire_if_elapsed(&mut self, ttl: std::time::Duration) -> bool {
        if self.at.is_some_and(|t| t.elapsed() >= ttl) {
            self.clear();
            true
        } else {
            false
        }
    }
}

pub(super) struct ModalState {
    pub(super) confirmation: Option<crate::ui::Confirmation>,
    pub(super) active_plan_confirm: Option<ActivePlanConfirmOverlay>,
    pub(super) active_permission: Option<ActivePermissionOverlay>,
    pub(super) active_question: Option<ActiveQuestionOverlay>,
    pub(super) chat_list: ChatListState,
    pub(super) model_picker: ModelPickerState,
    pub(super) usage_modal: UsageModalState,
    pub(super) theme_picker: ThemePickerState,
    pub(super) settings_modal: SettingsModalState,
    pub(super) diff_modal: DiffModalState,
    pub(super) diff_req_id: u64,
    pub(super) keys_modal: KeysModalState,
    pub(super) command_palette: CommandPaletteState,
}

impl ModalState {
    pub(super) fn any_modal_open(&self) -> bool {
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

    pub(super) fn any_prompt_overlay_open(&self) -> bool {
        self.active_plan_confirm.is_some()
            || self.active_permission.is_some()
            || self.active_question.is_some()
    }

    pub(super) fn any_interactive_open(&self) -> bool {
        self.any_modal_open() || self.any_prompt_overlay_open()
    }

    pub(super) fn clear_overlays(&mut self) {
        self.active_plan_confirm = None;
        self.active_permission = None;
        self.active_question = None;
    }

    pub(super) fn cancel_overlays(&mut self) {
        if let Some(pv) = self.active_plan_confirm.take() {
            let _ = pv.responder.send(PlanDecision::Cancel);
        }
        if let Some(perm) = self.active_permission.take() {
            let _ = perm.req.responder.send(None);
        }
        if let Some(q) = self.active_question.take() {
            if let Some(resp) = q.req.responder {
                let _ = resp.send(None);
            }
        }
    }
}

pub(crate) struct StartupOptions {
    pub mode: Option<ChatMode>,
    pub resume: Option<String>,
    pub continue_last: bool,
    pub open_history: bool,
}

pub(super) struct TrackedThread {
    inner: DuoThread,
    rev: u64,
}

impl TrackedThread {
    pub(super) fn new(inner: DuoThread) -> Self {
        Self { inner, rev: 1 }
    }

    pub(super) fn rev(&self) -> u64 {
        self.rev
    }

    pub(super) fn replace(&mut self, inner: DuoThread) {
        self.inner = inner;
        self.rev = self.rev.wrapping_add(1);
    }
}

impl std::ops::Deref for TrackedThread {
    type Target = DuoThread;
    fn deref(&self) -> &DuoThread {
        &self.inner
    }
}

impl std::ops::DerefMut for TrackedThread {
    fn deref_mut(&mut self) -> &mut DuoThread {
        self.rev = self.rev.wrapping_add(1);
        &mut self.inner
    }
}

pub(crate) struct App {
    pub(super) config: AppConfig,
    pub(super) theme: Theme,
    pub(super) thread: TrackedThread,
    pub(super) mode: ChatMode,
    pub(super) orch_dir: OrchDirection,
    pub(super) safety: SafetyMode,
    pub(super) quota: QuotaInfo,

    pub(super) input: InputState,

    pub(super) scroll: ScrollState,

    pub(super) agent: AgentRuntimeState,
    pub(super) spinner_tick: usize,
    pub(super) modals: ModalState,
    pub(super) prev_workspace: Option<String>,
    pub(super) show_tool_details: bool,
    pub(super) expanded_tool_groups: HashMap<String, bool>,
    pub(super) tool_groups_ui_rev: u64,
    pub(super) focused_tool_group: Option<String>,
    pub(super) tasks: Vec<TaskStep>,
    pub(super) tasks_expanded: bool,
    pub(super) viewport: ViewportState,
    pub(super) selection: SelectionState,

    pub(super) base_config: AppConfig,
    pub(super) active_project_config: Option<PathBuf>,

    pub(super) search: SearchState,
    pub(super) skills: Vec<(String, String)>,
    pub(super) notice: NoticeState,
    pub(super) recent_actions: VecDeque<ActionId>,
    pub(super) ctrl_c_armed_at: Option<Instant>,
    pub(super) explicit_mode: Option<ChatMode>,
    pub(super) user_interacted_before_continue: bool,
    pub(super) needs_redraw: bool,
    pub(super) should_quit: bool,

    pub(super) tx: mpsc::UnboundedSender<AppEvent>,
    pub(super) history: HistoryStore,
    pub(super) bg_tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl App {
    pub fn new(
        config: AppConfig,
        theme: Theme,
        workspace: String,
        startup: StartupOptions,
        tx: mpsc::UnboundedSender<AppEvent>,
    ) -> Self {
        let StartupOptions {
            mode: initial_mode,
            resume: resume_id,
            continue_last,
            open_history,
        } = startup;
        let base_config = config;
        let (config, active_project_config) = match find_project_config(&workspace) {
            Some((path, proj)) => (base_config.with_project_overrides(&proj), Some(path)),
            None => (base_config.clone(), None),
        };
        let mode = initial_mode.unwrap_or_else(|| config.resolved_startup_mode());
        let orch_dir = config.default_orch_direction;
        let safety = config.default_safety_mode;
        let show_tool_details = config.default_show_tool_details;
        let tasks_expanded = config.tasks_behavior == TasksPanelBehavior::Expanded;
        let startup_action = config.startup_action;
        let initial_hist = if config.persist_input_history {
            load_input_history()
        } else {
            Default::default()
        };

        let mut model_picker = ModelPickerState {
            codex_models: load_codex_models(),
            agy_models: fallback_agy_models(),
            ..Default::default()
        };
        model_picker.sync_from_config(&config);

        let skills = discover_local_skills(&workspace);
        let err_tx = tx.clone();
        let history = HistoryStore::new(StorePaths::default_paths(), move |msg| {
            let _ = err_tx.send(AppEvent::SaveError(msg));
        });
        let mut app = Self {
            config,
            theme,
            thread: TrackedThread::new(DuoThread::new(workspace)),
            mode,
            orch_dir,
            safety,
            quota: QuotaInfo::default(),
            input: InputState {
                lines: vec![String::new()],
                cursor_row: 0,
                cursor_col: 0,
                prompt_history: initial_hist.prompt.clone(),
                bash_history: initial_hist.bash.clone(),
                global_prompt_history: initial_hist.prompt,
                global_bash_history: initial_hist.bash,
                history_idx: None,
                history_draft: None,
                completion: CompletionState::default(),
                completion_req_id: 0,
                paste_req_id: 0,
                input_epoch: 0,
                pending_images: Vec::new(),
                draft_attachments: std::collections::HashSet::new(),
                bash_mode: false,
            },
            scroll: ScrollState::default(),
            agent: AgentRuntimeState::default(),
            spinner_tick: 0,
            modals: ModalState {
                confirmation: None,
                active_plan_confirm: None,
                active_permission: None,
                active_question: None,
                chat_list: ChatListState::default(),
                model_picker,
                usage_modal: UsageModalState::default(),
                theme_picker: ThemePickerState::default(),
                settings_modal: SettingsModalState::default(),
                diff_modal: DiffModalState::default(),
                diff_req_id: 0,
                keys_modal: KeysModalState::default(),
                command_palette: CommandPaletteState::default(),
            },
            prev_workspace: None,
            show_tool_details,
            expanded_tool_groups: HashMap::new(),
            tool_groups_ui_rev: 0,
            focused_tool_group: None,
            tasks: Vec::new(),
            tasks_expanded,
            viewport: ViewportState::default(),
            selection: SelectionState::default(),
            base_config,
            active_project_config,
            search: SearchState::default(),
            skills,
            notice: NoticeState::default(),
            recent_actions: VecDeque::new(),
            ctrl_c_armed_at: None,
            explicit_mode: initial_mode,
            user_interacted_before_continue: false,
            needs_redraw: true,
            should_quit: false,
            tx,
            history,
            bg_tasks: Vec::new(),
        };

        if let Some(id) = resume_id {
            app.resume_by_id(&id);
        } else if open_history {
            app.open_chat_list();
        } else if continue_last || startup_action == StartupAction::ContinueLast {
            app.set_notice("Открываю последний чат...");
            let agy_bin = app.config.agy_bin.clone();
            let ctx = app.tx.clone();
            let flush_handle = app.history.flush_handle();
            let paths = app.history.paths().clone();
            let handle = tokio::spawn(async move {
                let flush_res = flush_handle.flush().await;
                let loaded = list_all_chats_in(&paths, &agy_bin).await;
                let _ = ctx.send(AppEvent::ContinueLatestLoaded(loaded.items));
                if let Err(errs) = flush_res {
                    let _ = ctx.send(AppEvent::SaveError(errs.join("; ")));
                }
                if let Some(warning) = loaded.warning {
                    let _ = ctx.send(AppEvent::SaveError(warning));
                }
            });
            app.track_bg_task(handle);
        } else if startup_action == StartupAction::OpenChats {
            app.open_chat_list();
        }

        // Load AGY models and initial quotas asynchronously at startup.
        let agy_bin = app.config.agy_bin.clone();
        let mtx = app.tx.clone();
        let models_handle = tokio::spawn(async move {
            let models = load_agy_models(&agy_bin).await;
            let _ = mtx.send(AppEvent::AgyModelsLoaded(models));
        });
        app.track_bg_task(models_handle);
        app.spawn_quota_refresh();
        app.spawn_agy_usage_fetch();

        app
    }

    pub(in crate::app) fn track_bg_task(&mut self, handle: tokio::task::JoinHandle<()>) {
        self.bg_tasks.retain(|h| !h.is_finished());
        if !handle.is_finished() {
            self.bg_tasks.push(handle);
        }
    }

    pub(super) fn set_notice(&mut self, msg: impl Into<String>) {
        self.notice.set(msg);
    }

    pub(super) fn clear_notice(&mut self) {
        self.notice.clear();
    }

    pub(in crate::app) fn action_context_snapshot(&self) -> ActionContextSnapshot {
        let has_assistant_reply = self
            .thread
            .messages
            .iter()
            .any(|m| matches!(m.role, crate::types::MessageRole::Assistant(_)));
        ActionContextSnapshot {
            is_busy: self.agent.is_busy(),
            has_messages: !self.thread.messages.is_empty(),
            has_assistant_reply,
            has_tasks: !self.tasks.is_empty(),
            has_attachments: !self.input.pending_images.is_empty(),
            is_orch_mode: self.mode == ChatMode::Orch,
            is_scrolled_up: self.is_scrolled_up(),
            bash_mode: self.input.bash_mode,
            has_queued: !self.agent.queued_prompts.is_empty(),
        }
    }

    pub(in crate::app) fn record_recent_action(&mut self, id: ActionId) {
        if id == ActionId::CommandPalette {
            return;
        }
        self.recent_actions.retain(|&x| x != id);
        self.recent_actions.push_front(id);
        while self.recent_actions.len() > 8 {
            self.recent_actions.pop_back();
        }
    }

    #[cfg(test)]
    pub(crate) fn new_for_bench(
        config: AppConfig,
        theme: Theme,
        workspace: String,
        paths: StorePaths,
    ) -> (Self, mpsc::UnboundedReceiver<AppEvent>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let err_tx = tx.clone();
        let history = HistoryStore::new(paths, move |msg| {
            let _ = err_tx.send(AppEvent::SaveError(msg));
        });
        let app = Self {
            config: config.clone(),
            base_config: config,
            theme,
            thread: TrackedThread::new(DuoThread::new(workspace)),
            mode: ChatMode::Gemini,
            orch_dir: OrchDirection::GeminiToGpt,
            safety: SafetyMode::Safe,
            quota: QuotaInfo::default(),
            input: InputState {
                lines: vec![String::new()],
                cursor_row: 0,
                cursor_col: 0,
                prompt_history: Vec::new(),
                bash_history: Vec::new(),
                global_prompt_history: Vec::new(),
                global_bash_history: Vec::new(),
                history_idx: None,
                history_draft: None,
                completion: CompletionState::default(),
                completion_req_id: 0,
                paste_req_id: 0,
                input_epoch: 0,
                pending_images: Vec::new(),
                draft_attachments: std::collections::HashSet::new(),
                bash_mode: false,
            },
            scroll: ScrollState::default(),
            agent: AgentRuntimeState::default(),
            spinner_tick: 0,
            modals: ModalState {
                confirmation: None,
                active_plan_confirm: None,
                active_permission: None,
                active_question: None,
                chat_list: ChatListState::default(),
                model_picker: ModelPickerState::default(),
                usage_modal: UsageModalState::default(),
                theme_picker: ThemePickerState::default(),
                settings_modal: SettingsModalState::default(),
                diff_modal: DiffModalState::default(),
                diff_req_id: 0,
                keys_modal: KeysModalState::default(),
                command_palette: CommandPaletteState::default(),
            },
            prev_workspace: None,
            show_tool_details: false,
            expanded_tool_groups: HashMap::new(),
            tool_groups_ui_rev: 0,
            focused_tool_group: None,
            tasks: Vec::new(),
            tasks_expanded: false,
            viewport: ViewportState::default(),
            selection: SelectionState::default(),
            active_project_config: None,
            search: SearchState::default(),
            skills: Vec::new(),
            notice: NoticeState::default(),
            recent_actions: VecDeque::new(),
            ctrl_c_armed_at: None,
            explicit_mode: None,
            user_interacted_before_continue: false,
            needs_redraw: true,
            should_quit: false,
            tx,
            history,
            bg_tasks: Vec::new(),
        };
        (app, rx)
    }

    #[cfg(test)]
    pub(crate) fn bench_set_thread(&mut self, thread: DuoThread) {
        self.thread.replace(thread);
        self.scroll.anchor_top = None;
        self.scroll.anim_target = None;
        self.scroll.anim_pos = None;
        self.needs_redraw = true;
    }

    #[cfg(test)]
    pub(crate) fn bench_clear_md_cache(&mut self) {
        self.viewport.clear_cache();
    }

    #[cfg(test)]
    pub(crate) fn bench_md_cache_len(&self) -> usize {
        self.viewport.md_cache.md_len()
    }

    #[cfg(test)]
    pub(crate) fn bench_feed_blocks_len(&self) -> usize {
        self.viewport.md_cache.feed_blocks_len()
    }

    #[cfg(test)]
    pub(crate) fn bench_bg_tasks_len(&self) -> usize {
        self.bg_tasks.len()
    }

    #[cfg(test)]
    pub(crate) fn bench_draining_tasks_len(&self) -> usize {
        self.agent.draining_tasks.len()
    }

    #[cfg(test)]
    pub(crate) fn bench_handle_app_event(&mut self, ev: AppEvent) {
        self.handle_app_event(ev);
    }

    #[cfg(test)]
    pub(crate) fn bench_handle_term_event(&mut self, ev: crossterm::event::Event) {
        self.handle_term_event(ev);
    }

    #[cfg(test)]
    pub(crate) fn bench_open_chat_entry(&mut self, entry: ChatListEntry) {
        self.open_chat_entry(entry);
    }

    #[cfg(test)]
    pub(crate) fn bench_open_chat_list_items(&mut self, items: Vec<ChatListEntry>) {
        self.modals.chat_list.open = true;
        self.modals.chat_list.loading = false;
        self.modals.chat_list.items = items;
        self.modals.chat_list.reindex();
        self.modals.chat_list.selected = 0;
    }

    #[cfg(test)]
    pub(crate) fn bench_open_diff_modal_entries(
        &mut self,
        entries: Vec<crate::ui::diff_modal::DiffEntry>,
    ) {
        self.modals.diff_modal.open_with(entries);
    }

    #[cfg(test)]
    pub(crate) fn bench_set_settings_open(&mut self, open: bool) {
        self.modals.settings_modal.open = open;
    }

    #[cfg(test)]
    pub(crate) fn bench_set_usage_open(&mut self, open: bool) {
        self.modals.usage_modal.open = open;
    }

    #[cfg(test)]
    pub(crate) fn bench_close_all_modals(&mut self) {
        self.modals.chat_list.open = false;
        self.modals.diff_modal.open = false;
        self.modals.settings_modal.open = false;
        self.modals.usage_modal.open = false;
    }

    #[cfg(test)]
    pub(crate) fn bench_set_scroll_anchor(&mut self, anchor: Option<usize>) {
        self.scroll.anchor_top = anchor;
    }

    #[cfg(test)]
    pub(crate) fn bench_scroll_max(&self) -> usize {
        self.scroll.max
    }

    #[cfg(test)]
    pub(crate) fn bench_set_busy(&mut self, label: Option<&str>) {
        self.agent.busy_label = label.map(str::to_string);
    }

    #[cfg(test)]
    pub(crate) fn bench_bump_spinner(&mut self) {
        self.spinner_tick = self.spinner_tick.wrapping_add(1);
    }

    #[cfg(test)]
    pub(crate) fn bench_start_streaming_turn(&mut self, agent: AgentKind) -> u64 {
        let turn_id = self.agent.next_turn_id();
        self.agent.busy_label = Some("Streaming".to_string());
        self.begin_agent_turn(agent, "bench-model".to_string());
        turn_id
    }

    #[cfg(test)]
    pub(crate) fn bench_idle_tick(&mut self) -> bool {
        if self
            .notice
            .expire_if_elapsed(std::time::Duration::from_secs(4))
        {
            self.needs_redraw = true;
            return true;
        }
        false
    }

    #[cfg(test)]
    pub(crate) fn bench_needs_redraw(&self) -> bool {
        self.needs_redraw
    }

    #[cfg(test)]
    pub(crate) fn bench_clear_redraw(&mut self) {
        self.needs_redraw = false;
    }

    #[cfg(test)]
    pub(crate) fn bench_track_noop_bg_task(&mut self) {
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let h = rt.spawn(async {});
            self.track_bg_task(h);
        }
    }

    #[cfg(test)]
    pub(crate) fn bench_set_diff_scroll(&mut self, scroll: usize) {
        self.modals.diff_modal.scroll = scroll;
    }

    #[cfg(test)]
    pub(crate) fn bench_sender(&self) -> mpsc::UnboundedSender<AppEvent> {
        self.tx.clone()
    }

    #[cfg(test)]
    pub(crate) fn bench_quit(&mut self) {
        self.should_quit = true;
    }

    #[cfg(test)]
    pub(crate) fn bench_last_msg_len(&self) -> usize {
        self.thread.messages.last().map_or(0, |m| m.content.len())
    }
}
