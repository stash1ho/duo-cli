use crate::backend::bash::BashEvent;
use crate::complete::{discover_local_skills, CompletionItem, CompletionState};
use crate::config::{find_project_config, AppConfig, StartupAction, TasksPanelBehavior};
use crate::orchestrator::{OrchEvent, PlanDecision};
use crate::quota::{AgyQuotaSnapshot, DiskQuotaSnapshot};
use crate::store::{
    fallback_agy_models, list_all_chats, load_agy_models, load_codex_models, load_input_history,
};
use crate::theme::Theme;
use crate::types::{
    AgentKind, BackendEvent, ChatListEntry, ChatMode, DuoThread, ModelOption, OrchDirection,
    PermissionRequest, QuestionAnswer, QuestionRequest, QuotaInfo, SafetyMode, SteerMessage,
    TaskStep,
};
use crate::ui::chat_list::ChatListState;
use crate::ui::diff_modal::DiffModalState;
use crate::ui::keys_modal::KeysModalState;
use crate::ui::model_picker::ModelPickerState;
use crate::ui::settings_modal::SettingsModalState;
use crate::ui::theme_picker::ThemePickerState;
use crate::ui::usage_modal::UsageModalState;
use crate::ui::{
    InputRowMap, MarkdownRenderCache, Osc8Run, ScreenCopyBlock, ScreenLink, SelectableRow,
};
use ratatui::layout::Rect;
use std::collections::VecDeque;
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
        image: Option<Vec<u8>>,
        text: Option<String>,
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
    pub(super) pending_images: Vec<String>,
    pub(super) bash_mode: bool,
}

#[derive(Default)]
pub(super) struct AgentRuntimeState {
    pub(super) busy_label: Option<String>,
    pub(super) streaming_msg_idx: Option<usize>,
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
    pub(super) cancel_tx: Option<watch::Sender<bool>>,
    pub(super) steer_tx: Option<mpsc::UnboundedSender<SteerMessage>>,
    pub(super) active_agent: Option<AgentKind>,
    pub(super) active_turn_id: u64,
    pub(super) queued_prompts: VecDeque<QueuedPrompt>,
}

pub(super) struct ModalState {
    pub(super) active_plan_confirm: Option<ActivePlanConfirmOverlay>,
    pub(super) active_permission: Option<ActivePermissionOverlay>,
    pub(super) active_question: Option<ActiveQuestionOverlay>,
    pub(super) chat_list: ChatListState,
    pub(super) model_picker: ModelPickerState,
    pub(super) usage_modal: UsageModalState,
    pub(super) theme_picker: ThemePickerState,
    pub(super) settings_modal: SettingsModalState,
    pub(super) diff_modal: DiffModalState,
    pub(super) keys_modal: KeysModalState,
}

pub(crate) struct StartupOptions {
    pub mode: Option<ChatMode>,
    pub resume: Option<String>,
    pub continue_last: bool,
    pub open_history: bool,
}

pub(crate) struct App {
    pub(super) config: AppConfig,
    pub(super) theme: Theme,
    pub(super) thread: DuoThread,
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
    pub(super) tasks: Vec<TaskStep>,
    pub(super) tasks_expanded: bool,
    pub(super) rendered_links: Vec<ScreenLink>,
    pub(super) copy_blocks: Vec<ScreenCopyBlock>,
    pub(super) hovered_copy_btn: bool,
    pub(super) feed_rect: Rect,
    pub(super) feed_rows: Vec<SelectableRow>,
    pub(super) input_rect: Rect,
    pub(super) input_rows: Vec<SelectableRow>,
    pub(super) input_row_map: Vec<InputRowMap>,
    pub(super) selection: SelectionState,

    pub(super) base_config: AppConfig,
    pub(super) active_project_config: Option<PathBuf>,

    pub(super) search: SearchState,
    pub(super) skills: Vec<(String, String)>,
    pub(super) mouse_pos: Option<(u16, u16)>,
    pub(super) hovered_link: Option<String>,
    pub(super) pointer_cursor_active: bool,
    pub(super) last_osc8_runs: Vec<Osc8Run>,
    pub(super) last_osc8_area: Rect,
    pub(super) notice: Option<String>,
    pub(super) notice_at: Option<Instant>,
    pub(super) md_cache: MarkdownRenderCache,
    pub(super) explicit_mode: Option<ChatMode>,
    pub(super) user_interacted_before_continue: bool,
    pub(super) needs_redraw: bool,
    pub(super) last_dot_hover: bool,
    pub(super) should_quit: bool,

    pub(super) tx: mpsc::UnboundedSender<AppEvent>,
    pub(super) save_tx: Option<mpsc::UnboundedSender<DuoThread>>,
    pub(super) save_task: Option<tokio::task::JoinHandle<()>>,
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
        let (save_tx, save_task) = if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let (stx, srx) = mpsc::unbounded_channel::<DuoThread>();
            let task = rt.spawn(crate::app::runtime::run_thread_saver(srx, tx.clone()));
            (Some(stx), Some(task))
        } else {
            (None, None)
        };
        let mut app = Self {
            config,
            theme,
            thread: DuoThread::new(workspace),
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
                pending_images: Vec::new(),
                bash_mode: false,
            },
            scroll: ScrollState::default(),
            agent: AgentRuntimeState::default(),
            spinner_tick: 0,
            modals: ModalState {
                active_plan_confirm: None,
                active_permission: None,
                active_question: None,
                chat_list: ChatListState::default(),
                model_picker,
                usage_modal: UsageModalState::default(),
                theme_picker: ThemePickerState::default(),
                settings_modal: SettingsModalState::default(),
                diff_modal: DiffModalState::default(),
                keys_modal: KeysModalState::default(),
            },
            prev_workspace: None,
            show_tool_details,
            tasks: Vec::new(),
            tasks_expanded,
            rendered_links: Vec::new(),
            copy_blocks: Vec::new(),
            hovered_copy_btn: false,
            feed_rect: Rect::default(),
            feed_rows: Vec::new(),
            input_rect: Rect::default(),
            input_rows: Vec::new(),
            input_row_map: Vec::new(),
            selection: SelectionState::default(),
            base_config,
            active_project_config,
            search: SearchState::default(),
            skills,
            mouse_pos: None,
            hovered_link: None,
            pointer_cursor_active: false,
            last_osc8_runs: Vec::new(),
            last_osc8_area: Rect::default(),
            notice: None,
            notice_at: None,
            md_cache: MarkdownRenderCache::default(),
            explicit_mode: initial_mode,
            user_interacted_before_continue: false,
            needs_redraw: true,
            last_dot_hover: false,
            should_quit: false,
            tx,
            save_tx,
            save_task,
        };

        if let Some(id) = resume_id {
            app.resume_by_id(&id);
        } else if open_history {
            app.open_chat_list();
        } else if continue_last || startup_action == StartupAction::ContinueLast {
            app.set_notice("Открываю последний чат...");
            let agy_bin = app.config.agy_bin.clone();
            let ctx = app.tx.clone();
            tokio::spawn(async move {
                let items = list_all_chats(&agy_bin).await;
                let _ = ctx.send(AppEvent::ContinueLatestLoaded(items));
            });
        } else if startup_action == StartupAction::OpenChats {
            app.open_chat_list();
        }

        // Load AGY models and initial quotas asynchronously at startup.
        let agy_bin = app.config.agy_bin.clone();
        let mtx = app.tx.clone();
        tokio::spawn(async move {
            let models = load_agy_models(&agy_bin).await;
            let _ = mtx.send(AppEvent::AgyModelsLoaded(models));
        });
        app.spawn_quota_refresh();
        app.spawn_agy_usage_fetch();

        app
    }

    pub(super) fn set_notice(&mut self, msg: impl Into<String>) {
        self.notice = Some(msg.into());
        self.notice_at = Some(Instant::now());
    }

    pub(super) fn clear_notice(&mut self) {
        self.notice = None;
        self.notice_at = None;
    }
}
