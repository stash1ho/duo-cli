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
    chat_entry_key, delete_duo_thread, fallback_agy_models, fork_thread,
    is_agy_orchestrator_model, is_empty_thread, list_all_chats, load_agy_models, load_chat_meta,
    load_codex_models, load_duo_thread, load_input_history, load_native_agy_messages,
    load_native_codex_messages, normalize_workspace_path, percent_decode, save_chat_meta,
    save_input_history, save_thread, save_thread_export, sync_thread_with_native,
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
use ratatui::style::{Color, Modifier, Style};
use ratatui::Terminal;
use std::collections::{HashSet, VecDeque};
use std::fs;
use std::io::Stdout;
use std::path::{Path, PathBuf};
use std::process::{Command as StdCommand, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, oneshot, watch};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionTarget {
    Feed,
    Input,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextSelection {
    pub target: SelectionTarget,
    pub start: (u16, u16),
    pub end: (u16, u16),
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedPrompt {
    pub text: String,
    pub images: Vec<String>,
    pub bash: bool,
}

pub struct ActivePermissionOverlay {
    pub req: PermissionRequest,
    pub selected: usize,
}

pub struct ActiveQuestionOverlay {
    pub req: QuestionRequest,
    pub current_q: usize,
    pub selected_opt: usize,
    pub multi_selected: Vec<bool>,
    pub collected: Vec<QuestionAnswer>,
    pub typing_custom: bool,
    pub custom_buf: String,
}

pub struct ActivePlanConfirmOverlay {
    pub responder: oneshot::Sender<PlanDecision>,
    pub selected: usize,
    pub typing_revision: bool,
    pub revision_buf: String,
}

pub enum AppEvent {
    SingleBackend(u64, AgentKind, BackendEvent),
    Orch(u64, OrchEvent),
    Bash(u64, BashEvent),
    ChatsLoaded(Vec<ChatListEntry>),
    ContinueLatestLoaded(Vec<ChatListEntry>),
    AgyModelsLoaded(Vec<ModelOption>),
    AgyUsageLoaded(AgyQuotaSnapshot),
    QuotasLoaded(QuotaInfo),
    FilesCompleted {
        req_id: u64,
        items: Vec<CompletionItem>,
    },
    ClipboardPasted {
        image: Option<Vec<u8>>,
        text: Option<String>,
    },
    BashCdResult {
        command: String,
        result: Option<Result<String, String>>,
    },
}

pub struct App {
    pub config: AppConfig,
    pub theme: Theme,
    pub thread: DuoThread,
    pub mode: ChatMode,
    pub bash_mode: bool,
    pub orch_dir: OrchDirection,
    pub safety: SafetyMode,
    pub quota: QuotaInfo,

    pub input_lines: Vec<String>,
    pub cursor_row: usize,
    pub cursor_col: usize,
    pub prompt_history: Vec<String>,
    pub bash_history: Vec<String>,
    pub global_prompt_history: Vec<String>,
    pub global_bash_history: Vec<String>,
    pub history_idx: Option<usize>,
    pub history_draft: Option<Vec<String>>,

    pub scroll_anchor_top: Option<usize>,
    pub max_scroll: usize,

    pub busy_label: Option<String>,
    pub streaming_msg_idx: Option<usize>,
    pub spinner_tick: usize,
    pub turn_started_at: Option<Instant>,
    pub prompt_sent_at: Option<Instant>,
    pub last_delta_at: Option<Instant>,
    pub active_stream_secs: f32,
    pub active_stream_chars: usize,
    pub active_stream_est_tokens: f32,
    pub delta_chunks: usize,
    pub stream_chars: usize,
    pub live_tps: Option<f32>,
    pub turn_agy_in: u64,
    pub turn_agy_out: u64,
    pub cancel_tx: Option<watch::Sender<bool>>,
    pub steer_tx: Option<mpsc::UnboundedSender<SteerMessage>>,
    pub active_agent: Option<AgentKind>,
    pub active_turn_id: u64,
    pub active_plan_confirm: Option<ActivePlanConfirmOverlay>,
    pub active_permission: Option<ActivePermissionOverlay>,
    pub active_question: Option<ActiveQuestionOverlay>,
    pub prev_workspace: Option<String>,
    pub show_tool_details: bool,
    pub tasks: Vec<TaskStep>,
    pub tasks_expanded: bool,
    pub rendered_links: Vec<ScreenLink>,
    pub copy_blocks: Vec<ScreenCopyBlock>,
    pub hovered_copy_btn: bool,
    pub feed_rect: Rect,
    pub feed_rows: Vec<SelectableRow>,
    pub input_rect: Rect,
    pub input_rows: Vec<SelectableRow>,
    pub input_row_map: Vec<InputRowMap>,
    pub input_sel_anchor: Option<(usize, usize)>,
    pub selection: Option<TextSelection>,
    pub scroll_bottom_bar: Option<Rect>,

    pub base_config: AppConfig,
    pub active_project_config: Option<PathBuf>,

    pub chat_list: ChatListState,
    pub model_picker: ModelPickerState,
    pub usage_modal: UsageModalState,
    pub theme_picker: ThemePickerState,
    pub settings_modal: SettingsModalState,
    pub diff_modal: DiffModalState,
    pub keys_modal: KeysModalState,
    pub search_active: bool,
    pub search_typing: bool,
    pub search_query: String,
    pub search_matches: Vec<usize>,
    pub search_current: usize,
    pub search_pending_jump: bool,
    pub scroll_anim_target: Option<usize>,
    pub scroll_anim_pos: Option<f64>,
    pub completion: CompletionState,
    pub skills: Vec<(String, String)>,
    pub pending_images: Vec<String>,
    pub queued_prompts: VecDeque<QueuedPrompt>,
    pub mouse_pos: Option<(u16, u16)>,
    pub hovered_link: Option<String>,
    pub pointer_cursor_active: bool,
    pub last_osc8_runs: Vec<Osc8Run>,
    pub last_osc8_area: Rect,
    pub notice: Option<String>,
    pub notice_at: Option<Instant>,
    pub md_cache: MarkdownRenderCache,
    pub explicit_mode: Option<ChatMode>,
    pub user_interacted_before_continue: bool,
    pub completion_req_id: u64,
    pub needs_redraw: bool,
    pub last_dot_hover: bool,
    pub should_quit: bool,

    pub tx: mpsc::UnboundedSender<AppEvent>,
}

impl App {
    pub fn new(
        config: AppConfig,
        theme: Theme,
        workspace: String,
        initial_mode: Option<ChatMode>,
        resume_id: Option<String>,
        continue_last: bool,
        open_history: bool,
        tx: mpsc::UnboundedSender<AppEvent>,
    ) -> Self {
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

        let mut model_picker = ModelPickerState::default();
        model_picker.codex_models = load_codex_models();
        model_picker.agy_models = fallback_agy_models();
        model_picker.sync_from_config(&config);

        let skills = discover_local_skills(&workspace);
        let mut app = Self {
            config,
            theme,
            thread: DuoThread::new(workspace),
            mode,
            bash_mode: false,
            orch_dir,
            safety,
            quota: QuotaInfo::default(),
            input_lines: vec![String::new()],
            cursor_row: 0,
            cursor_col: 0,
            prompt_history: initial_hist.prompt.clone(),
            bash_history: initial_hist.bash.clone(),
            global_prompt_history: initial_hist.prompt,
            global_bash_history: initial_hist.bash,
            history_idx: None,
            history_draft: None,
            scroll_anchor_top: None,
            max_scroll: 0,
            busy_label: None,
            streaming_msg_idx: None,
            spinner_tick: 0,
            turn_started_at: None,
            prompt_sent_at: None,
            last_delta_at: None,
            active_stream_secs: 0.0,
            active_stream_chars: 0,
            active_stream_est_tokens: 0.0,
            delta_chunks: 0,
            stream_chars: 0,
            live_tps: None,
            turn_agy_in: 0,
            turn_agy_out: 0,
            cancel_tx: None,
            steer_tx: None,
            active_agent: None,
            active_turn_id: 0,
            active_plan_confirm: None,
            active_permission: None,
            active_question: None,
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
            input_sel_anchor: None,
            selection: None,
            scroll_bottom_bar: None,
            chat_list: ChatListState::default(),
            base_config,
            active_project_config,
            model_picker,
            usage_modal: UsageModalState::default(),
            theme_picker: ThemePickerState::default(),
            settings_modal: SettingsModalState::default(),
            diff_modal: DiffModalState::default(),
            keys_modal: KeysModalState::default(),
            search_active: false,
            search_typing: false,
            search_query: String::new(),
            search_matches: Vec::new(),
            search_current: 0,
            search_pending_jump: false,
            scroll_anim_target: None,
            scroll_anim_pos: None,
            completion: CompletionState::default(),
            skills,
            pending_images: Vec::new(),
            queued_prompts: VecDeque::new(),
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
            completion_req_id: 0,
            needs_redraw: true,
            last_dot_hover: false,
            should_quit: false,
            tx,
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

    fn set_notice(&mut self, msg: impl Into<String>) {
        self.notice = Some(msg.into());
        self.notice_at = Some(Instant::now());
    }

    fn clear_notice(&mut self) {
        self.notice = None;
        self.notice_at = None;
    }

    fn update_hovered_link(&mut self) {
        let modal_open = self.chat_list.open
            || self.model_picker.open
            || self.usage_modal.open
            || self.theme_picker.open
            || self.settings_modal.open
            || self.diff_modal.open
            || self.keys_modal.open
            || self.active_permission.is_some()
            || self.active_question.is_some()
            || self.active_plan_confirm.is_some();
        if modal_open {
            self.hovered_link = None;
            self.hovered_copy_btn = false;
            return;
        }
        let Some((mx, my)) = self.mouse_pos else {
            self.hovered_link = None;
            self.hovered_copy_btn = false;
            return;
        };
        if let Some(bar) = self.scroll_bottom_bar {
            if my == bar.y && mx >= bar.x && mx < bar.x + bar.width {
                self.hovered_link = None;
                self.hovered_copy_btn = false;
                return;
            }
        }
        self.hovered_link = self
            .rendered_links
            .iter()
            .find(|l| my == l.y && mx >= l.x_start && mx < l.x_end)
            .map(|l| l.url.clone());
        self.hovered_copy_btn = self.copy_blocks.iter().any(|b| {
            b.btn_x_start < b.btn_x_end
                && my == b.btn_y
                && mx >= b.btn_x_start
                && mx < b.btn_x_end
        });
    }

    fn resume_by_id(&mut self, id: &str) {
        let mode_override = self.explicit_mode.take();
        if let Some(mut t) = load_duo_thread(id) {
            if sync_thread_with_native(&mut t) {
                let _ = save_thread(&t);
            }
            if let Some(m) = mode_override {
                self.mode = m;
            } else if t.agy_session_id.is_some() && t.codex_session_id.is_none() {
                self.mode = ChatMode::Gemini;
            } else if t.codex_session_id.is_some() && t.agy_session_id.is_none() {
                self.mode = ChatMode::Gpt;
            }
            self.thread = t;
            self.skills = discover_local_skills(&self.thread.workspace);
            self.sync_history_from_thread();
            self.set_notice(format!("Открыт чат {}", self.thread.title));
            return;
        }
        let agy_msgs = load_native_agy_messages(id);
        if !agy_msgs.is_empty() {
            let mut t = DuoThread::new(self.thread.workspace.clone());
            t.title = format!("AGY {}", truncate_chars(id, 12));
            t.agy_session_id = Some(id.to_string());
            t.last_synced_agy_idx = agy_msgs.len();
            t.messages = agy_msgs;
            self.thread = t;
            self.skills = discover_local_skills(&self.thread.workspace);
            self.mode = mode_override.unwrap_or(ChatMode::Gemini);
            self.sync_history_from_thread();
            return;
        }
        let codex_msgs = load_native_codex_messages(id);
        if !codex_msgs.is_empty() {
            let mut t = DuoThread::new(self.thread.workspace.clone());
            t.title = format!("Codex {}", truncate_chars(id, 12));
            t.codex_session_id = Some(id.to_string());
            t.last_synced_codex_idx = codex_msgs.len();
            t.messages = codex_msgs;
            self.thread = t;
            self.skills = discover_local_skills(&self.thread.workspace);
            self.mode = mode_override.unwrap_or(ChatMode::Gpt);
            self.sync_history_from_thread();
        }
    }

    pub async fn run(&mut self, terminal: &mut Terminal<CrosstermBackend<Stdout>>, mut rx: mpsc::UnboundedReceiver<AppEvent>) -> std::io::Result<()> {
        let mut events = EventStream::new();
        let mut ticker = tokio::time::interval(Duration::from_millis(120));
        let mut tick_count: usize = 0;

        loop {
            if self.needs_redraw {
                self.draw(terminal)?;
                self.needs_redraw = false;
            }

            if self.should_quit {
                self.cancel_active();
                let _ = save_thread(&self.thread);
                if self.config.persist_input_history {
                    save_input_history(&self.global_prompt_history, &self.global_bash_history);
                }
                break;
            }

            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(16)), if self.scroll_anim_target.is_some() => {
                    if self.step_smooth_scroll() {
                        self.needs_redraw = true;
                    }
                }
                _ = tokio::time::sleep(Duration::from_millis(45)), if self.busy_label.is_some() => {
                    self.spinner_tick = self.spinner_tick.wrapping_add(1);
                    self.needs_redraw = true;
                }
                _ = ticker.tick() => {
                    tick_count = tick_count.wrapping_add(1);
                    if self
                        .notice_at
                        .is_some_and(|t| t.elapsed() >= Duration::from_secs(4))
                    {
                        self.clear_notice();
                        self.needs_redraw = true;
                    }
                    // Refresh Codex & AGY quotas asynchronously from session logs every ~5 seconds.
                    if tick_count % 42 == 0 {
                        self.spawn_quota_refresh();
                    }
                }
                maybe_ev = rx.recv() => {
                    if let Some(ev) = maybe_ev {
                        self.handle_app_event(ev);
                    }
                }
                maybe_term = events.next() => {
                    match maybe_term {
                        Some(Ok(ev)) => self.handle_term_event(ev),
                        Some(Err(_)) | None => break,
                    }
                }
            }
        }
        Ok(())
    }

    fn draw(&mut self, terminal: &mut Terminal<CrosstermBackend<Stdout>>) -> std::io::Result<()> {
        let mut feed_res = crate::ui::FeedRenderResult::default();
        let mut clear_cells: Vec<(u16, u16, String, Style)> = Vec::new();
        let mut osc8_dirty = false;
        let busy_elapsed_secs = self.turn_started_at.map(|t| t.elapsed().as_secs());
        let hovered_link_owned = self.hovered_link.clone();
        terminal.draw(|f| {
            let active_permission = self.active_permission.as_ref().map(|p| PermissionOverlayView {
                agent: p.req.agent,
                title: &p.req.title,
                detail: &p.req.detail,
                options: &p.req.options,
                selected: p.selected,
            });
            let active_question = self.active_question.as_ref().and_then(|q| {
                let item = q.req.questions.get(q.current_q)?;
                Some(QuestionOverlayView {
                    agent: q.req.agent,
                    question: item,
                    index: q.current_q,
                    total: q.req.questions.len(),
                    selected_opt: q.selected_opt,
                    multi_selected: &q.multi_selected,
                    typing_custom: q.typing_custom,
                    custom_buf: &q.custom_buf,
                })
            });
            let active_plan_confirm = self.active_plan_confirm.as_ref().map(|pv| {
                PlanConfirmOverlayView {
                    selected: pv.selected,
                    typing_revision: pv.typing_revision,
                    revision_buf: &pv.revision_buf,
                }
            });
            let queued_preview = self
                .queued_prompts
                .front()
                .map(|q| (self.queued_prompts.len(), q.text.as_str()));
            let search = if self.search_active {
                let active_line = self.search_matches.get(self.search_current).copied();
                Some(ChatSearchView {
                    query: &self.search_query,
                    typing: self.search_typing,
                    current: self.search_current,
                    total: self.search_matches.len(),
                    active_line,
                })
            } else {
                None
            };
            let ui_config = if self.settings_modal.open || self.keys_modal.open {
                &self.base_config
            } else {
                &self.config
            };
            let feed_selection = self
                .selection
                .filter(|s| s.target == SelectionTarget::Feed)
                .map(|s| (s.start, s.end));
            let input_mouse_selection = self
                .selection
                .filter(|s| s.target == SelectionTarget::Input)
                .map(|s| (s.start, s.end));
            let input_key_selection = self.input_selected_bounds();
            let view = UiView {
                thread: &self.thread,
                mode: self.mode,
                bash_mode: self.bash_mode,
                orch_dir: self.orch_dir,
                safety: self.safety,
                config: ui_config,
                theme: &self.theme,
                quota: &self.quota,
                input_lines: &self.input_lines,
                cursor_row: self.cursor_row,
                cursor_col: self.cursor_col,
                busy_label: self.busy_label.as_deref(),
                busy_elapsed_secs,
                live_tps: self.live_tps,
                spinner_tick: self.spinner_tick,
                active_plan_confirm,
                active_permission,
                active_question,
                show_tool_details: self.show_tool_details,
                tasks: &self.tasks,
                tasks_expanded: self.tasks_expanded,
                queued_preview,
                scroll_anchor_top: self.scroll_anchor_top,
                chat_list: &self.chat_list,
                model_picker: &self.model_picker,
                usage_modal: &self.usage_modal,
                theme_picker: &self.theme_picker,
                settings_modal: &self.settings_modal,
                diff_modal: &self.diff_modal,
                keys_modal: &self.keys_modal,
                search,
                project_config_active: self.active_project_config.is_some(),
                completion: &self.completion,
                pending_images: &self.pending_images,
                mouse_pos: self.mouse_pos,
                hovered_link: hovered_link_owned.as_deref(),
                feed_selection,
                input_mouse_selection,
                input_key_selection,
                notice: self.notice.as_deref(),
            };
            feed_res = render_app(f, &view, &mut self.md_cache);
            osc8_dirty =
                feed_res.osc8_runs != self.last_osc8_runs || feed_res.area != self.last_osc8_area;
            if osc8_dirty && !self.last_osc8_runs.is_empty() {
                let mut new_covered: HashSet<(u16, u16)> = HashSet::new();
                for run in &feed_res.osc8_runs {
                    let mut x = run.x_start;
                    for cell in &run.cells {
                        let w = cell.symbol.width().max(1) as u16;
                        for dx in 0..w {
                            new_covered.insert((x + dx, run.y));
                        }
                        x = x.saturating_add(w);
                    }
                }
                let area = f.area();
                let buf = f.buffer_mut();
                for old_run in &self.last_osc8_runs {
                    let mut x = old_run.x_start;
                    for old_cell in &old_run.cells {
                        let w = old_cell.symbol.width().max(1) as u16;
                        if !new_covered.contains(&(x, old_run.y))
                            && x < area.x.saturating_add(area.width)
                            && old_run.y < area.y.saturating_add(area.height)
                        {
                            if let Some(cur) = buf.cell((x, old_run.y)) {
                                clear_cells.push((
                                    x,
                                    old_run.y,
                                    cur.symbol().to_string(),
                                    cur.style(),
                                ));
                            }
                        }
                        x = x.saturating_add(w);
                    }
                }
            }
        })?;
        self.max_scroll = feed_res.max_scroll;
        self.rendered_links = feed_res.links;
        self.copy_blocks = feed_res.copy_blocks;
        self.feed_rect = feed_res.feed_rect;
        self.feed_rows = feed_res.feed_rows;
        self.input_rect = feed_res.input_rect;
        self.input_rows = feed_res.input_rows;
        self.input_row_map = feed_res.input_row_map;
        self.scroll_bottom_bar = feed_res.scroll_bottom_bar;
        if self.scroll_anim_target.is_none()
            && self.scroll_anchor_top.is_some_and(|top| top >= self.max_scroll)
        {
            self.scroll_anchor_top = None;
        }
        self.search_matches = feed_res.search_matches;
        if self.search_matches.is_empty() {
            self.search_current = 0;
        } else if self.search_current >= self.search_matches.len() {
            self.search_current = self.search_matches.len() - 1;
        }
        if self.search_active && self.search_pending_jump {
            self.search_pending_jump = false;
            if !self.search_matches.is_empty() {
                self.jump_to_current_search_match();
                self.needs_redraw = true;
            }
        }
        self.update_hovered_link();

        if osc8_dirty {
            write_osc8_overlay(
                terminal.backend_mut(),
                &clear_cells,
                &feed_res.osc8_runs,
                feed_res.cursor_pos,
            )?;
            self.last_osc8_runs = feed_res.osc8_runs;
            self.last_osc8_area = feed_res.area;
        }

        let want_pointer = self.hovered_link.is_some() || self.hovered_copy_btn;
        if want_pointer != self.pointer_cursor_active {
            use std::io::Write;
            let seq: &[u8] = if want_pointer {
                b"\x1b]22;pointer\x1b\\"
            } else {
                b"\x1b]22;\x1b\\"
            };
            let _ = terminal.backend_mut().write_all(seq);
            let _ = terminal.backend_mut().flush();
            self.pointer_cursor_active = want_pointer;
        }
        Ok(())
    }

    fn handle_term_event(&mut self, ev: Event) {
        match ev {
            Event::Key(key) if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) => {
                self.handle_key(key);
                self.needs_redraw = true;
            }
            Event::Paste(text) => {
                self.handle_paste(&text);
                self.needs_redraw = true;
            }
            Event::Resize(_, _) => {
                self.needs_redraw = true;
            }
            Event::Mouse(m) => {
                self.mouse_pos = Some((m.column, m.row));
                let modal_open = self.chat_list.open
                    || self.model_picker.open
                    || self.theme_picker.open
                    || self.settings_modal.open
                    || self.diff_modal.open
                    || self.keys_modal.open;
                let overlay_open = self.usage_modal.open
                    || self.active_permission.is_some()
                    || self.active_question.is_some()
                    || self.active_plan_confirm.is_some();
                match m.kind {
                    MouseEventKind::Moved => {
                        let prev_hover = self.hovered_link.clone();
                        let prev_copy_hover = self.hovered_copy_btn;
                        self.update_hovered_link();
                        let dot_hover = m.column <= 3;
                        if self.hovered_link != prev_hover
                            || self.hovered_copy_btn != prev_copy_hover
                            || dot_hover
                            || self.last_dot_hover
                        {
                            self.needs_redraw = true;
                        }
                        self.last_dot_hover = dot_hover;
                    }
                    MouseEventKind::ScrollUp => {
                        let step = self.config.scroll_lines_per_tick.clamp(1, 20);
                        if self.diff_modal.open {
                            self.diff_modal.scroll = self.diff_modal.scroll.saturating_sub(3);
                        } else if self.keys_modal.open {
                            if self.keys_modal.active_tab == KeysTab::Customize {
                                self.keys_modal.move_up();
                            } else {
                                self.keys_modal.scroll = self.keys_modal.scroll.saturating_sub(2);
                            }
                        } else if self.usage_modal.open {
                            self.usage_modal.scroll = self.usage_modal.scroll.saturating_sub(2);
                        } else if !modal_open {
                            self.selection = None;
                            self.scroll_up(step);
                        }
                        self.needs_redraw = true;
                    }
                    MouseEventKind::ScrollDown => {
                        let step = self.config.scroll_lines_per_tick.clamp(1, 20);
                        if self.diff_modal.open {
                            self.diff_modal.scroll = self.diff_modal.scroll.saturating_add(3);
                        } else if self.keys_modal.open {
                            if self.keys_modal.active_tab == KeysTab::Customize {
                                self.keys_modal.move_down();
                            } else {
                                self.keys_modal.scroll = self.keys_modal.scroll.saturating_add(2);
                            }
                        } else if self.usage_modal.open {
                            self.usage_modal.scroll = self.usage_modal.scroll.saturating_add(2);
                        } else if !modal_open {
                            self.selection = None;
                            self.scroll_down(step);
                        }
                        self.needs_redraw = true;
                    }
                    MouseEventKind::Down(MouseButton::Left)
                        if !modal_open && !overlay_open =>
                    {
                        if let Some(bar) = self.scroll_bottom_bar {
                            if m.column >= bar.x
                                && m.column < bar.x + bar.width
                                && m.row == bar.y
                            {
                                self.selection = None;
                                self.scroll_to_bottom();
                                self.needs_redraw = true;
                                return;
                            }
                        }
                        if let Some(cb) = self
                            .copy_blocks
                            .iter()
                            .find(|b| {
                                b.btn_x_start < b.btn_x_end
                                    && m.row == b.btn_y
                                    && m.column >= b.btn_x_start
                                    && m.column < b.btn_x_end
                            })
                            .cloned()
                        {
                            self.selection = None;
                            self.copy_text_to_clipboard(
                                cb.text,
                                &format!("Скопирован блок ({})", cb.label),
                            );
                            self.needs_redraw = true;
                            return;
                        }
                        let link_trigger = m.modifiers.contains(KeyModifiers::CONTROL)
                            || self.config.link_click_mode == LinkClickMode::PlainClick;
                        if link_trigger {
                            if let Some(link) = self.rendered_links.iter().find(|l| {
                                m.row == l.y && m.column >= l.x_start && m.column < l.x_end
                            }) {
                                let url = link.url.clone();
                                spawn_open_link(&url);
                                self.set_notice(format!("Открываю {}", short_link_label(&url)));
                                self.needs_redraw = true;
                                return;
                            }
                        }
                        if m.modifiers.contains(KeyModifiers::CONTROL) {
                            if let Some(cb) = self
                                .copy_blocks
                                .iter()
                                .find(|b| m.row >= b.y_start && m.row <= b.y_end)
                                .cloned()
                            {
                                self.selection = None;
                                self.copy_text_to_clipboard(
                                    cb.text,
                                    &format!("Скопирован блок ({})", cb.label),
                                );
                                self.needs_redraw = true;
                                return;
                            }
                        }
                        let in_feed = self.feed_rect.width > 0
                            && self.feed_rect.height > 0
                            && m.column >= self.feed_rect.x
                            && m.column < self.feed_rect.x.saturating_add(self.feed_rect.width)
                            && m.row >= self.feed_rect.y
                            && m.row < self.feed_rect.y.saturating_add(self.feed_rect.height);
                        let in_input = self.input_rect.width > 0
                            && self.input_rect.height > 0
                            && m.column >= self.input_rect.x
                            && m.column < self.input_rect.x.saturating_add(self.input_rect.width)
                            && m.row >= self.input_rect.y
                            && m.row < self.input_rect.y.saturating_add(self.input_rect.height);
                        if in_feed {
                            self.input_sel_anchor = None;
                            self.selection = Some(TextSelection {
                                target: SelectionTarget::Feed,
                                start: (m.column, m.row),
                                end: (m.column, m.row),
                                active: true,
                            });
                        } else if in_input {
                            self.input_sel_anchor = None;
                            let is_empty_input =
                                self.input_lines.len() == 1 && self.input_lines[0].is_empty();
                            if !is_empty_input {
                                self.set_cursor_from_input_click(m.column, m.row);
                                self.selection = Some(TextSelection {
                                    target: SelectionTarget::Input,
                                    start: (m.column, m.row),
                                    end: (m.column, m.row),
                                    active: true,
                                });
                            } else {
                                self.selection = None;
                            }
                        } else {
                            self.selection = None;
                        }
                        self.needs_redraw = true;
                    }
                    MouseEventKind::Drag(MouseButton::Left)
                        if !modal_open && !overlay_open =>
                    {
                        if let Some(ref mut sel) = self.selection {
                            if sel.active {
                                sel.end = (m.column, m.row);
                                self.needs_redraw = true;
                            }
                        }
                    }
                    MouseEventKind::Up(MouseButton::Left) => {
                        if let Some(mut sel) = self.selection {
                            if sel.start == sel.end {
                                self.selection = None;
                            } else if self.config.auto_copy_selection {
                                let txt = self.extract_current_mouse_selection(sel);
                                if !txt.is_empty() {
                                    self.copy_text_to_clipboard(
                                        txt,
                                        "Выделенный текст скопирован",
                                    );
                                }
                                self.selection = None;
                            } else {
                                sel.active = false;
                                self.selection = Some(sel);
                            }
                            self.needs_redraw = true;
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn handle_key(&mut self, key: KeyEvent) {
        let is_press = key.kind == KeyEventKind::Press;

        // Global quit / clipboard copy shortcuts (works in both EN and RU layouts)
        if is_press && key.modifiers.contains(KeyModifiers::CONTROL) {
            if let KeyCode::Char(c) = key.code {
                let lc = c.to_lowercase().next().unwrap_or(c);
                if matches!(lc, 'q' | 'й') {
                    self.should_quit = true;
                    return;
                }
                if matches!(lc, 'c' | 'с') {
                    let is_shift = key.modifiers.contains(KeyModifiers::SHIFT)
                        || matches!(c, 'C' | 'С');
                    if let Some(sel) = self.selection.take() {
                        let txt = self.extract_current_mouse_selection(sel);
                        if !txt.is_empty() {
                            self.copy_text_to_clipboard(txt, "Выделенный текст скопирован");
                        } else if is_shift {
                            self.copy_last_reply_to_clipboard();
                        }
                        return;
                    }
                    if let Some(txt) = self.extract_input_selection() {
                        self.copy_text_to_clipboard(txt, "Выделенный текст скопирован");
                        self.input_sel_anchor = None;
                        return;
                    }
                    if is_shift {
                        self.copy_last_reply_to_clipboard();
                        return;
                    }
                    self.should_quit = true;
                    return;
                }
            }
        }

        // Modals capture input first
        if self.chat_list.open {
            self.handle_chat_list_key(key);
            return;
        }
        if self.model_picker.open {
            self.handle_model_picker_key(key);
            return;
        }
        if self.usage_modal.open {
            self.handle_usage_modal_key(key);
            return;
        }
        if self.theme_picker.open {
            self.handle_theme_picker_key(key);
            return;
        }
        if self.settings_modal.open {
            self.handle_settings_modal_key(key);
            return;
        }
        if self.diff_modal.open {
            self.handle_diff_modal_key(key);
            return;
        }
        if self.keys_modal.open {
            self.handle_keys_modal_key(key);
            return;
        }
        if self.active_permission.is_some() {
            self.handle_permission_key(key);
            return;
        }
        if self.active_question.is_some() {
            self.handle_question_key(key);
            return;
        }
        if self.active_plan_confirm.is_some() {
            self.handle_plan_confirm_key(key);
            return;
        }
        if self.search_active && self.search_typing {
            self.handle_search_key(key);
            return;
        }

        if is_press {
            if let Some(action) = match_custom_action(key, &self.config.custom_keybinds) {
                if self.trigger_named_action(action) {
                    return;
                }
            }
        }

        // F1 opens /keys; F2 / Alt+M opens model picker; F3 navigates search; F4 opens /settings.
        if is_press && key.code == KeyCode::F(1) {
            self.open_keys_modal();
            return;
        }
        if is_press && key.code == KeyCode::F(2) {
            self.open_model_picker();
            return;
        }
        if is_press && key.code == KeyCode::F(3) && self.search_active {
            if key.modifiers.contains(KeyModifiers::SHIFT) {
                self.search_prev();
            } else {
                self.search_next();
            }
            return;
        }
        if is_press && key.code == KeyCode::F(4) {
            self.settings_modal.open_with(&self.base_config);
            return;
        }
        if key.modifiers.contains(KeyModifiers::ALT) {
            match key.code {
                KeyCode::Left => {
                    if key.modifiers.contains(KeyModifiers::SHIFT) {
                        self.input_sel_anchor
                            .get_or_insert((self.cursor_row, self.cursor_col));
                    } else {
                        self.input_sel_anchor = None;
                    }
                    self.move_word_left();
                    return;
                }
                KeyCode::Right => {
                    if key.modifiers.contains(KeyModifiers::SHIFT) {
                        self.input_sel_anchor
                            .get_or_insert((self.cursor_row, self.cursor_col));
                    } else {
                        self.input_sel_anchor = None;
                    }
                    self.move_word_right();
                    return;
                }
                KeyCode::Backspace => {
                    self.delete_word_backward();
                    return;
                }
                KeyCode::Char(c) => {
                    let lc = c.to_lowercase().next().unwrap_or(c);
                    match lc {
                        'j' | 'о' if self.config.keymap_profile == KeymapProfile::VimLite => {
                            self.scroll_down(3);
                            return;
                        }
                        'k' | 'л' if self.config.keymap_profile == KeymapProfile::VimLite => {
                            self.scroll_up(3);
                            return;
                        }
                        'g' | 'п' if self.config.keymap_profile == KeymapProfile::VimLite => {
                            if key.modifiers.contains(KeyModifiers::SHIFT) {
                                self.scroll_to_bottom();
                            } else {
                                self.scroll_up(self.max_scroll.max(1));
                            }
                            return;
                        }
                        'a' | 'ф' if is_press => {
                            if !(self.input_lines.len() == 1 && self.input_lines[0].is_empty()) {
                                self.selection = None;
                                self.input_sel_anchor = Some((0, 0));
                                let last_r = self.input_lines.len().saturating_sub(1);
                                let last_c = self.input_lines[last_r].chars().count();
                                self.cursor_row = last_r;
                                self.cursor_col = last_c;
                                self.refresh_completion();
                            }
                            return;
                        }
                        'm' | 'ь' if is_press => {
                            self.open_model_picker();
                            return;
                        }
                        'i' | 'ш' if is_press => {
                            self.toggle_busy_send_mode();
                            return;
                        }
                        'b' | 'и' => {
                            self.move_word_left();
                            return;
                        }
                        'f' | 'а' => {
                            self.move_word_right();
                            return;
                        }
                        'd' | 'в' => {
                            self.delete_word_forward();
                            return;
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }

        // Global workspace shortcuts + Readline editing (EN + RU layouts)
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char(c) => {
                    let lc = c.to_lowercase().next().unwrap_or(c);
                    match lc {
                        'h' | 'р' | 'r' | 'к' if is_press => {
                            self.open_chat_list();
                            return;
                        }
                        'p' | 'з' | 'm' | 'ь' if is_press => {
                            self.open_model_picker();
                            return;
                        }
                        'o' | 'щ' if is_press => {
                            self.orch_dir = self.orch_dir.toggle();
                            self.set_notice(format!("Направление: {}", self.orch_dir.label()));
                            return;
                        }
                        's' | 'ы' if is_press => {
                            self.safety = self.safety.next();
                            self.set_notice(format!("Защита: {}", self.safety.label()));
                            return;
                        }
                        'n' | 'т' if is_press => {
                            self.new_chat();
                            return;
                        }
                        'v' | 'м' if is_press => {
                            self.paste_from_clipboard();
                            return;
                        }
                        'y' | 'н' if is_press => {
                            self.copy_last_reply_to_clipboard();
                            return;
                        }
                        't' | 'е' if is_press => {
                            self.show_tool_details = !self.show_tool_details;
                            self.set_notice(if self.show_tool_details {
                                "Показаны все шаги инструментов"
                            } else {
                                "Шаги инструментов свёрнуты"
                            });
                            return;
                        }
                        'g' | 'п' if is_press => {
                            self.tasks_expanded = !self.tasks_expanded;
                            self.set_notice(if self.tasks_expanded {
                                "Панель шагов развёрнута"
                            } else {
                                "Панель шагов свёрнута"
                            });
                            return;
                        }
                        'x' | 'ч' if is_press => {
                            if let Some(txt) = self.extract_input_selection() {
                                self.copy_text_to_clipboard(txt, "Выделенный текст вырезан");
                                self.delete_input_selection();
                                return;
                            }
                            if !self.pending_images.is_empty() {
                                self.pending_images.clear();
                                self.set_notice("Вложения очищены");
                            }
                            return;
                        }
                        'a' | 'ф' => {
                            self.input_sel_anchor = None;
                            self.cursor_col = 0;
                            self.refresh_completion();
                            return;
                        }
                        'e' | 'у' => {
                            self.input_sel_anchor = None;
                            self.cursor_col = self.input_lines[self.cursor_row].chars().count();
                            self.refresh_completion();
                            return;
                        }
                        'b' | 'и' => {
                            self.input_sel_anchor = None;
                            self.move_left();
                            return;
                        }
                        'f' | 'а' => {
                            if self.config.keymap_profile == KeymapProfile::Readline {
                                self.input_sel_anchor = None;
                                self.move_right();
                            } else if is_press {
                                self.open_search(None);
                            }
                            return;
                        }
                        'd' | 'в' => {
                            if self.config.keymap_profile == KeymapProfile::Readline {
                                self.delete_char();
                            } else if is_press {
                                self.open_diff_modal();
                            }
                            return;
                        }
                        '/' | '_' if is_press => {
                            self.open_search(None);
                            return;
                        }
                        'w' | 'ц' => {
                            self.delete_word_backward();
                            return;
                        }
                        'u' | 'г' => {
                            self.delete_to_line_start();
                            return;
                        }
                        'k' | 'л' => {
                            self.delete_to_line_end();
                            return;
                        }
                        'j' | 'о' => {
                            self.insert_newline();
                            return;
                        }
                        _ => {}
                    }
                }
                KeyCode::Left => {
                    if key.modifiers.contains(KeyModifiers::SHIFT) {
                        self.input_sel_anchor
                            .get_or_insert((self.cursor_row, self.cursor_col));
                    } else {
                        self.input_sel_anchor = None;
                    }
                    self.move_word_left();
                    return;
                }
                KeyCode::Right => {
                    if key.modifiers.contains(KeyModifiers::SHIFT) {
                        self.input_sel_anchor
                            .get_or_insert((self.cursor_row, self.cursor_col));
                    } else {
                        self.input_sel_anchor = None;
                    }
                    self.move_word_right();
                    return;
                }
                KeyCode::Backspace => {
                    self.delete_word_backward();
                    return;
                }
                KeyCode::Up => {
                    self.scroll_up(5);
                    return;
                }
                KeyCode::Down => {
                    self.scroll_down(5);
                    return;
                }
                KeyCode::End => {
                    self.scroll_to_bottom();
                    return;
                }
                _ => {}
            }
        }

        match key.code {
            KeyCode::Esc if is_press => {
                if self.selection.is_some() || self.input_sel_anchor.is_some() {
                    self.selection = None;
                    self.input_sel_anchor = None;
                } else if self.completion.active {
                    self.completion.dismiss();
                } else if self.search_active {
                    self.close_search();
                } else if self.busy_label.is_some() {
                    self.cancel_active();
                    if !self.queued_prompts.is_empty() && self.pop_queued_to_input() {
                        self.set_notice("Остановлено · запрос из очереди возвращён в поле ввода");
                    }
                } else if self.bash_mode {
                    self.set_bash_mode(false);
                    self.clear_notice();
                } else if !self.queued_prompts.is_empty()
                    && self.input_lines.len() == 1
                    && self.input_lines[0].is_empty()
                {
                    if self.pop_queued_to_input() {
                        self.set_notice("Запрос из очереди возвращён в поле ввода");
                    }
                } else if self.is_scrolled_up() {
                    self.scroll_to_bottom();
                } else {
                    self.clear_notice();
                }
            }
            KeyCode::BackTab if is_press => {
                if self.busy_label.is_none() {
                    self.set_bash_mode(false);
                    let next = self.mode.next();
                    self.set_mode(next);
                    self.clear_notice();
                }
            }
            KeyCode::Tab if is_press => {
                if self.completion.active {
                    self.apply_completion();
                }
            }
            KeyCode::PageUp => {
                self.scroll_up(10);
            }
            KeyCode::PageDown => {
                self.scroll_down(10);
            }
            KeyCode::Enter => {
                self.handle_enter_key(key.modifiers, is_press);
            }
            KeyCode::Backspace => {
                if self.delete_input_selection() {
                    return;
                }
                if self.bash_mode
                    && self.input_lines.len() == 1
                    && self.input_lines[0].is_empty()
                {
                    if is_press {
                        self.set_bash_mode(false);
                        self.clear_notice();
                    }
                    return;
                }
                self.backspace();
            }
            KeyCode::Delete => {
                if !self.delete_input_selection() {
                    self.delete_char();
                }
            }
            KeyCode::Left => {
                if key.modifiers.contains(KeyModifiers::SHIFT) {
                    self.input_sel_anchor
                        .get_or_insert((self.cursor_row, self.cursor_col));
                } else {
                    self.input_sel_anchor = None;
                }
                self.move_left();
            }
            KeyCode::Right => {
                if key.modifiers.contains(KeyModifiers::SHIFT) {
                    self.input_sel_anchor
                        .get_or_insert((self.cursor_row, self.cursor_col));
                } else {
                    self.input_sel_anchor = None;
                }
                self.move_right();
            }
            KeyCode::Up => {
                if key.modifiers.contains(KeyModifiers::ALT) && !self.queued_prompts.is_empty() {
                    if self.pop_queued_to_input() {
                        self.set_notice("Запрос из очереди возвращён в поле ввода");
                    } else {
                        self.set_notice("Очистите поле ввода перед возвратом из очереди");
                    }
                } else if key.modifiers.contains(KeyModifiers::SHIFT) {
                    self.input_sel_anchor
                        .get_or_insert((self.cursor_row, self.cursor_col));
                    self.move_up();
                } else if self.completion.active {
                    self.completion.move_up();
                } else {
                    self.input_sel_anchor = None;
                    if self.cursor_row > 0 {
                        self.move_up();
                    } else {
                        self.history_up();
                    }
                }
            }
            KeyCode::Down => {
                if key.modifiers.contains(KeyModifiers::SHIFT) {
                    self.input_sel_anchor
                        .get_or_insert((self.cursor_row, self.cursor_col));
                    self.move_down();
                } else if self.completion.active {
                    self.completion.move_down();
                } else {
                    self.input_sel_anchor = None;
                    if self.cursor_row + 1 < self.input_lines.len() {
                        self.move_down();
                    } else {
                        self.history_down();
                    }
                }
            }
            KeyCode::Home => {
                if key.modifiers.contains(KeyModifiers::SHIFT) {
                    self.input_sel_anchor
                        .get_or_insert((self.cursor_row, self.cursor_col));
                } else {
                    self.input_sel_anchor = None;
                }
                self.cursor_col = 0;
                self.refresh_completion();
            }
            KeyCode::End => {
                if key.modifiers.contains(KeyModifiers::SHIFT) {
                    self.input_sel_anchor
                        .get_or_insert((self.cursor_row, self.cursor_col));
                    self.cursor_col = self.input_lines[self.cursor_row].chars().count();
                    self.refresh_completion();
                } else {
                    self.input_sel_anchor = None;
                    if self.input_lines.len() == 1
                        && self.input_lines[0].is_empty()
                        && self.is_scrolled_up()
                    {
                        self.scroll_to_bottom();
                    } else {
                        self.cursor_col = self.input_lines[self.cursor_row].chars().count();
                        self.refresh_completion();
                    }
                }
            }
            KeyCode::Char(c) => {
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT)
                {
                    if is_press
                        && self.search_active
                        && !self.search_typing
                        && self.input_lines.len() == 1
                        && self.input_lines[0].is_empty()
                    {
                        match c {
                            'n' | 'т' => {
                                self.search_next();
                                return;
                            }
                            'N' | 'Т' => {
                                self.search_prev();
                                return;
                            }
                            '/' => {
                                self.search_typing = true;
                                return;
                            }
                            _ => {}
                        }
                    }
                    if is_press
                        && c == '?'
                        && !self.bash_mode
                        && !self.completion.active
                        && self.input_lines.len() == 1
                        && self.input_lines[0].is_empty()
                    {
                        self.open_keys_modal();
                        return;
                    }
                    if is_press
                        && c == '!'
                        && !self.bash_mode
                        && self.input_lines.len() == 1
                        && self.input_lines[0].is_empty()
                    {
                        self.set_bash_mode(true);
                        self.set_notice(
                            "Режим BASH (!) — Enter выполнить, Esc / Backspace выйти",
                        );
                        return;
                    }
                    self.insert_char(c);
                }
            }
            _ => {}
        }
    }

    fn handle_chat_list_key(&mut self, key: KeyEvent) {
        let is_press = key.kind == KeyEventKind::Press;
        if self.chat_list.renaming {
            match key.code {
                KeyCode::Esc if is_press => {
                    self.chat_list.renaming = false;
                    self.chat_list.rename_buf.clear();
                }
                KeyCode::Enter if is_press => {
                    let new_title = self.chat_list.rename_buf.trim().to_string();
                    self.chat_list.renaming = false;
                    self.chat_list.rename_buf.clear();
                    if !new_title.is_empty() {
                        if let Some(entry) = self.chat_list.current_selection() {
                            let key = chat_entry_key(&entry);
                            let mut meta = load_chat_meta();
                            meta.custom_titles.insert(key.clone(), new_title.clone());
                            let _ = save_chat_meta(&meta);
                            for item in &mut self.chat_list.items {
                                if chat_entry_key(item) == key {
                                    item.title = new_title.clone();
                                }
                            }
                            if let Some(ref did) = entry.duo_thread_id {
                                if did == &self.thread.id {
                                    self.thread.title = new_title.clone();
                                    self.spawn_save_thread();
                                } else if let Some(mut t) = load_duo_thread(did) {
                                    t.title = new_title.clone();
                                    let _ = save_thread(&t);
                                }
                            }
                            self.set_notice(format!("Переименовано: {new_title}"));
                        }
                    }
                }
                KeyCode::Backspace => {
                    self.chat_list.rename_buf.pop();
                }
                KeyCode::Char(c)
                    if !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !key.modifiers.contains(KeyModifiers::ALT) =>
                {
                    self.chat_list.rename_buf.push(c);
                }
                _ => {}
            }
            return;
        }
        if self.chat_list.confirm_delete {
            match key.code {
                KeyCode::Esc | KeyCode::Char('n' | 'N' | 'т' | 'Т') if is_press => {
                    self.chat_list.confirm_delete = false;
                }
                KeyCode::Enter | KeyCode::Char('y' | 'Y' | 'н' | 'Н') if is_press => {
                    self.chat_list.confirm_delete = false;
                    if let Some(entry) = self.chat_list.current_selection() {
                        let key = chat_entry_key(&entry);
                        let old_title = entry.title.clone();
                        if let Some(ref did) = entry.duo_thread_id {
                            let _ = delete_duo_thread(did);
                        }
                        let mut meta = load_chat_meta();
                        meta.pinned.remove(&key);
                        meta.custom_titles.remove(&key);
                        if entry.duo_thread_id.is_none()
                            || entry.agy_id.is_some()
                            || entry.codex_id.is_some()
                        {
                            meta.hidden.insert(key.clone());
                        }
                        let _ = save_chat_meta(&meta);
                        self.chat_list.items.retain(|it| chat_entry_key(it) != key);
                        let max_idx = self.chat_list.filtered().len().saturating_sub(1);
                        self.chat_list.selected = self.chat_list.selected.min(max_idx);
                        if entry.duo_thread_id.as_deref() == Some(self.thread.id.as_str()) {
                            self.new_chat();
                        }
                        self.set_notice(format!("Чат удалён: {old_title}"));
                    }
                }
                _ => {}
            }
            return;
        }

        if is_press && key.code == KeyCode::F(2) {
            if let Some(entry) = self.chat_list.current_selection() {
                self.chat_list.renaming = true;
                self.chat_list.rename_buf = entry.title;
            }
            return;
        }
        if is_press
            && (key.modifiers.contains(KeyModifiers::CONTROL)
                || key.modifiers.contains(KeyModifiers::ALT))
        {
            if let KeyCode::Char(c) = key.code {
                let lc = c.to_lowercase().next().unwrap_or(c);
                if matches!(lc, 'p' | 'з') {
                    if let Some(entry) = self.chat_list.current_selection() {
                        let key = chat_entry_key(&entry);
                        let mut meta = load_chat_meta();
                        let now_pinned = if meta.pinned.contains(&key) {
                            meta.pinned.remove(&key);
                            false
                        } else {
                            meta.pinned.insert(key.clone());
                            true
                        };
                        let _ = save_chat_meta(&meta);
                        for item in &mut self.chat_list.items {
                            if chat_entry_key(item) == key {
                                item.pinned = now_pinned;
                            }
                        }
                        self.chat_list.items.sort_by(|a, b| {
                            b.pinned
                                .cmp(&a.pinned)
                                .then_with(|| b.updated_at.cmp(&a.updated_at))
                        });
                        if let Some(pos) = self
                            .chat_list
                            .filtered()
                            .iter()
                            .position(|it| chat_entry_key(it) == key)
                        {
                            self.chat_list.selected = pos;
                        } else {
                            let max_idx = self.chat_list.filtered().len().saturating_sub(1);
                            self.chat_list.selected = self.chat_list.selected.min(max_idx);
                        }
                        if let Some(ref did) = entry.duo_thread_id {
                            if did == &self.thread.id {
                                self.thread.pinned = now_pinned;
                                self.spawn_save_thread();
                            } else if let Some(mut t) = load_duo_thread(did) {
                                t.pinned = now_pinned;
                                let _ = save_thread(&t);
                            }
                        }
                        self.set_notice(if now_pinned {
                            "Чат закреплён ★"
                        } else {
                            "Чат откреплён"
                        });
                    }
                    return;
                }
                if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(lc, 'd' | 'в') {
                    if self.chat_list.current_selection().is_some() {
                        self.chat_list.confirm_delete = true;
                    }
                    return;
                }
            }
        }

        match key.code {
            KeyCode::Esc if is_press => {
                self.chat_list.open = false;
                self.chat_list.renaming = false;
                self.chat_list.rename_buf.clear();
                self.chat_list.confirm_delete = false;
            }
            KeyCode::Delete if is_press => {
                if self.chat_list.current_selection().is_some() {
                    self.chat_list.confirm_delete = true;
                }
            }
            KeyCode::Tab if is_press => self.chat_list.toggle_scope(),
            KeyCode::Left => self.chat_list.prev_filter(),
            KeyCode::Right => self.chat_list.next_filter(),
            KeyCode::Up => self.chat_list.move_up(),
            KeyCode::Down => self.chat_list.move_down(),
            KeyCode::Backspace => {
                self.chat_list.query.pop();
                self.chat_list.selected = 0;
            }
            KeyCode::Enter if is_press => {
                if let Some(entry) = self.chat_list.current_selection() {
                    self.user_interacted_before_continue = true;
                    self.open_chat_entry(entry);
                }
                self.chat_list.open = false;
            }
            KeyCode::Char(c) => {
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT)
                {
                    self.chat_list.query.push(c);
                    self.chat_list.selected = 0;
                }
            }
            _ => {}
        }
    }

    fn handle_model_picker_key(&mut self, key: KeyEvent) {
        let is_press = key.kind == KeyEventKind::Press;
        match key.code {
            KeyCode::Esc if is_press => self.model_picker.open = false,
            KeyCode::Tab if is_press => {
                if self.model_picker.is_agy_orchestrator_selected() {
                    if key.modifiers.contains(KeyModifiers::SHIFT) {
                        self.model_picker.orch_prev_field();
                    } else {
                        self.model_picker.orch_next_field();
                    }
                } else {
                    self.model_picker.active_tab = self.model_picker.active_tab.other();
                }
            }
            KeyCode::BackTab if is_press => {
                if self.model_picker.is_agy_orchestrator_selected() {
                    self.model_picker.orch_prev_field();
                } else {
                    self.model_picker.active_tab = self.model_picker.active_tab.other();
                }
            }
            KeyCode::Char('1') if is_press => self.model_picker.active_tab = AgentKind::Gemini,
            KeyCode::Char('2') if is_press => self.model_picker.active_tab = AgentKind::Gpt,
            KeyCode::Up => self.model_picker.move_up(),
            KeyCode::Down => self.model_picker.move_down(),
            KeyCode::Left => {
                if self.model_picker.is_agy_orchestrator_selected() {
                    self.model_picker.cycle_focused_orchestrator(false);
                } else {
                    self.model_picker.cycle_effort(false);
                }
            }
            KeyCode::Right => {
                if self.model_picker.is_agy_orchestrator_selected() {
                    self.model_picker.cycle_focused_orchestrator(true);
                } else {
                    self.model_picker.cycle_effort(true);
                }
            }
            KeyCode::Enter if is_press => {
                if let Some((pb, pe, eb, ee)) = self.model_picker.selected_agy_orchestrator() {
                    self.base_config.agy_orch_planner_model = pb.clone();
                    self.base_config.agy_orch_planner_effort = pe.clone();
                    self.base_config.agy_orch_executor_model = eb.clone();
                    self.base_config.agy_orch_executor_effort = ee.clone();
                    self.config.agy_orch_planner_model = pb;
                    self.config.agy_orch_planner_effort = pe;
                    self.config.agy_orch_executor_model = eb;
                    self.config.agy_orch_executor_effort = ee;
                }
                let mut notice = "Модели сохранены".to_string();
                if let Some(sel) = self.model_picker.selected_agy_selection() {
                    match sel {
                        AgyModelSelection::Single { model_id, effort } => {
                            self.base_config.agy_model = model_id.clone();
                            self.base_config.agy_effort = effort.clone();
                            self.config.agy_model = model_id;
                            self.config.agy_effort = effort;
                        }
                        AgyModelSelection::Orchestrator {
                            acp_model_id,
                            planner_base,
                            planner_effort,
                            executor_base,
                            executor_effort,
                        } => {
                            self.base_config.agy_model = acp_model_id.clone();
                            self.base_config.agy_effort.clear();
                            self.config.agy_model = acp_model_id;
                            self.config.agy_effort.clear();
                            let (p_id, e_id) = self.config.agy_orchestrator_role_ids();
                            sync_agy_orchestrator_settings(&p_id, &e_id);
                            notice = format!(
                                "Orchestrator: {} → {}",
                                compact_agy_role_short(&planner_base, &planner_effort),
                                compact_agy_role_short(&executor_base, &executor_effort),
                            );
                        }
                    }
                }
                if let Some((m, e)) = self.model_picker.selected_pair(AgentKind::Gpt) {
                    self.base_config.codex_model = m.clone();
                    self.base_config.codex_effort = e.clone();
                    self.config.codex_model = m;
                    self.config.codex_effort = e;
                }
                #[cfg(not(test))]
                let _ = self.base_config.save();
                self.model_picker.open = false;
                self.set_notice(notice);
            }
            _ => {}
        }
    }

    fn handle_usage_modal_key(&mut self, key: KeyEvent) {
        let is_press = key.kind == KeyEventKind::Press;
        match key.code {
            KeyCode::Esc | KeyCode::Enter if is_press => self.usage_modal.open = false,
            KeyCode::Up => self.usage_modal.scroll = self.usage_modal.scroll.saturating_sub(1),
            KeyCode::Down => self.usage_modal.scroll = self.usage_modal.scroll.saturating_add(1),
            KeyCode::PageUp => self.usage_modal.scroll = self.usage_modal.scroll.saturating_sub(5),
            KeyCode::PageDown => self.usage_modal.scroll = self.usage_modal.scroll.saturating_add(5),
            KeyCode::Char(c) if is_press => {
                let lc = c.to_lowercase().next().unwrap_or(c);
                match lc {
                    'r' | 'к' => {
                        self.spawn_quota_refresh();
                        self.spawn_agy_usage_fetch();
                    }
                    'q' | 'й' => self.usage_modal.open = false,
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn open_chat_list(&mut self) {
        self.chat_list.open = true;
        self.chat_list.loading = true;
        self.chat_list.query.clear();
        self.chat_list.selected = 0;
        self.chat_list.renaming = false;
        self.chat_list.rename_buf.clear();
        self.chat_list.confirm_delete = false;
        self.chat_list.current_workspace = self.thread.workspace.clone();
        self.chat_list.scope = self.config.default_chat_scope;
        self.chat_list.kind_filter = self.config.default_chat_filter;

        let agy_bin = self.config.agy_bin.clone();
        let tx = self.tx.clone();
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                let items = list_all_chats(&agy_bin).await;
                let _ = tx.send(AppEvent::ChatsLoaded(items));
            });
        }
    }

    fn open_model_picker(&mut self) {
        self.model_picker.sync_from_config(&self.config);
        self.model_picker.open = true;
    }

    fn open_chat_entry(&mut self, entry: ChatListEntry) {
        if self.busy_label.is_some() {
            self.cancel_active();
        }
        self.active_plan_confirm = None;
        self.active_permission = None;
        self.active_question = None;
        self.pending_images.clear();
        self.set_bash_mode(false);
        self.md_cache.clear();
        let mode_override = self.explicit_mode.take();

        if let Some(ref did) = entry.duo_thread_id {
            if let Some(mut t) = load_duo_thread(did) {
                let synced = sync_thread_with_native(&mut t);
                if let Some(m) = mode_override {
                    self.mode = m;
                } else if t.agy_session_id.is_some() && t.codex_session_id.is_none() {
                    self.mode = ChatMode::Gemini;
                } else if t.codex_session_id.is_some() && t.agy_session_id.is_none() {
                    self.mode = ChatMode::Gpt;
                }
                self.thread = t;
                self.reload_project_config(false);
                self.skills = discover_local_skills(&self.thread.workspace);
                self.tasks.clear();
                self.pending_images.clear();
                self.queued_prompts.clear();
                self.selection = None;
                self.close_search();
                self.scroll_to_bottom();
                self.sync_history_from_thread();
                if synced {
                    self.spawn_save_thread();
                }
                self.set_notice(format!("Чат: {}", self.thread.title));
                return;
            }
        }

        let ws = entry
            .workspaces
            .iter()
            .find(|w| std::path::Path::new(w).is_dir())
            .cloned()
            .unwrap_or_else(|| self.thread.workspace.clone());
        let mut t = DuoThread::new(ws);
        t.title = entry.title;
        if let Some(aid) = entry.agy_id {
            let msgs = load_native_agy_messages(&aid);
            t.agy_session_id = Some(aid);
            t.last_synced_agy_idx = msgs.len();
            t.messages = msgs;
            self.mode = mode_override.unwrap_or(ChatMode::Gemini);
        } else if let Some(cid) = entry.codex_id {
            let msgs = load_native_codex_messages(&cid);
            t.codex_session_id = Some(cid);
            t.last_synced_codex_idx = msgs.len();
            t.messages = msgs;
            self.mode = mode_override.unwrap_or(ChatMode::Gpt);
        }
        self.thread = t;
        self.reload_project_config(false);
        self.skills = discover_local_skills(&self.thread.workspace);
        self.tasks.clear();
        self.queued_prompts.clear();
        self.selection = None;
        self.close_search();
        self.scroll_to_bottom();
        self.sync_history_from_thread();
        self.spawn_save_thread();
        self.set_notice(format!("Чат: {}", self.thread.title));
    }

    fn new_chat(&mut self) {
        self.user_interacted_before_continue = true;
        if self.busy_label.is_some() {
            self.cancel_active();
        }
        self.spawn_save_thread();
        self.thread = DuoThread::new(self.thread.workspace.clone());
        self.set_bash_mode(false);
        self.active_plan_confirm = None;
        self.active_permission = None;
        self.active_question = None;
        self.pending_images.clear();
        self.queued_prompts.clear();
        self.tasks.clear();
        match self.config.new_chat_mode {
            NewChatModePolicy::UseDefault => {
                let target_mode = self.config.resolved_startup_mode();
                self.set_mode(target_mode);
                self.orch_dir = self.config.default_orch_direction;
            }
            NewChatModePolicy::KeepCurrent => {}
            NewChatModePolicy::Gemini => self.set_mode(ChatMode::Gemini),
            NewChatModePolicy::Gpt => self.set_mode(ChatMode::Gpt),
            NewChatModePolicy::Orch => self.set_mode(ChatMode::Orch),
        }
        if self.config.reset_safety_on_new_chat {
            self.safety = self.config.default_safety_mode;
        }
        self.tasks_expanded = self.config.tasks_behavior == TasksPanelBehavior::Expanded;
        self.selection = None;
        self.input_sel_anchor = None;
        self.close_search();
        self.md_cache.clear();
        self.scroll_to_bottom();
        self.sync_history_from_thread();
        self.set_notice("Создан новый чат");
    }

    fn sync_history_from_thread(&mut self) {
        self.prompt_history = self.global_prompt_history.clone();
        self.bash_history = self.global_bash_history.clone();

        for msg in &self.thread.messages {
            match &msg.role {
                MessageRole::User => {
                    let txt = msg.content.trim();
                    if !txt.is_empty() {
                        self.prompt_history.retain(|x| x != txt);
                        Self::push_history_entry(&mut self.prompt_history, txt);
                    }
                }
                MessageRole::Bash { command, .. } => {
                    let cmd = command.trim();
                    if !cmd.is_empty() {
                        self.bash_history.retain(|x| x != cmd);
                        Self::push_history_entry(&mut self.bash_history, cmd);
                    }
                }
                _ => {}
            }
        }
        self.history_idx = None;
        self.history_draft = None;
    }

    fn set_mode(&mut self, mode: ChatMode) {
        self.mode = mode;
        if self.base_config.remember_last_mode && self.base_config.last_used_mode != mode {
            self.base_config.last_used_mode = mode;
            self.config.last_used_mode = mode;
            self.spawn_save_config();
        }
    }

    fn spawn_save_config(&self) {
        let cfg = self.base_config.clone();
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                let _ = tokio::task::spawn_blocking(move || cfg.save()).await;
            });
        }
    }

    fn record_history(&mut self, bash: bool, entry: &str) {
        if bash {
            Self::push_history_entry(&mut self.bash_history, entry);
            Self::push_history_entry(&mut self.global_bash_history, entry);
        } else {
            Self::push_history_entry(&mut self.prompt_history, entry);
            Self::push_history_entry(&mut self.global_prompt_history, entry);
        }
        if self.config.persist_input_history {
            if let Ok(rt) = tokio::runtime::Handle::try_current() {
                let prompt = self.global_prompt_history.clone();
                let bash_hist = self.global_bash_history.clone();
                rt.spawn(async move {
                    let _ = tokio::task::spawn_blocking(move || {
                        save_input_history(&prompt, &bash_hist)
                    })
                    .await;
                });
            }
        }
    }

    fn maybe_notify_user(&self, summary: &str) {
        if cfg!(test) {
            return;
        }
        use std::io::Write;
        let mut out = std::io::stdout();
        let _ = out.write_all(b"\x07");
        let _ = out.flush();
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let body = summary.to_string();
            rt.spawn(async move {
                let _ = tokio::process::Command::new("notify-send")
                    .args(["duo", &body])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .await;
            });
        }
    }

    fn scroll_up(&mut self, lines: usize) {
        if self.max_scroll == 0 || lines == 0 {
            return;
        }
        if !self.config.smooth_scroll {
            self.scroll_anim_target = None;
            self.scroll_anim_pos = None;
            let cur = self
                .scroll_anchor_top
                .unwrap_or(self.max_scroll)
                .min(self.max_scroll);
            let next = cur.saturating_sub(lines);
            if next < self.max_scroll {
                self.scroll_anchor_top = Some(next);
            }
            return;
        }
        let cur_visual = self
            .scroll_anchor_top
            .unwrap_or(self.max_scroll)
            .min(self.max_scroll);
        let base_target = self
            .scroll_anim_target
            .unwrap_or(cur_visual)
            .min(self.max_scroll);
        let next_target = base_target.saturating_sub(lines);
        if self.scroll_anim_pos.is_none() {
            self.scroll_anim_pos = Some(cur_visual as f64);
        }
        self.scroll_anim_target = Some(next_target);
        self.step_smooth_scroll();
    }

    fn scroll_down(&mut self, lines: usize) {
        if self.scroll_anchor_top.is_none() && self.scroll_anim_target.is_none() {
            return;
        }
        if !self.config.smooth_scroll {
            self.scroll_anim_target = None;
            self.scroll_anim_pos = None;
            if let Some(cur) = self.scroll_anchor_top {
                let next = cur.min(self.max_scroll).saturating_add(lines);
                if next >= self.max_scroll {
                    self.scroll_anchor_top = None;
                } else {
                    self.scroll_anchor_top = Some(next);
                }
            }
            return;
        }
        let cur_visual = self
            .scroll_anchor_top
            .unwrap_or(self.max_scroll)
            .min(self.max_scroll);
        let base_target = self
            .scroll_anim_target
            .unwrap_or(cur_visual)
            .min(self.max_scroll);
        let next_target = base_target.saturating_add(lines).min(self.max_scroll);
        if self.scroll_anim_pos.is_none() {
            self.scroll_anim_pos = Some(cur_visual as f64);
        }
        self.scroll_anim_target = Some(next_target);
        self.step_smooth_scroll();
    }

    fn step_smooth_scroll(&mut self) -> bool {
        if self.max_scroll == 0 {
            self.scroll_anim_target = None;
            self.scroll_anim_pos = None;
            self.scroll_anchor_top = None;
            return true;
        }
        let Some(raw_target) = self.scroll_anim_target else {
            self.scroll_anim_pos = None;
            return false;
        };
        let target = raw_target.min(self.max_scroll);
        let cur_pos = self.scroll_anim_pos.unwrap_or_else(|| {
            self.scroll_anchor_top
                .unwrap_or(self.max_scroll)
                .min(self.max_scroll) as f64
        });
        let diff = (target as f64) - cur_pos;
        if diff.abs() <= 0.35 {
            self.scroll_anim_target = None;
            self.scroll_anim_pos = None;
            self.scroll_anchor_top = if target >= self.max_scroll {
                None
            } else {
                Some(target)
            };
            return true;
        }
        let min_step = 0.55_f64.min(diff.abs());
        let step = if diff > 0.0 {
            (diff * 0.32).max(min_step).min(diff)
        } else {
            (diff * 0.32).min(-min_step).max(diff)
        };
        let next_pos = cur_pos + step;
        self.scroll_anim_pos = Some(next_pos);
        let snapped = next_pos.round().clamp(0.0, self.max_scroll as f64) as usize;
        let prev = self.scroll_anchor_top;
        if (next_pos - target as f64).abs() <= 0.35 {
            self.scroll_anim_target = None;
            self.scroll_anim_pos = None;
            self.scroll_anchor_top = if target >= self.max_scroll {
                None
            } else {
                Some(target)
            };
        } else {
            self.scroll_anchor_top = if snapped >= self.max_scroll && target >= self.max_scroll {
                None
            } else {
                Some(snapped.min(self.max_scroll.saturating_sub(1)))
            };
        }
        prev != self.scroll_anchor_top || self.scroll_anim_target.is_none()
    }

    fn scroll_to_bottom(&mut self) {
        self.scroll_anchor_top = None;
        self.scroll_anim_target = None;
        self.scroll_anim_pos = None;
    }

    fn is_scrolled_up(&self) -> bool {
        self.scroll_anchor_top
            .is_some_and(|top| top < self.max_scroll)
    }

    fn submit_input(&mut self) {
        self.user_interacted_before_continue = true;
        let text = self.take_input_text();
        let trimmed = text.trim();

        if self.bash_mode {
            if trimmed.is_empty() {
                return;
            }
            if trimmed == "exit" {
                self.set_bash_mode(false);
                self.set_notice("Выход из режима BASH");
                return;
            }
            self.record_history(true, trimmed);
            if self.busy_label.is_some() {
                if self.config.busy_send_mode == BusySendMode::SendImmediately {
                    self.cancel_active();
                    self.start_bash_command(trimmed.to_string());
                } else {
                    self.queued_prompts.push_back(QueuedPrompt {
                        text: trimmed.to_string(),
                        images: Vec::new(),
                        bash: true,
                    });
                    self.set_notice(format!(
                        "Команда bash в очереди ({}) — выполнится после ответа (Alt+I: сразу)",
                        self.queued_prompts.len()
                    ));
                }
            } else {
                self.start_bash_command(trimmed.to_string());
            }
            return;
        }

        if let Some(after_bang) = trimmed.strip_prefix('!') {
            let cmd = after_bang.trim();
            if cmd.is_empty() {
                self.set_bash_mode(true);
                self.set_notice("Режим BASH (!) — Enter выполнить, Esc / Backspace выйти");
            } else {
                self.record_history(true, cmd);
                self.record_history(false, trimmed);
                if self.busy_label.is_some() {
                    if self.config.busy_send_mode == BusySendMode::SendImmediately {
                        self.cancel_active();
                        self.start_bash_command(cmd.to_string());
                    } else {
                        self.queued_prompts.push_back(QueuedPrompt {
                            text: cmd.to_string(),
                            images: Vec::new(),
                            bash: true,
                        });
                        self.set_notice(format!(
                            "Команда bash в очереди ({}) — выполнится после ответа (Alt+I: сразу)",
                            self.queued_prompts.len()
                        ));
                    }
                } else {
                    self.start_bash_command(cmd.to_string());
                }
            }
            return;
        }

        if trimmed.is_empty() && self.pending_images.is_empty() {
            return;
        }

        if !trimmed.is_empty() {
            self.record_history(false, trimmed);
        }

        if trimmed.starts_with('/') && !self.is_skill_invocation(trimmed) {
            self.handle_slash_command(trimmed);
            return;
        }

        let mut attached_images = std::mem::take(&mut self.pending_images);
        for extra in extract_at_images(trimmed, &self.thread.workspace) {
            if !attached_images.contains(&extra) {
                attached_images.push(extra);
            }
        }

        let prompt_text = if trimmed.is_empty() {
            "Посмотри приложенное изображение.".to_string()
        } else {
            trimmed.to_string()
        };

        if self.busy_label.is_some() {
            if self.config.busy_send_mode == BusySendMode::SendImmediately {
                self.send_immediately_while_busy(prompt_text, attached_images);
            } else {
                self.queued_prompts.push_back(QueuedPrompt {
                    text: prompt_text,
                    images: attached_images,
                    bash: false,
                });
                self.set_notice(format!(
                    "Запрос в очереди ({}) — отправится после ответа (Alt+I: сразу)",
                    self.queued_prompts.len()
                ));
            }
            return;
        }

        self.dispatch_user_prompt(prompt_text, attached_images);
    }

    fn toggle_busy_send_mode(&mut self) {
        let next = self.config.busy_send_mode.toggle();
        self.set_busy_send_mode(next);
    }

    fn set_busy_send_mode(&mut self, mode: BusySendMode) {
        self.base_config.busy_send_mode = mode;
        self.config.busy_send_mode = mode;
        #[cfg(not(test))]
        let _ = self.base_config.save();
        self.set_notice(format!("Режим отправки: {}", mode.label()));
        if mode == BusySendMode::SendImmediately && self.busy_label.is_some() {
            if let Some(next) = self.queued_prompts.pop_front() {
                if next.bash {
                    self.cancel_active();
                    self.start_bash_command(next.text);
                } else {
                    self.send_immediately_while_busy(next.text, next.images);
                }
            }
        }
    }

    fn send_immediately_while_busy(&mut self, prompt_text: String, attached_images: Vec<String>) {
        let target_agent = match self.mode {
            ChatMode::Gemini => Some(AgentKind::Gemini),
            ChatMode::Gpt => Some(AgentKind::Gpt),
            ChatMode::Orch => None,
        };

        if let (Some(agent), Some(active_agent)) = (target_agent, self.active_agent) {
            if agent == active_agent {
                if let Some(ref stx) = self.steer_tx {
                    let steer = SteerMessage {
                        prompt: prompt_text.clone(),
                        images: attached_images.clone(),
                    };
                    if stx.send(steer).is_ok() {
                        // Dismiss any blocking permission/question prompt so backend steering proceeds.
                        if let Some(perm) = self.active_permission.take() {
                            let _ = perm.req.responder.send(None);
                        }
                        if let Some(q) = self.active_question.take() {
                            if let Some(resp) = q.req.responder {
                                let _ = resp.send(None);
                            }
                        }

                        // Finalize partial assistant output or drop empty trailing placeholder.
                        if let Some(idx) = self.streaming_msg_idx {
                            let is_empty_tail = idx + 1 == self.thread.messages.len()
                                && self.thread.messages.get(idx).is_some_and(|m| {
                                    matches!(m.role, MessageRole::Assistant(_))
                                        && m.content.trim().is_empty()
                                });
                            if is_empty_tail {
                                self.thread.messages.pop();
                            } else if let Some(msg) = self.thread.messages.get_mut(idx) {
                                if msg.response_secs.is_none() {
                                    msg.response_secs =
                                        self.turn_started_at.map(|t| t.elapsed().as_secs_f32());
                                }
                                if msg.tokens_per_sec.is_none() {
                                    msg.tokens_per_sec = self.live_tps;
                                }
                            }
                        }

                        if self.thread.messages.is_empty() || self.thread.title == "Новый чат" {
                            self.thread.title = truncate_chars(&prompt_text, 42);
                        }
                        self.thread.messages.push(ChatMessage {
                            id: uuid::Uuid::new_v4().to_string(),
                            timestamp: Utc::now(),
                            role: MessageRole::User,
                            content: prompt_text,
                            model: None,
                            tokens_per_sec: None,
                            response_secs: None,
                            images: attached_images,
                            tool_call_id: None,
                            tool_status: None,
                            tool_category: None,
                            tool_target: None,
                            tool_diff: None,
                        });
                        let model = match agent {
                            AgentKind::Gemini => self.config.agy_model.clone(),
                            AgentKind::Gpt => self.config.codex_model.clone(),
                        };
                        self.thread.messages.push(ChatMessage {
                            id: uuid::Uuid::new_v4().to_string(),
                            timestamp: Utc::now(),
                            role: MessageRole::Assistant(agent),
                            content: String::new(),
                            model: Some(model.clone()),
                            tokens_per_sec: None,
                            response_secs: None,
                            images: Vec::new(),
                            tool_call_id: None,
                            tool_status: None,
                            tool_category: None,
                            tool_target: None,
                            tool_diff: None,
                        });
                        self.streaming_msg_idx = Some(self.thread.messages.len() - 1);
                        let synced = self.thread.messages.len();
                        match agent {
                            AgentKind::Gemini => self.thread.last_synced_agy_idx = synced,
                            AgentKind::Gpt => self.thread.last_synced_codex_idx = synced,
                        }
                        self.busy_label = Some(format!("{} ({model}) думает...", agent.label()));
                        self.reset_turn_timing();
                        self.thread.updated_at = Utc::now();
                        self.scroll_to_bottom();
                        self.set_notice(format!(
                            "{}: отправка сразу (Send Immediately)...",
                            agent.label()
                        ));
                        return;
                    }
                }
            }
        }

        // Different agent, Orchestrator, or Bash: cleanly cancel current turn and immediately start new one.
        self.cancel_active();
        self.dispatch_user_prompt(prompt_text, attached_images);
    }

    fn dispatch_user_prompt(&mut self, prompt_text: String, attached_images: Vec<String>) {
        if self.thread.messages.is_empty() || self.thread.title == "Новый чат" {
            self.thread.title = truncate_chars(&prompt_text, 42);
        }

        self.thread.messages.push(ChatMessage {
            id: uuid::Uuid::new_v4().to_string(),
            timestamp: Utc::now(),
            role: MessageRole::User,
            content: prompt_text.clone(),
            model: None,
            tokens_per_sec: None,
            response_secs: None,
            images: attached_images.clone(),
            tool_call_id: None,
            tool_status: None,
            tool_category: None,
            tool_target: None,
            tool_diff: None,
        });
        self.thread.updated_at = Utc::now();
        self.scroll_to_bottom();

        match self.mode {
            ChatMode::Gemini => {
                self.start_single_agent(AgentKind::Gemini, prompt_text, attached_images)
            }
            ChatMode::Gpt => self.start_single_agent(AgentKind::Gpt, prompt_text, attached_images),
            ChatMode::Orch => self.start_orchestration(prompt_text, attached_images),
        }
    }

    fn start_single_agent(&mut self, agent: AgentKind, user_prompt: String, images: Vec<String>) {
        let (full_prompt, synced_idx) = build_prompt_with_handoff_opts(
            &self.thread,
            agent,
            &user_prompt,
            self.config.handoff_enabled,
            self.config.handoff_max_messages,
        );
        match agent {
            AgentKind::Gemini => self.thread.last_synced_agy_idx = synced_idx,
            AgentKind::Gpt => self.thread.last_synced_codex_idx = synced_idx,
        }

        let (bin_path, model, effort, session_id) = match agent {
            AgentKind::Gemini => (
                self.config.agy_bin.clone(),
                self.config.agy_model.clone(),
                self.config.agy_effort.clone(),
                self.thread.agy_session_id.clone(),
            ),
            AgentKind::Gpt => (
                self.config.codex_bin.clone(),
                self.config.codex_model.clone(),
                self.config.codex_effort.clone(),
                self.thread.codex_session_id.clone(),
            ),
        };

        self.thread.messages.push(ChatMessage {
            id: uuid::Uuid::new_v4().to_string(),
            timestamp: Utc::now(),
            role: MessageRole::Assistant(agent),
            content: String::new(),
            model: Some(model.clone()),
            tokens_per_sec: None,
            response_secs: None,
            images: Vec::new(),
            tool_call_id: None,
            tool_status: None,
            tool_category: None,
            tool_target: None,
            tool_diff: None,
        });
        self.streaming_msg_idx = Some(self.thread.messages.len() - 1);
        self.busy_label = Some(format!("{} ({model}) думает...", agent.label()));
        self.reset_turn_timing();

        self.active_turn_id = self.active_turn_id.wrapping_add(1);
        let turn_id = self.active_turn_id;
        self.active_agent = Some(agent);

        let (cancel_tx, cancel_rx) = watch::channel(false);
        self.cancel_tx = Some(cancel_tx);
        let (steer_tx, steer_rx) = mpsc::unbounded_channel::<SteerMessage>();
        self.steer_tx = Some(steer_tx);

        let (agy_orch_planner, agy_orch_executor) =
            if agent == AgentKind::Gemini && is_agy_orchestrator_model(&model) {
                let (p, e) = self.config.agy_orchestrator_role_ids();
                (Some(p), Some(e))
            } else {
                (None, None)
            };

        let (btx, mut brx) = mpsc::unbounded_channel::<BackendEvent>();
        let opts = RunOptions {
            bin_path,
            workspace: self.thread.workspace.clone(),
            model,
            effort,
            safety: self.safety,
            session_id,
            prompt: full_prompt,
            images,
            agy_orch_planner,
            agy_orch_executor,
        };
        tokio::spawn(run_agent_turn(agent, opts, btx, cancel_rx, steer_rx));

        let app_tx = self.tx.clone();
        tokio::spawn(async move {
            while let Some(ev) = brx.recv().await {
                let _ = app_tx.send(AppEvent::SingleBackend(turn_id, agent, ev));
            }
        });
    }

    fn start_orchestration(&mut self, user_task: String, images: Vec<String>) {
        let planner = self.orch_dir.planner();
        let (handoff_context, _) = build_prompt_with_handoff_opts(
            &self.thread,
            planner,
            "",
            self.config.handoff_enabled,
            self.config.handoff_max_messages,
        );
        let msg_len = self.thread.messages.len();
        self.thread.last_synced_agy_idx = msg_len;
        self.thread.last_synced_codex_idx = msg_len;

        self.busy_label = Some(format!("Оркестратор ({}) готовит план...", self.orch_dir.label()));
        self.streaming_msg_idx = None;
        self.reset_turn_timing();

        self.active_turn_id = self.active_turn_id.wrapping_add(1);
        let turn_id = self.active_turn_id;
        self.active_agent = None;
        self.steer_tx = None;

        let (cancel_tx, cancel_rx) = watch::channel(false);
        self.cancel_tx = Some(cancel_tx);

        let (otx, mut orx) = mpsc::unbounded_channel::<OrchEvent>();
        let req = OrchRequest {
            user_task,
            direction: self.orch_dir,
            safety: self.safety,
            workspace: self.thread.workspace.clone(),
            config: self.config.clone(),
            agy_session_id: self.thread.agy_session_id.clone(),
            codex_session_id: self.thread.codex_session_id.clone(),
            handoff_context,
            images,
        };
        tokio::spawn(run_orchestration(req, otx, cancel_rx));

        let app_tx = self.tx.clone();
        tokio::spawn(async move {
            while let Some(ev) = orx.recv().await {
                let _ = app_tx.send(AppEvent::Orch(turn_id, ev));
            }
        });
    }

    fn handle_app_event(&mut self, ev: AppEvent) {
        match ev {
            AppEvent::ChatsLoaded(items) => {
                self.chat_list.items = items;
                self.chat_list.loading = false;
                self.needs_redraw = true;
            }
            AppEvent::ContinueLatestLoaded(items) => {
                if self.user_interacted_before_continue {
                    return;
                }
                let cur_ws = normalize_workspace_path(&self.thread.workspace);
                let in_ws = items
                    .iter()
                    .find(|e| e.workspaces.iter().any(|w| w == &cur_ws))
                    .cloned();
                if let Some(entry) = in_ws {
                    self.open_chat_entry(entry);
                } else if let Some(entry) = items.into_iter().next() {
                    self.open_chat_entry(entry);
                    self.set_notice(format!(
                        "Открыт последний чат (другая папка): {}",
                        self.thread.title
                    ));
                } else {
                    self.set_notice("Сохранённых чатов пока нет");
                }
                self.needs_redraw = true;
            }
            AppEvent::AgyModelsLoaded(models) => {
                if !models.is_empty() {
                    self.model_picker.agy_models = models;
                    self.model_picker.sync_from_config(&self.config);
                    self.needs_redraw = true;
                }
            }
            AppEvent::AgyUsageLoaded(snap) => {
                let before = self.quota.clone();
                apply_agy_quota(&mut self.quota, snap);
                if self.quota != before {
                    self.needs_redraw = true;
                }
            }
            AppEvent::QuotasLoaded(q) => {
                if self.quota != q {
                    self.quota = q;
                    self.needs_redraw = true;
                }
            }
            AppEvent::FilesCompleted { req_id, items } => {
                if req_id != self.completion_req_id {
                    return;
                }
                self.completion.items = items;
                self.completion.active = !self.completion.items.is_empty();
                if self.completion.selected >= self.completion.items.len() {
                    self.completion.selected = 0;
                }
                self.needs_redraw = true;
            }
            AppEvent::ClipboardPasted { image, text } => {
                self.apply_clipboard_paste(image, text);
                self.needs_redraw = true;
            }
            AppEvent::BashCdResult { command, result } => {
                self.busy_label = None;
                self.clear_turn_timing();
                match result {
                    Some(res) => {
                        self.apply_bash_cd_result(command, res);
                        self.maybe_dispatch_queued_prompt();
                    }
                    None => self.launch_bash_process(command),
                }
                self.needs_redraw = true;
            }
            AppEvent::SingleBackend(turn_id, agent, bev) => {
                if turn_id != self.active_turn_id {
                    return;
                }
                if let BackendEvent::SteerFallback(steer) = bev {
                    self.cancel_tx = None;
                    self.steer_tx = None;
                    self.active_agent = None;
                    if let Some(idx) = self.streaming_msg_idx {
                        let is_empty_tail = idx + 1 == self.thread.messages.len()
                            && self.thread.messages.get(idx).is_some_and(|m| {
                                matches!(m.role, MessageRole::Assistant(_))
                                    && m.content.trim().is_empty()
                            });
                        if is_empty_tail {
                            self.thread.messages.pop();
                        }
                    }
                    self.start_single_agent(agent, steer.prompt, steer.images);
                    self.set_notice(format!(
                        "{}: перезапуск хода для немедленной отправки",
                        agent.label()
                    ));
                    self.needs_redraw = true;
                    return;
                }
                let succeeded = matches!(bev, BackendEvent::Done { .. });
                let finished = self.apply_backend_event(agent, bev);
                if finished {
                    let turn_secs = self
                        .turn_started_at
                        .map(|t| t.elapsed().as_secs())
                        .unwrap_or(0);
                    self.busy_label = None;
                    self.streaming_msg_idx = None;
                    self.cancel_tx = None;
                    self.steer_tx = None;
                    self.active_agent = None;
                    self.clear_turn_timing();
                    let synced = self.thread.messages.len();
                    match agent {
                        AgentKind::Gemini => {
                            self.thread.last_synced_agy_idx = synced;
                            if succeeded && self.quota.agy_status == "LIMIT" {
                                self.quota.agy_status.clear();
                            }
                        }
                        AgentKind::Gpt => self.thread.last_synced_codex_idx = synced,
                    }
                    if self.config.tasks_behavior == TasksPanelBehavior::AutoHideAfterTurn {
                        self.tasks.clear();
                    }
                    if self.config.notify_on_long_turn_secs > 0
                        && turn_secs >= self.config.notify_on_long_turn_secs
                    {
                        self.maybe_notify_user(&format!(
                            "{}: ответ завершён ({turn_secs}с)",
                            agent.label()
                        ));
                    }
                    self.spawn_quota_refresh();
                    if agent == AgentKind::Gemini {
                        self.spawn_agy_usage_fetch();
                    }
                    self.spawn_save_thread();
                    if succeeded && self.active_question.is_none() {
                        self.maybe_dispatch_queued_prompt();
                    }
                }
                self.needs_redraw = true;
            }
            AppEvent::Orch(turn_id, oev) => {
                if turn_id != self.active_turn_id {
                    return;
                }
                match oev {
                OrchEvent::StepStarted {
                    from,
                    to,
                    phase,
                    active_agent,
                    model,
                } => {
                    self.needs_redraw = true;
                    self.thread.messages.push(ChatMessage::basic(
                        MessageRole::OrchStep {
                            from,
                            to,
                            phase: phase.clone(),
                        },
                        String::new(),
                    ));
                    self.thread.messages.push(ChatMessage {
                        id: uuid::Uuid::new_v4().to_string(),
                        timestamp: Utc::now(),
                        role: MessageRole::Assistant(active_agent),
                        content: String::new(),
                        model: Some(model.clone()),
                        tokens_per_sec: None,
                        response_secs: None,
                        images: Vec::new(),
                        tool_call_id: None,
                        tool_status: None,
                        tool_category: None,
                        tool_target: None,
                        tool_diff: None,
                    });
                    self.streaming_msg_idx = Some(self.thread.messages.len() - 1);
                    self.busy_label = Some(format!(
                        "{}: {} ({model})...",
                        phase,
                        active_agent.label()
                    ));
                    self.reset_turn_timing();
                }
                OrchEvent::Backend(agent, bev) => {
                    self.apply_backend_event(agent, bev);
                    self.needs_redraw = true;
                }
                OrchEvent::TasksUpdated(steps) => {
                    self.tasks = steps;
                    self.needs_redraw = true;
                }
                OrchEvent::AwaitPlanConfirm {
                    delegated_task,
                    responder,
                } => {
                    self.push_system_message(format!(
                        "Задание для исполнителя:\n{}",
                        truncate_chars(&delegated_task, 500)
                    ));
                    self.active_plan_confirm = Some(ActivePlanConfirmOverlay {
                        responder,
                        selected: 0,
                        typing_revision: false,
                        revision_buf: String::new(),
                    });
                    self.busy_label = Some("Ожидается подтверждение плана...".into());
                    if self.config.notify_on_prompt_overlay {
                        self.maybe_notify_user("Требуется подтверждение плана оркестратора");
                    }
                    self.needs_redraw = true;
                }
                OrchEvent::Finished => {
                    let turn_secs = self
                        .turn_started_at
                        .map(|t| t.elapsed().as_secs())
                        .unwrap_or(0);
                    self.busy_label = None;
                    self.streaming_msg_idx = None;
                    self.cancel_tx = None;
                    self.clear_turn_timing();
                    let synced = self.thread.messages.len();
                    self.thread.last_synced_agy_idx = synced;
                    self.thread.last_synced_codex_idx = synced;
                    if self.config.tasks_behavior == TasksPanelBehavior::AutoHideAfterTurn {
                        self.tasks.clear();
                    }
                    if self.config.notify_on_long_turn_secs > 0
                        && turn_secs >= self.config.notify_on_long_turn_secs
                    {
                        self.maybe_notify_user(&format!("Оркестратор завершил ({turn_secs}с)"));
                    }
                    self.spawn_quota_refresh();
                    self.spawn_agy_usage_fetch();
                    self.spawn_save_thread();
                    self.maybe_dispatch_queued_prompt();
                    self.needs_redraw = true;
                }
                OrchEvent::Aborted(reason) => {
                    self.push_system_message(format!("Оркестрация остановлена: {reason}"));
                    self.busy_label = None;
                    self.streaming_msg_idx = None;
                    self.cancel_tx = None;
                    self.clear_turn_timing();
                    self.spawn_save_thread();
                    self.needs_redraw = true;
                }
            }
            }
            AppEvent::Bash(turn_id, bev) => {
                if turn_id != self.active_turn_id {
                    return;
                }
                match bev {
                BashEvent::Output(line) => {
                    if let Some(idx) = self.streaming_msg_idx {
                        if let Some(msg) = self.thread.messages.get_mut(idx) {
                            let max_bash_bytes = self.config.bash_max_output_kb.max(4) * 1024;
                            if msg.content.len() < max_bash_bytes {
                                msg.content.push_str(&line);
                                msg.content.push('\n');
                            } else if !msg.content.ends_with("... [вывод обрезан]") {
                                msg.content.push_str("... [вывод обрезан]");
                            }
                        }
                    }
                }
                BashEvent::Done { exit_code } => {
                    if let Some(idx) = self.streaming_msg_idx {
                        if let Some(msg) = self.thread.messages.get_mut(idx) {
                            if let MessageRole::Bash {
                                exit_code: ref mut ec,
                                ..
                            } = msg.role
                            {
                                *ec = exit_code;
                            }
                            msg.content = msg.content.trim_end().to_string();
                            msg.response_secs =
                                self.turn_started_at.map(|t| t.elapsed().as_secs_f32());
                        }
                    }
                    self.busy_label = None;
                    self.streaming_msg_idx = None;
                    self.cancel_tx = None;
                    self.clear_turn_timing();
                    self.thread.updated_at = Utc::now();
                    self.spawn_save_thread();
                    self.maybe_dispatch_queued_prompt();
                }
                BashEvent::Error(err) => {
                    if let Some(idx) = self.streaming_msg_idx {
                        if let Some(msg) = self.thread.messages.get_mut(idx) {
                            if !msg.content.is_empty() && !msg.content.ends_with('\n') {
                                msg.content.push('\n');
                            }
                            msg.content.push_str(&err);
                            if let MessageRole::Bash {
                                exit_code: ref mut ec,
                                ..
                            } = msg.role
                            {
                                *ec = Some(if err.contains("Esc") { 130 } else { 1 });
                            }
                            msg.response_secs =
                                self.turn_started_at.map(|t| t.elapsed().as_secs_f32());
                        }
                    }
                    self.busy_label = None;
                    self.streaming_msg_idx = None;
                    self.cancel_tx = None;
                    self.clear_turn_timing();
                    self.thread.updated_at = Utc::now();
                    self.spawn_save_thread();
                }
                }
                self.needs_redraw = true;
            }
        }
    }

    fn apply_backend_event(&mut self, agent: AgentKind, bev: BackendEvent) -> bool {
        match bev {
            BackendEvent::SessionId(kind, sid) => {
                match kind {
                    AgentKind::Gemini => self.thread.agy_session_id = Some(sid),
                    AgentKind::Gpt => self.thread.codex_session_id = Some(sid),
                }
                false
            }
            BackendEvent::PromptSent => {
                self.prompt_sent_at = Some(Instant::now());
                false
            }
            BackendEvent::SteerApplied(note) => {
                self.set_notice(note);
                false
            }
            BackendEvent::SteerFallback(_) => true,
            BackendEvent::TextDelta(delta) => {
                let now = Instant::now();
                let ch_cnt = delta.chars().count();
                let est_tok = estimate_tokens(&delta);
                if let Some(prev) = self.last_delta_at {
                    let dt = now.saturating_duration_since(prev).as_secs_f32();
                    if dt <= 3.0 {
                        self.active_stream_secs += dt;
                        self.active_stream_chars = self.active_stream_chars.saturating_add(ch_cnt);
                        self.active_stream_est_tokens += est_tok;
                    }
                }
                self.last_delta_at = Some(now);
                self.delta_chunks = self.delta_chunks.saturating_add(1);
                self.stream_chars = self.stream_chars.saturating_add(ch_cnt);
                if self.delta_chunks >= 2
                    && self.active_stream_secs >= 0.05
                    && self.active_stream_chars >= 2
                {
                    let rate = self.active_stream_est_tokens.max(1.0) / self.active_stream_secs;
                    if rate <= 800.0 {
                        self.live_tps = Some(rate);
                    } else if let Some(total) = self
                        .prompt_sent_at
                        .or(self.turn_started_at)
                        .map(|ts| now.saturating_duration_since(ts).as_secs_f32())
                    {
                        if total >= 0.1 {
                            let all_est = self.active_stream_est_tokens.max(1.0);
                            self.live_tps = Some(all_est / total);
                        }
                    }
                }
                if let Some(idx) = self.streaming_msg_idx {
                    if let Some(msg) = self.thread.messages.get_mut(idx) {
                        msg.content.push_str(&delta);
                    }
                }
                false
            }
            BackendEvent::ToolUpdate(upd) => {
                if upd.category != crate::types::ToolCategory::Thought {
                    self.last_delta_at = None;
                }
                self.apply_tool_update(agent, upd);
                false
            }
            BackendEvent::TasksUpdated(steps) => {
                self.tasks = steps;
                false
            }
            BackendEvent::Usage {
                agent: u_agent,
                input,
                output,
                visible_output,
                cumulative,
            } => {
                if u_agent == AgentKind::Gemini {
                    if cumulative {
                        let d_in = input.saturating_sub(self.turn_agy_in);
                        let d_out = output.saturating_sub(self.turn_agy_out);
                        self.turn_agy_in = self.turn_agy_in.max(input);
                        self.turn_agy_out = self.turn_agy_out.max(output);
                        self.quota.agy_session_in = self.quota.agy_session_in.saturating_add(d_in);
                        self.quota.agy_session_out = self.quota.agy_session_out.saturating_add(d_out);
                    } else {
                        self.quota.agy_session_in = self.quota.agy_session_in.saturating_add(input);
                        self.quota.agy_session_out = self.quota.agy_session_out.saturating_add(output);
                    }
                }
                if output > 0 || visible_output > 0 {
                    let gen_secs = self
                        .prompt_sent_at
                        .or(self.turn_started_at)
                        .map(|t| t.elapsed().as_secs_f32())
                        .unwrap_or(0.0);
                    if let Some(tps) = compute_effective_tps(
                        visible_output,
                        output,
                        self.stream_chars,
                        self.active_stream_chars,
                        self.delta_chunks,
                        self.active_stream_secs,
                        gen_secs,
                    ) {
                        self.live_tps = Some(tps);
                        if let Some(idx) = self.streaming_msg_idx {
                            if let Some(msg) = self.thread.messages.get_mut(idx) {
                                msg.tokens_per_sec = Some(tps);
                            }
                        }
                    }
                }
                false
            }
            BackendEvent::RateLimits {
                codex_5h_used,
                codex_5h_reset,
                codex_7d_used,
                codex_7d_reset,
            } => {
                if codex_5h_used.is_some() {
                    self.quota.codex_5h_used = codex_5h_used;
                }
                if codex_5h_reset.is_some() {
                    self.quota.codex_5h_reset = codex_5h_reset;
                }
                if codex_7d_used.is_some() {
                    self.quota.codex_7d_used = codex_7d_used;
                }
                if codex_7d_reset.is_some() {
                    self.quota.codex_7d_reset = codex_7d_reset;
                }
                false
            }
            BackendEvent::Done { final_text } => {
                if let Some(idx) = self.streaming_msg_idx {
                    if let Some(msg) = self.thread.messages.get_mut(idx) {
                        if msg.content.trim().is_empty() && !final_text.trim().is_empty() {
                            msg.content = final_text;
                        }
                        if msg.tokens_per_sec.is_none() {
                            msg.tokens_per_sec = self.live_tps.or_else(|| {
                                if self.delta_chunks >= 2
                                    && self.active_stream_secs >= 0.015
                                    && self.active_stream_chars >= 2
                                {
                                    let rate = self.active_stream_est_tokens.max(1.0)
                                        / self.active_stream_secs;
                                    if rate <= 800.0 {
                                        return Some(rate);
                                    }
                                }
                                let est_tok = estimate_tokens(&msg.content);
                                let gen_secs = self
                                    .prompt_sent_at
                                    .or(self.turn_started_at)
                                    .map(|t| t.elapsed().as_secs_f32())
                                    .unwrap_or(0.0);
                                if est_tok > 0.0 && gen_secs > 0.0 {
                                    Some(est_tok / gen_secs.max(0.05))
                                } else {
                                    None
                                }
                            });
                        }
                        if msg.response_secs.is_none() {
                            msg.response_secs = self.turn_started_at.map(|t| t.elapsed().as_secs_f32());
                        }
                    }
                }
                self.thread.updated_at = Utc::now();
                true
            }
            BackendEvent::RequestPermission(req) => {
                if self.config.notify_on_prompt_overlay {
                    self.maybe_notify_user(&format!("Запрос разрешения: {}", req.title));
                }
                self.active_permission = Some(ActivePermissionOverlay { req, selected: 0 });
                false
            }
            BackendEvent::RequestQuestion(req) => {
                let first_opt_len = req
                    .questions
                    .first()
                    .map(|q| q.options.len())
                    .unwrap_or(0);
                if self.config.notify_on_prompt_overlay {
                    self.maybe_notify_user("Агент задал вопрос");
                }
                self.active_question = Some(ActiveQuestionOverlay {
                    req,
                    current_q: 0,
                    selected_opt: 0,
                    multi_selected: vec![false; first_opt_len],
                    collected: Vec::new(),
                    typing_custom: false,
                    custom_buf: String::new(),
                });
                false
            }
            BackendEvent::Error(err) => {
                if let Some(idx) = self.streaming_msg_idx.take() {
                    if self
                        .thread
                        .messages
                        .get(idx)
                        .is_some_and(|m| m.content.trim().is_empty())
                    {
                        self.thread.messages.remove(idx);
                    }
                }
                if err.to_ascii_lowercase().contains("limit")
                    || err.to_ascii_lowercase().contains("quota")
                    || err.contains("429")
                {
                    if agent == AgentKind::Gemini {
                        self.quota.agy_status = "LIMIT".to_string();
                    }
                }
                self.push_system_message(format!("[{}] Ошибка: {err}", agent.label()));
                true
            }
        }
    }

    fn handle_slash_command(&mut self, cmd: &str) {
        let mut parts = cmd.split_whitespace();
        let name = parts.next().unwrap_or("");
        let arg = parts.next().unwrap_or("");

        match name {
            "/help" => {
                self.push_system_message(
                    "Команды: ! (BASH), /bash, /chats (^H), /find (^F), /export [путь], /fork [название], /diff (^D), /project-config [init|reload], /keys (? / F1), /model (^P / F2), /usage, /img [путь|clear] (^V), /gemini, /gpt, /orch [gemini|gpt], /mode [plan|safe|auto], /send-mode [queue|immediate] (Alt+I), /immediate, /queue, /plan-confirm, /tasks (^G), /settings (F4), /theme [codex|agy|midnight|reload], /new (^N), /clear, /quit (^Q)"
                        .into(),
                );
            }
            "/immediate" | "/steer" => {
                self.set_busy_send_mode(BusySendMode::SendImmediately);
            }
            "/queue" => {
                self.set_busy_send_mode(BusySendMode::Queue);
            }
            "/send-mode" => match arg.to_ascii_lowercase().as_str() {
                "immediate" | "imm" | "now" | "steer" | "сразу" => {
                    self.set_busy_send_mode(BusySendMode::SendImmediately);
                }
                "queue" | "q" | "очередь" => {
                    self.set_busy_send_mode(BusySendMode::Queue);
                }
                "" => self.toggle_busy_send_mode(),
                _ => self.set_notice("Использование: /send-mode [queue|immediate] (или Alt+I)"),
            },
            "/gemini" | "/agy" => {
                self.set_mode(ChatMode::Gemini);
                self.set_notice("Режим: Gemini (agy)");
            }
            "/gpt" | "/codex" => {
                self.set_mode(ChatMode::Gpt);
                self.set_notice("Режим: GPT (codex)");
            }
            "/chats" => self.open_chat_list(),
            "/find" | "/search" => {
                let raw = cmd.strip_prefix(name).map(str::trim).unwrap_or("");
                self.open_search((!raw.is_empty()).then_some(raw));
            }
            "/export" => {
                let raw = cmd.strip_prefix(name).map(str::trim).unwrap_or("");
                match save_thread_export(&self.thread, (!raw.is_empty()).then_some(raw)) {
                    Ok(path) => {
                        let msg = format!("Диалог экспортирован в {}", path.display());
                        self.push_system_message(msg.clone());
                        self.set_notice(msg);
                    }
                    Err(e) => {
                        self.push_system_message(format!("Ошибка экспорта: {e}"));
                    }
                }
            }
            "/fork" => {
                if self.busy_label.is_some() {
                    self.set_notice("Дождитесь завершения или нажмите Esc перед /fork");
                    return;
                }
                self.spawn_save_thread();
                let raw = cmd.strip_prefix(name).map(str::trim).unwrap_or("");
                let forked = fork_thread(&self.thread, (!raw.is_empty()).then_some(raw));
                let title = forked.title.clone();
                self.thread = forked;
                self.tasks.clear();
                self.queued_prompts.clear();
                self.pending_images.clear();
                self.selection = None;
                self.md_cache.clear();
                self.close_search();
                self.scroll_to_bottom();
                self.sync_history_from_thread();
                self.spawn_save_thread();
                self.push_system_message(format!("Создана ветка диалога: {title}"));
                self.set_notice(format!("Ветка создана: {title}"));
            }
            "/diff" => self.open_diff_modal(),
            "/project-config" | "/project" => match arg.to_ascii_lowercase().as_str() {
                "init" => match write_project_config_template(&self.thread.workspace) {
                    Ok(path) => {
                        self.reload_project_config(false);
                        let msg = format!("Конфиг проекта: {}", path.display());
                        self.push_system_message(msg.clone());
                        self.set_notice(msg);
                    }
                    Err(e) => {
                        self.push_system_message(format!("Ошибка создания .duo.toml: {e}"));
                    }
                },
                "reload" => {
                    self.reload_project_config(true);
                    let msg = match &self.active_project_config {
                        Some(p) => format!("Загружен .duo.toml: {}", p.display()),
                        None => "Локальный .duo.toml не найден (используются общие настройки)".into(),
                    };
                    self.push_system_message(msg.clone());
                    self.set_notice(msg);
                }
                "" | "status" => {
                    let msg = match &self.active_project_config {
                        Some(p) => format!(
                            "Активен проектный конфиг: {} (/project-config reload чтобы перечитать)",
                            p.display()
                        ),
                        None => {
                            "Проектный .duo.toml не найден. Введите /project-config init для создания шаблона.".into()
                        }
                    };
                    self.push_system_message(msg);
                }
                _ => {
                    self.set_notice("Использование: /project-config [status|init|reload]");
                }
            },
            "/keys" | "/shortcuts" => self.open_keys_modal(),
            "/settings" | "/config" => self.settings_modal.open_with(&self.base_config),
            "/model" | "/models" => self.open_model_picker(),
            "/new" => self.new_chat(),
            "/clear" => {
                self.thread.messages.clear();
                self.thread.last_synced_agy_idx = 0;
                self.thread.last_synced_codex_idx = 0;
                self.thread.agy_session_id = None;
                self.thread.codex_session_id = None;
                self.tasks.clear();
                self.queued_prompts.clear();
                self.selection = None;
                self.close_search();
                self.scroll_to_bottom();
                self.md_cache.clear();
                self.sync_history_from_thread();
                self.spawn_save_thread();
            }
            "/tasks" => {
                self.tasks_expanded = !self.tasks_expanded;
                if self.tasks.is_empty() {
                    self.set_notice("Активных шагов пока нет");
                } else {
                    self.set_notice(if self.tasks_expanded {
                        "Панель шагов развёрнута"
                    } else {
                        "Панель шагов свёрнута"
                    });
                }
            }
            "/theme" => match arg.to_ascii_lowercase().as_str() {
                "" => {
                    self.theme_picker.open_with(&self.theme);
                }
                "reload" => {
                    self.theme = Theme::load_or_create();
                    self.set_notice(format!("Тема загружена: {}", self.theme.name));
                }
                "codex" => {
                    self.theme = Theme::from_preset(ThemePreset::Codex);
                    let _ = self.theme.save();
                    self.set_notice("Применена тема Codex (сохранена)");
                }
                "agy" => {
                    self.theme = Theme::from_preset(ThemePreset::Agy);
                    let _ = self.theme.save();
                    self.set_notice("Применена тема AGY (сохранена)");
                }
                "midnight" => {
                    self.theme = Theme::from_preset(ThemePreset::Midnight);
                    let _ = self.theme.save();
                    self.set_notice("Применена тема Midnight (сохранена)");
                }
                _ => {
                    self.set_notice("Использование: /theme [codex|agy|midnight|reload]");
                }
            },
            "/plan-confirm" => {
                self.base_config.confirm_orch_plan = !self.base_config.confirm_orch_plan;
                let _ = self.base_config.save();
                self.config.confirm_orch_plan = self.base_config.confirm_orch_plan;
                self.push_system_message(format!(
                    "Подтверждение плана оркестратора: {}",
                    if self.config.confirm_orch_plan { "ВКЛ" } else { "ВЫКЛ" }
                ));
            }
            "/orch" => {
                self.set_mode(ChatMode::Orch);
                match arg.to_ascii_lowercase().as_str() {
                    "gpt" | "codex" => self.orch_dir = OrchDirection::GptToGemini,
                    "gemini" | "agy" => self.orch_dir = OrchDirection::GeminiToGpt,
                    _ => {}
                }
                self.set_notice(format!("Режим: Orch ({})", self.orch_dir.label()));
            }
            "/mode" => match arg.to_ascii_lowercase().as_str() {
                "plan" => self.safety = SafetyMode::Plan,
                "safe" => self.safety = SafetyMode::Safe,
                "auto" => self.safety = SafetyMode::Auto,
                _ => self.safety = self.safety.next(),
            },
            "/usage" | "/limits" => {
                self.spawn_quota_refresh();
                self.spawn_agy_usage_fetch();
                self.usage_modal.scroll = 0;
                self.usage_modal.open = true;
            }
            "/bash" | "/sh" => {
                let raw_arg = cmd.strip_prefix(name).map(str::trim).unwrap_or("");
                if raw_arg.is_empty() {
                    let next = !self.bash_mode;
                    self.set_bash_mode(next);
                    self.set_notice(if self.bash_mode {
                        "Режим BASH (!) — Enter выполнить, Esc / Backspace выйти"
                    } else {
                        "Выход из режима BASH"
                    });
                } else {
                    self.start_bash_command(raw_arg.to_string());
                }
            }
            "/img" | "/image" => {
                let raw_arg = cmd
                    .strip_prefix(name)
                    .map(str::trim)
                    .unwrap_or("");
                if raw_arg.eq_ignore_ascii_case("clear") {
                    self.pending_images.clear();
                    self.set_notice("Вложения очищены");
                } else if raw_arg.is_empty() {
                    self.paste_from_clipboard();
                } else {
                    self.attach_image_path(raw_arg);
                }
            }
            "/quit" | "/exit" => self.should_quit = true,
            _ => {
                self.push_system_message(format!("Неизвестная команда: {name}. Введите /help"));
            }
        }
    }

    fn start_bash_command(&mut self, command: String) {
        if self.busy_label.is_some() {
            self.set_notice("Дождитесь завершения или нажмите Esc");
            return;
        }

        let trimmed = command.trim();
        let is_simple_cd = !trimmed.contains("&&")
            && !trimmed.contains(';')
            && !trimmed.contains('|')
            && (trimmed == "cd" || trimmed.starts_with("cd ") || trimmed.starts_with("cd\t"));
        if is_simple_cd {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                self.busy_label = Some("$ cd...".into());
                self.reset_turn_timing();
                let cmd_clone = command.clone();
                let ws = self.thread.workspace.clone();
                let prev = self.prev_workspace.clone();
                let tx = self.tx.clone();
                handle.spawn(async move {
                    let res = tokio::task::spawn_blocking(move || {
                        parse_plain_cd(&cmd_clone, &ws, prev.as_deref())
                    })
                    .await
                    .ok()
                    .flatten();
                    let _ = tx.send(AppEvent::BashCdResult {
                        command,
                        result: res,
                    });
                });
                return;
            }
        }

        self.launch_bash_process(command);
    }

    fn apply_bash_cd_result(&mut self, command: String, cd_res: Result<String, String>) {
        match cd_res {
            Ok(new_ws) => {
                if new_ws != self.thread.workspace {
                    self.prev_workspace = Some(self.thread.workspace.clone());
                }
                self.thread.workspace = new_ws.clone();
                self.reload_project_config(true);
                self.skills = discover_local_skills(&self.thread.workspace);
                self.thread.messages.push(ChatMessage::basic(
                    MessageRole::Bash {
                        command,
                        exit_code: Some(0),
                    },
                    format!("Рабочая папка: {new_ws}"),
                ));
            }
            Err(err) => {
                self.thread.messages.push(ChatMessage::basic(
                    MessageRole::Bash {
                        command,
                        exit_code: Some(1),
                    },
                    err,
                ));
            }
        }
        self.thread.updated_at = Utc::now();
        self.scroll_to_bottom();
        self.spawn_save_thread();
    }

    fn launch_bash_process(&mut self, command: String) {
        if self.thread.messages.is_empty() || self.thread.title == "Новый чат" {
            self.thread.title = truncate_chars(&format!("! {command}"), 42);
        }

        self.thread.messages.push(ChatMessage::basic(
            MessageRole::Bash {
                command: command.clone(),
                exit_code: None,
            },
            String::new(),
        ));
        self.streaming_msg_idx = Some(self.thread.messages.len() - 1);
        self.busy_label = Some(format!("$ {}", truncate_chars(&command, 42)));
        self.reset_turn_timing();
        self.scroll_to_bottom();

        self.active_turn_id = self.active_turn_id.wrapping_add(1);
        let turn_id = self.active_turn_id;
        self.active_agent = None;
        self.steer_tx = None;

        let (cancel_tx, cancel_rx) = watch::channel(false);
        self.cancel_tx = Some(cancel_tx);

        let (btx, mut brx) = mpsc::unbounded_channel::<BashEvent>();
        let ws = self.thread.workspace.clone();
        let shell = self.config.bash_shell.clone();
        tokio::spawn(run_bash_command(command, ws, shell, btx, cancel_rx));

        let app_tx = self.tx.clone();
        tokio::spawn(async move {
            while let Some(ev) = brx.recv().await {
                let _ = app_tx.send(AppEvent::Bash(turn_id, ev));
            }
        });
    }

    fn spawn_quota_refresh(&self) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let prev = self.quota.clone();
        let tx = self.tx.clone();
        handle.spawn(async move {
            if let Ok(q) = tokio::task::spawn_blocking(move || load_all_quotas(&prev)).await {
                let _ = tx.send(AppEvent::QuotasLoaded(q));
            }
        });
    }

    fn spawn_save_thread(&self) {
        if is_empty_thread(&self.thread) {
            return;
        }
        let thread = self.thread.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let _ = tokio::task::spawn_blocking(move || save_thread(&thread)).await;
            });
        } else {
            let _ = save_thread(&thread);
        }
    }

    fn spawn_agy_usage_fetch(&self) {
        let agy_bin = self.config.agy_bin.clone();
        let tx = self.tx.clone();
        tokio::spawn(async move {
            if let Some(snap) = fetch_agy_usage(&agy_bin).await {
                let _ = tx.send(AppEvent::AgyUsageLoaded(snap));
            }
        });
    }

    fn reset_turn_timing(&mut self) {
        self.turn_started_at = Some(Instant::now());
        self.prompt_sent_at = None;
        self.last_delta_at = None;
        self.active_stream_secs = 0.0;
        self.active_stream_chars = 0;
        self.active_stream_est_tokens = 0.0;
        self.delta_chunks = 0;
        self.stream_chars = 0;
        self.live_tps = None;
        self.turn_agy_in = 0;
        self.turn_agy_out = 0;
    }

    fn clear_turn_timing(&mut self) {
        self.turn_started_at = None;
        self.prompt_sent_at = None;
        self.last_delta_at = None;
        self.active_stream_secs = 0.0;
        self.active_stream_chars = 0;
        self.active_stream_est_tokens = 0.0;
        self.delta_chunks = 0;
        self.stream_chars = 0;
        self.live_tps = None;
        self.turn_agy_in = 0;
        self.turn_agy_out = 0;
    }

    fn cancel_active(&mut self) {
        self.active_turn_id = self.active_turn_id.wrapping_add(1);
        self.steer_tx = None;
        self.active_agent = None;
        if let Some(tx) = self.cancel_tx.take() {
            let _ = tx.send(true);
        }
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
        self.busy_label = None;
        self.streaming_msg_idx = None;
        self.clear_turn_timing();
    }

    fn handle_plan_confirm_key(&mut self, key: KeyEvent) {
        let is_press = key.kind == KeyEventKind::Press;
        let Some(mut pv) = self.active_plan_confirm.take() else {
            return;
        };
        if pv.typing_revision {
            match key.code {
                KeyCode::Esc if is_press => {
                    pv.typing_revision = false;
                    self.active_plan_confirm = Some(pv);
                }
                KeyCode::Backspace => {
                    pv.revision_buf.pop();
                    self.active_plan_confirm = Some(pv);
                }
                KeyCode::Enter if is_press => {
                    let note = pv.revision_buf.trim().to_string();
                    if note.is_empty() {
                        pv.typing_revision = false;
                        self.active_plan_confirm = Some(pv);
                    } else {
                        self.push_system_message(format!("Правка плана: {note}"));
                        let _ = pv.responder.send(PlanDecision::Revise(note));
                        self.busy_label = Some("Оркестратор обновляет план...".into());
                    }
                }
                KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    pv.revision_buf.push(c);
                    self.active_plan_confirm = Some(pv);
                }
                _ => {
                    self.active_plan_confirm = Some(pv);
                }
            }
            return;
        }

        match key.code {
            KeyCode::Up => {
                pv.selected = pv.selected.saturating_sub(1);
                self.active_plan_confirm = Some(pv);
            }
            KeyCode::Down => {
                pv.selected = (pv.selected + 1).min(2);
                self.active_plan_confirm = Some(pv);
            }
            KeyCode::Esc if is_press => {
                let _ = pv.responder.send(PlanDecision::Cancel);
                self.busy_label = None;
                self.set_notice("План отменён");
            }
            KeyCode::Enter if is_press => match pv.selected {
                0 => {
                    let _ = pv.responder.send(PlanDecision::Approve);
                    self.busy_label = Some("Запускаю исполнителя...".into());
                }
                1 => {
                    pv.typing_revision = true;
                    pv.revision_buf.clear();
                    self.active_plan_confirm = Some(pv);
                }
                _ => {
                    let _ = pv.responder.send(PlanDecision::Cancel);
                    self.busy_label = None;
                    self.set_notice("План отменён");
                }
            },
            KeyCode::Char(c) if is_press => {
                let lc = c.to_lowercase().next().unwrap_or(c);
                match lc {
                    '1' | 'y' | 'д' => {
                        let _ = pv.responder.send(PlanDecision::Approve);
                        self.busy_label = Some("Запускаю исполнителя...".into());
                    }
                    '2' => {
                        pv.typing_revision = true;
                        pv.revision_buf.clear();
                        self.active_plan_confirm = Some(pv);
                    }
                    '3' | 'n' | 'н' => {
                        let _ = pv.responder.send(PlanDecision::Cancel);
                        self.busy_label = None;
                        self.set_notice("План отменён");
                    }
                    _ => {
                        self.active_plan_confirm = Some(pv);
                    }
                }
            }
            _ => {
                self.active_plan_confirm = Some(pv);
            }
        }
    }

    fn copy_text_to_clipboard(&mut self, text: String, notice: &str) {
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                write_clipboard_text(&text).await;
            });
        }
        self.set_notice(notice);
    }

    fn copy_last_reply_to_clipboard(&mut self) {
        let Some(text) = self
            .thread
            .messages
            .iter()
            .rev()
            .find(|m| matches!(m.role, MessageRole::Assistant(_)) && !m.content.trim().is_empty())
            .map(|m| m.content.clone())
        else {
            self.set_notice("Нет ответа для копирования");
            return;
        };

        self.copy_text_to_clipboard(text, "Ответ скопирован");
    }

    fn maybe_dispatch_queued_prompt(&mut self) {
        if self.busy_label.is_some()
            || self.active_permission.is_some()
            || self.active_question.is_some()
            || self.active_plan_confirm.is_some()
        {
            return;
        }
        let Some(next) = self.queued_prompts.pop_front() else {
            return;
        };
        if next.bash {
            self.start_bash_command(next.text);
        } else {
            self.dispatch_user_prompt(next.text, next.images);
        }
    }

    fn pop_queued_to_input(&mut self) -> bool {
        let is_empty = self.input_lines.len() == 1 && self.input_lines[0].is_empty();
        if !is_empty {
            return false;
        }
        let Some(q) = self.queued_prompts.pop_back() else {
            return false;
        };
        if q.bash {
            self.set_bash_mode(true);
        }
        let lines: Vec<String> = q.text.split('\n').map(str::to_string).collect();
        self.input_lines = if lines.is_empty() {
            vec![String::new()]
        } else {
            lines
        };
        self.cursor_row = self.input_lines.len().saturating_sub(1);
        self.cursor_col = self.input_lines[self.cursor_row].chars().count();
        for img in q.images {
            if !self.pending_images.contains(&img) {
                self.pending_images.push(img);
            }
        }
        true
    }

    fn apply_tool_update(&mut self, agent: AgentKind, upd: ToolCallUpdate) {
        let prefix = match agent {
            AgentKind::Gemini => "agy: ",
            AgentKind::Gpt => "codex: ",
        };
        let has_prefix = upd.summary.starts_with("agy: ")
            || upd.summary.starts_with("agy $ ")
            || upd.summary.starts_with("agy ! ")
            || upd.summary.starts_with("codex: ")
            || upd.summary.starts_with("codex $ ")
            || upd.summary.starts_with("codex ! ");
        let display_text = if has_prefix {
            upd.summary
        } else {
            format!("{prefix}{}", upd.summary)
        };

        // Scope tool updates strictly to the active turn so prior-turn items/thoughts
        // (e.g., identical call_id "agy-thought" or empty IDs) are never mutated.
        let mut existing_idx = None;
        if !upd.call_id.is_empty() {
            for i in (0..self.thread.messages.len()).rev() {
                let m = &self.thread.messages[i];
                match m.role {
                    MessageRole::User
                    | MessageRole::OrchStep { .. }
                    | MessageRole::Bash { .. } => break,
                    MessageRole::Assistant(_) if self.streaming_msg_idx != Some(i) => break,
                    MessageRole::Tool(_)
                        if m.tool_call_id.as_deref() == Some(upd.call_id.as_str()) =>
                    {
                        existing_idx = Some(i);
                        break;
                    }
                    _ => {}
                }
            }
        }

        if let Some(idx) = existing_idx {
            if let Some(msg) = self.thread.messages.get_mut(idx) {
                msg.content = display_text;
                msg.tool_status = Some(upd.status);
                msg.tool_category = Some(upd.category);
                if upd.target.is_some() {
                    msg.tool_target = upd.target;
                }
                if upd.diff.is_some() {
                    msg.tool_diff = upd.diff;
                }
            }
        } else {
            let mut msg = ChatMessage::basic(MessageRole::Tool(agent), display_text);
            msg.tool_call_id = if upd.call_id.is_empty() {
                None
            } else {
                Some(upd.call_id)
            };
            msg.tool_status = Some(upd.status);
            msg.tool_category = Some(upd.category);
            msg.tool_target = upd.target;
            msg.tool_diff = upd.diff;
            if let Some(idx) = self.streaming_msg_idx {
                if idx <= self.thread.messages.len() {
                    self.thread.messages.insert(idx, msg);
                    self.streaming_msg_idx = Some(idx + 1);
                    self.thread.updated_at = Utc::now();
                    return;
                }
            }
            self.thread.messages.push(msg);
        }
        self.thread.updated_at = Utc::now();
    }

    fn handle_theme_picker_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        if self.theme_picker.editing_hex {
            match key.code {
                KeyCode::Esc => {
                    self.theme_picker.editing_hex = false;
                    self.theme_picker.hex_buf.clear();
                }
                KeyCode::Enter => {
                    if self.theme_picker.apply_hex(&mut self.theme) {
                        self.set_notice("Цвет применён (Enter ещё раз — сохранить)");
                    } else {
                        self.set_notice("Неверный HEX (пример: #7aa2f7)");
                    }
                }
                KeyCode::Backspace => {
                    self.theme_picker.hex_buf.pop();
                }
                KeyCode::Char(ch)
                    if (ch == '#' || ch.is_ascii_hexdigit())
                        && self.theme_picker.hex_buf.len() < 7 =>
                {
                    self.theme_picker.hex_buf.push(ch);
                }
                _ => {}
            }
            return;
        }

        match key.code {
            KeyCode::Esc => {
                if let Some(orig) = self.theme_picker.original.take() {
                    self.theme = orig;
                    self.theme.rebuild_cache();
                }
                self.theme_picker.open = false;
                self.set_notice("Изменения темы отменены");
            }
            KeyCode::Enter => {
                if self.theme_picker.active_tab == ThemePickerTab::Presets {
                    self.theme_picker.cycle_selected(&mut self.theme, true);
                }
                match self.theme.save() {
                    Ok(()) => {
                        self.theme_picker.open = false;
                        self.theme_picker.original = None;
                        self.set_notice(format!(
                            "Тема «{}» сохранена в {}",
                            self.theme.name,
                            Theme::config_path().display()
                        ));
                    }
                    Err(e) => {
                        self.set_notice(format!("Ошибка сохранения темы: {e}"));
                    }
                }
            }
            KeyCode::Tab => {
                let next = self.theme_picker.active_tab.next();
                self.theme_picker.set_tab(next);
            }
            KeyCode::BackTab => {
                let prev = self.theme_picker.active_tab.prev();
                self.theme_picker.set_tab(prev);
            }
            KeyCode::Char('1') => self.theme_picker.set_tab(ThemePickerTab::Presets),
            KeyCode::Char('2') => self.theme_picker.set_tab(ThemePickerTab::Colors),
            KeyCode::Char('3') => self.theme_picker.set_tab(ThemePickerTab::Markdown),
            KeyCode::Char('4') => self.theme_picker.set_tab(ThemePickerTab::Layout),
            KeyCode::Up | KeyCode::Char('k') => {
                self.theme_picker.move_up();
                if self.theme_picker.active_tab == ThemePickerTab::Presets {
                    self.theme_picker.cycle_selected(&mut self.theme, true);
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.theme_picker.move_down();
                if self.theme_picker.active_tab == ThemePickerTab::Presets {
                    self.theme_picker.cycle_selected(&mut self.theme, true);
                }
            }
            KeyCode::Right | KeyCode::Char('l') | KeyCode::Char(' ') => {
                self.theme_picker.cycle_selected(&mut self.theme, true);
            }
            KeyCode::Left | KeyCode::Char('h') => {
                self.theme_picker.cycle_selected(&mut self.theme, false);
            }
            KeyCode::Char('#') | KeyCode::Char('e')
                if self.theme_picker.active_tab == ThemePickerTab::Colors =>
            {
                self.theme_picker.editing_hex = true;
                self.theme_picker.hex_buf = self
                    .theme_picker
                    .current_color_value(&self.theme)
                    .unwrap_or("#")
                    .to_string();
            }
            KeyCode::Char('r') => {
                self.theme = Theme::from_preset(ThemePreset::Midnight);
                self.set_notice("Сброс к пресету Midnight");
            }
            _ => {}
        }
    }

    fn handle_settings_modal_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        if self.settings_modal.editing_text {
            match key.code {
                KeyCode::Esc => {
                    self.settings_modal.editing_text = false;
                    self.settings_modal.text_buf.clear();
                }
                KeyCode::Enter => {
                    if self.settings_modal.apply_text_edit(&mut self.base_config) {
                        self.reload_project_config(false);
                        self.set_notice("Значение применено (Enter — сохранить)");
                    } else {
                        self.set_notice("Значение не может быть пустым");
                    }
                }
                KeyCode::Backspace => {
                    self.settings_modal.text_buf.pop();
                }
                KeyCode::Char(ch)
                    if !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !key.modifiers.contains(KeyModifiers::ALT) =>
                {
                    self.settings_modal.text_buf.push(ch);
                }
                _ => {}
            }
            return;
        }

        match key.code {
            KeyCode::Esc => {
                if let Some(orig) = self.settings_modal.original.take() {
                    self.base_config = orig;
                    self.reload_project_config(false);
                }
                self.settings_modal.open = false;
                self.set_notice("Изменения настроек отменены");
            }
            KeyCode::Enter => {
                match self.settings_modal.selected_action() {
                    Some(SettingsAction::OpenModelPicker) => {
                        let _ = self.base_config.save();
                        self.reload_project_config(false);
                        self.settings_modal.open = false;
                        self.settings_modal.original = None;
                        self.open_model_picker();
                        return;
                    }
                    Some(SettingsAction::OpenThemePicker) => {
                        let _ = self.base_config.save();
                        self.reload_project_config(false);
                        self.settings_modal.open = false;
                        self.settings_modal.original = None;
                        self.theme_picker.open_with(&self.theme);
                        return;
                    }
                    Some(SettingsAction::EditText) => {
                        self.settings_modal.start_text_edit(&self.base_config);
                        return;
                    }
                    None => {}
                }
                self.reload_project_config(false);
                self.show_tool_details = self.config.default_show_tool_details;
                self.tasks_expanded = self.config.tasks_behavior == TasksPanelBehavior::Expanded;
                if self.config.tasks_behavior == TasksPanelBehavior::AutoHideAfterTurn
                    && self.busy_label.is_none()
                {
                    self.tasks.clear();
                }
                match self.base_config.save() {
                    Ok(()) => {
                        self.settings_modal.open = false;
                        self.settings_modal.original = None;
                        self.set_notice(format!(
                            "Настройки сохранены в {}",
                            AppConfig::config_path().display()
                        ));
                    }
                    Err(e) => {
                        self.set_notice(format!("Ошибка сохранения настроек: {e}"));
                    }
                }
            }
            KeyCode::Tab => {
                let next = self.settings_modal.active_tab.next();
                self.settings_modal.set_tab(next);
            }
            KeyCode::BackTab => {
                let prev = self.settings_modal.active_tab.prev();
                self.settings_modal.set_tab(prev);
            }
            KeyCode::Char('1') => self.settings_modal.set_tab(SettingsTab::Startup),
            KeyCode::Char('2') => self.settings_modal.set_tab(SettingsTab::Orchestrator),
            KeyCode::Char('3') => self.settings_modal.set_tab(SettingsTab::Interface),
            KeyCode::Char('4') => self.settings_modal.set_tab(SettingsTab::System),
            KeyCode::Up | KeyCode::Char('k') => self.settings_modal.move_up(),
            KeyCode::Down | KeyCode::Char('j') => self.settings_modal.move_down(),
            KeyCode::Right | KeyCode::Char('l') | KeyCode::Char(' ') => {
                self.settings_modal.cycle_selected(&mut self.base_config, true);
                self.reload_project_config(false);
            }
            KeyCode::Left | KeyCode::Char('h') => {
                self.settings_modal.cycle_selected(&mut self.base_config, false);
                self.reload_project_config(false);
            }
            KeyCode::Char('e') => {
                self.settings_modal.start_text_edit(&self.base_config);
            }
            KeyCode::Char('r') => {
                self.base_config = AppConfig::default();
                self.reload_project_config(false);
                self.set_notice("Настройки сброшены к значениям по умолчанию");
            }
            _ => {}
        }
    }

    fn reload_project_config(&mut self, apply_runtime_defaults: bool) {
        match find_project_config(&self.thread.workspace) {
            Some((path, proj)) => {
                self.config = self.base_config.with_project_overrides(&proj);
                self.active_project_config = Some(path);
                if apply_runtime_defaults {
                    if let Some(safety) = proj.default_safety_mode {
                        self.safety = safety;
                    }
                    if let Some(dir) = proj.default_orch_direction {
                        self.orch_dir = dir;
                    }
                    if let Some(mode) = proj.default_mode {
                        if self.explicit_mode.is_none() {
                            self.mode = mode;
                        }
                    }
                }
            }
            None => {
                self.config = self.base_config.clone();
                self.active_project_config = None;
            }
        }
    }

    fn trigger_named_action(&mut self, action: &str) -> bool {
        match action {
            "search" => self.open_search(None),
            "diff" => self.open_diff_modal(),
            "chats" => self.open_chat_list(),
            "models" => self.open_model_picker(),
            "settings" => self.settings_modal.open_with(&self.base_config),
            "tasks" => {
                self.tasks_expanded = !self.tasks_expanded;
                self.set_notice(if self.tasks_expanded {
                    "Панель шагов развёрнута"
                } else {
                    "Панель шагов свёрнута"
                });
            }
            "tools" => {
                self.show_tool_details = !self.show_tool_details;
                self.set_notice(if self.show_tool_details {
                    "Показаны все шаги инструментов"
                } else {
                    "Шаги инструментов свёрнуты"
                });
            }
            "new_chat" => self.new_chat(),
            "keys" => self.open_keys_modal(),
            _ => return false,
        }
        true
    }

    fn open_search(&mut self, initial_query: Option<&str>) {
        self.search_active = true;
        if let Some(q) = initial_query {
            let trimmed = q.trim();
            if !trimmed.is_empty() {
                self.search_query = trimmed.to_string();
                self.search_typing = false;
                self.search_current = 0;
                self.search_pending_jump = true;
                return;
            }
        }
        self.search_typing = true;
        self.search_pending_jump = !self.search_query.is_empty();
    }

    fn close_search(&mut self) {
        self.search_active = false;
        self.search_typing = false;
        self.search_query.clear();
        self.search_matches.clear();
        self.search_current = 0;
        self.search_pending_jump = false;
    }

    fn jump_to_current_search_match(&mut self) {
        let Some(&match_line) = self.search_matches.get(self.search_current) else {
            return;
        };
        let half = (self.feed_rect.height as usize) / 2;
        let target = match_line.saturating_sub(half).min(self.max_scroll);
        self.scroll_anim_target = None;
        self.scroll_anim_pos = None;
        self.scroll_anchor_top = if target >= self.max_scroll {
            None
        } else {
            Some(target)
        };
    }

    fn search_next(&mut self) {
        if self.search_matches.is_empty() {
            if !self.search_query.is_empty() {
                self.set_notice("Совпадений не найдено");
            }
            return;
        }
        self.search_current = (self.search_current + 1) % self.search_matches.len();
        self.jump_to_current_search_match();
    }

    fn search_prev(&mut self) {
        if self.search_matches.is_empty() {
            if !self.search_query.is_empty() {
                self.set_notice("Совпадений не найдено");
            }
            return;
        }
        self.search_current = if self.search_current == 0 {
            self.search_matches.len() - 1
        } else {
            self.search_current - 1
        };
        self.jump_to_current_search_match();
    }

    fn handle_search_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        let is_press = key.kind == KeyEventKind::Press;
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            if let KeyCode::Char(c) = key.code {
                let lc = c.to_lowercase().next().unwrap_or(c);
                match lc {
                    'n' | 'т' => {
                        self.search_next();
                        return;
                    }
                    'p' | 'з' => {
                        self.search_prev();
                        return;
                    }
                    'w' | 'ц' => {
                        self.search_query.clear();
                        self.search_matches.clear();
                        self.search_current = 0;
                        return;
                    }
                    _ => {}
                }
            }
        }
        match key.code {
            KeyCode::Esc if is_press => self.close_search(),
            KeyCode::Enter if is_press => {
                self.search_typing = false;
                if self.search_matches.is_empty() {
                    self.search_pending_jump = !self.search_query.is_empty();
                } else {
                    self.jump_to_current_search_match();
                }
            }
            KeyCode::Down => self.search_next(),
            KeyCode::Up => self.search_prev(),
            KeyCode::F(3) if is_press => {
                if key.modifiers.contains(KeyModifiers::SHIFT) {
                    self.search_prev();
                } else {
                    self.search_next();
                }
            }
            KeyCode::Backspace => {
                self.search_query.pop();
                self.search_current = 0;
                self.search_pending_jump = !self.search_query.is_empty();
            }
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                self.search_query.push(c);
                self.search_current = 0;
                self.search_pending_jump = true;
            }
            _ => {}
        }
    }

    fn open_diff_modal(&mut self) {
        let mut entries = Vec::new();
        for m in &self.thread.messages {
            if let Some(ref d) = m.tool_diff {
                if !d.trim().is_empty() {
                    let title = m
                        .tool_target
                        .clone()
                        .filter(|t| !t.trim().is_empty())
                        .unwrap_or_else(|| m.content.clone());
                    entries.push(DiffEntry {
                        title,
                        diff: d.clone(),
                    });
                }
            }
        }
        if entries.is_empty() {
            for args in [&["diff"][..], &["diff", "--cached"][..]] {
                if let Ok(out) = StdCommand::new("git")
                    .arg("-C")
                    .arg(&self.thread.workspace)
                    .args(args)
                    .output()
                {
                    if out.status.success() {
                        let raw = String::from_utf8_lossy(&out.stdout).to_string();
                        if !raw.trim().is_empty() {
                            entries.extend(Self::split_git_diff_entries(&raw));
                            break;
                        }
                    }
                }
            }
        }
        self.diff_modal.open_with(entries);
    }

    fn split_git_diff_entries(raw: &str) -> Vec<DiffEntry> {
        let mut entries = Vec::new();
        let mut cur_title = "git diff".to_string();
        let mut cur_lines: Vec<&str> = Vec::new();
        for line in raw.lines() {
            if line.starts_with("diff --git ") {
                if !cur_lines.is_empty() {
                    entries.push(DiffEntry {
                        title: cur_title.clone(),
                        diff: cur_lines.join("\n"),
                    });
                    cur_lines.clear();
                }
                cur_title = line
                    .split_whitespace()
                    .nth(3)
                    .map(|s| s.strip_prefix("b/").unwrap_or(s).to_string())
                    .unwrap_or_else(|| "git diff".to_string());
            }
            cur_lines.push(line);
        }
        if !cur_lines.is_empty() {
            entries.push(DiffEntry {
                title: cur_title,
                diff: cur_lines.join("\n"),
            });
        }
        entries
    }

    fn handle_diff_modal_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        let is_press = key.kind == KeyEventKind::Press;
        match key.code {
            KeyCode::Esc | KeyCode::Char('q' | 'й') if is_press => self.diff_modal.open = false,
            KeyCode::Left | KeyCode::BackTab if is_press => self.diff_modal.prev_entry(),
            KeyCode::Right | KeyCode::Tab if is_press => self.diff_modal.next_entry(),
            KeyCode::Up | KeyCode::Char('k' | 'л') => {
                self.diff_modal.scroll = self.diff_modal.scroll.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j' | 'о') => {
                self.diff_modal.scroll = self.diff_modal.scroll.saturating_add(1);
            }
            KeyCode::PageUp => {
                self.diff_modal.scroll = self.diff_modal.scroll.saturating_sub(10);
            }
            KeyCode::PageDown => {
                self.diff_modal.scroll = self.diff_modal.scroll.saturating_add(10);
            }
            KeyCode::Home => {
                self.diff_modal.scroll = 0;
            }
            _ => {}
        }
    }

    fn open_keys_modal(&mut self) {
        self.keys_modal.open_with(&self.base_config);
    }

    fn handle_keys_modal_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        let is_press = key.kind == KeyEventKind::Press;
        match key.code {
            KeyCode::Esc if is_press => {
                if let Some(p) = self.keys_modal.original_profile.take() {
                    self.base_config.keymap_profile = p;
                }
                if let Some(c) = self.keys_modal.original_custom.take() {
                    self.base_config.custom_keybinds = c;
                }
                self.reload_project_config(false);
                self.keys_modal.open = false;
            }
            KeyCode::Enter if is_press => {
                let save_custom = self.keys_modal.active_tab == KeysTab::Customize;
                self.keys_modal.open = false;
                self.keys_modal.original_profile = None;
                self.keys_modal.original_custom = None;
                if save_custom {
                    self.reload_project_config(false);
                    match self.base_config.save() {
                        Ok(()) => self.set_notice("Профиль и хоткеи сохранены"),
                        Err(e) => self.set_notice(format!("Ошибка сохранения хоткеев: {e}")),
                    }
                }
            }
            KeyCode::Tab if is_press => {
                let next = self.keys_modal.active_tab.next();
                self.keys_modal.set_tab(next);
            }
            KeyCode::BackTab if is_press => {
                let prev = self.keys_modal.active_tab.prev();
                self.keys_modal.set_tab(prev);
            }
            KeyCode::Char('1') if is_press => self.keys_modal.set_tab(KeysTab::Shortcuts),
            KeyCode::Char('2') if is_press => self.keys_modal.set_tab(KeysTab::Commands),
            KeyCode::Char('3') if is_press => self.keys_modal.set_tab(KeysTab::Customize),
            KeyCode::Up | KeyCode::Char('k' | 'л') => self.keys_modal.move_up(),
            KeyCode::Down | KeyCode::Char('j' | 'о') => self.keys_modal.move_down(),
            KeyCode::PageUp => {
                if self.keys_modal.active_tab != KeysTab::Customize {
                    self.keys_modal.scroll = self.keys_modal.scroll.saturating_sub(8);
                }
            }
            KeyCode::PageDown => {
                if self.keys_modal.active_tab != KeysTab::Customize {
                    self.keys_modal.scroll = self.keys_modal.scroll.saturating_add(8);
                }
            }
            KeyCode::Left => {
                if self.keys_modal.active_tab == KeysTab::Customize {
                    self.keys_modal.cycle_selected(&mut self.base_config, false);
                    self.reload_project_config(false);
                }
            }
            KeyCode::Right | KeyCode::Char(' ') => {
                if self.keys_modal.active_tab == KeysTab::Customize {
                    self.keys_modal.cycle_selected(&mut self.base_config, true);
                    self.reload_project_config(false);
                }
            }
            KeyCode::Char('r' | 'к') if is_press => {
                if self.keys_modal.active_tab == KeysTab::Customize {
                    self.base_config.keymap_profile = KeymapProfile::Standard;
                    self.base_config.custom_keybinds.clear();
                    self.reload_project_config(false);
                    self.set_notice("Хоткеи сброшены к профилю Standard");
                }
            }
            KeyCode::Char('q' | 'й') if is_press => {
                if self.keys_modal.active_tab != KeysTab::Customize {
                    if let Some(p) = self.keys_modal.original_profile.take() {
                        self.base_config.keymap_profile = p;
                    }
                    if let Some(c) = self.keys_modal.original_custom.take() {
                        self.base_config.custom_keybinds = c;
                    }
                    self.reload_project_config(false);
                    self.keys_modal.open = false;
                }
            }
            _ => {}
        }
    }

    fn handle_permission_key(&mut self, key: KeyEvent) {
        let is_press = key.kind == KeyEventKind::Press;
        let Some(mut overlay) = self.active_permission.take() else {
            return;
        };
        let len = overlay.req.options.len();
        if len == 0 {
            let _ = overlay.req.responder.send(None);
            return;
        }
        match key.code {
            KeyCode::Up => {
                overlay.selected = overlay.selected.saturating_sub(1);
                self.active_permission = Some(overlay);
            }
            KeyCode::Down => {
                overlay.selected = (overlay.selected + 1).min(len - 1);
                self.active_permission = Some(overlay);
            }
            KeyCode::Enter if is_press => {
                let choice = overlay.req.options.get(overlay.selected).map(|o| o.id.clone());
                let _ = overlay.req.responder.send(choice);
            }
            KeyCode::Esc if is_press => {
                let _ = overlay.req.responder.send(None);
            }
            KeyCode::Char(c) if is_press => {
                let lc = c.to_lowercase().next().unwrap_or(c);
                if let Some(d) = lc.to_digit(10) {
                    let idx = (d as usize).saturating_sub(1);
                    if let Some(opt) = overlay.req.options.get(idx) {
                        let _ = overlay.req.responder.send(Some(opt.id.clone()));
                        return;
                    }
                }
                if matches!(lc, 'y' | 'д') {
                    let allow = overlay
                        .req
                        .options
                        .iter()
                        .find(|o| o.is_allow)
                        .map(|o| o.id.clone());
                    let _ = overlay.req.responder.send(allow);
                } else if matches!(lc, 'n' | 'н') {
                    let deny = overlay
                        .req
                        .options
                        .iter()
                        .find(|o| !o.is_allow)
                        .map(|o| o.id.clone());
                    let _ = overlay.req.responder.send(deny);
                } else {
                    self.active_permission = Some(overlay);
                }
            }
            _ => {
                self.active_permission = Some(overlay);
            }
        }
    }

    fn handle_question_key(&mut self, key: KeyEvent) {
        let is_press = key.kind == KeyEventKind::Press;
        let Some(mut qv) = self.active_question.take() else {
            return;
        };
        let Some(cur_item) = qv.req.questions.get(qv.current_q).cloned() else {
            if let Some(resp) = qv.req.responder {
                let _ = resp.send(None);
            }
            return;
        };

        if qv.typing_custom {
            match key.code {
                KeyCode::Esc if is_press => {
                    qv.typing_custom = false;
                    self.active_question = Some(qv);
                }
                KeyCode::Backspace => {
                    qv.custom_buf.pop();
                    self.active_question = Some(qv);
                }
                KeyCode::Enter if is_press => {
                    let ans = qv.custom_buf.trim().to_string();
                    if ans.is_empty() {
                        qv.typing_custom = false;
                        self.active_question = Some(qv);
                    } else {
                        self.advance_question(qv, vec![ans]);
                    }
                }
                KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    qv.custom_buf.push(c);
                    self.active_question = Some(qv);
                }
                _ => {
                    self.active_question = Some(qv);
                }
            }
            return;
        }

        let max_opt = cur_item.options.len(); // index `max_opt` = "Свой ответ..."
        match key.code {
            KeyCode::Esc if is_press => {
                if let Some(resp) = qv.req.responder {
                    let _ = resp.send(None);
                } else {
                    self.set_notice("Ответ на вопрос отменён");
                }
            }
            KeyCode::Up => {
                qv.selected_opt = qv.selected_opt.saturating_sub(1);
                self.active_question = Some(qv);
            }
            KeyCode::Down => {
                qv.selected_opt = (qv.selected_opt + 1).min(max_opt);
                self.active_question = Some(qv);
            }
            KeyCode::Char(' ') if is_press && cur_item.multi_select && qv.selected_opt < max_opt => {
                if let Some(flag) = qv.multi_selected.get_mut(qv.selected_opt) {
                    *flag = !*flag;
                }
                self.active_question = Some(qv);
            }
            KeyCode::Char(c) if is_press => {
                if let Some(d) = c.to_digit(10) {
                    let idx = (d as usize).saturating_sub(1);
                    if idx < max_opt {
                        if cur_item.multi_select {
                            if let Some(flag) = qv.multi_selected.get_mut(idx) {
                                *flag = !*flag;
                            }
                            qv.selected_opt = idx;
                            self.active_question = Some(qv);
                        } else {
                            let label = cur_item.options[idx].label.clone();
                            self.advance_question(qv, vec![label]);
                        }
                        return;
                    } else if idx == max_opt {
                        qv.selected_opt = max_opt;
                        qv.typing_custom = true;
                        qv.custom_buf.clear();
                        self.active_question = Some(qv);
                        return;
                    }
                }
                self.active_question = Some(qv);
            }
            KeyCode::Enter if is_press => {
                if qv.selected_opt == max_opt {
                    qv.typing_custom = true;
                    qv.custom_buf.clear();
                    self.active_question = Some(qv);
                    return;
                }
                let answers = if cur_item.multi_select {
                    let picked: Vec<String> = cur_item
                        .options
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| qv.multi_selected.get(*i).copied().unwrap_or(false))
                        .map(|(_, o)| o.label.clone())
                        .collect();
                    if picked.is_empty() {
                        vec![cur_item.options[qv.selected_opt].label.clone()]
                    } else {
                        picked
                    }
                } else {
                    vec![cur_item.options[qv.selected_opt].label.clone()]
                };
                self.advance_question(qv, answers);
            }
            _ => {
                self.active_question = Some(qv);
            }
        }
    }

    fn advance_question(&mut self, mut qv: ActiveQuestionOverlay, answers: Vec<String>) {
        if let Some(item) = qv.req.questions.get(qv.current_q) {
            qv.collected.push(QuestionAnswer {
                id: item.id.clone(),
                answers,
            });
        }
        qv.current_q += 1;
        if let Some(next_item) = qv.req.questions.get(qv.current_q) {
            qv.selected_opt = 0;
            qv.multi_selected = vec![false; next_item.options.len()];
            qv.typing_custom = false;
            qv.custom_buf.clear();
            self.active_question = Some(qv);
            return;
        }

        // All questions answered: send back via RPC (Codex) or continue conversation (AGY).
        let agent = qv.req.agent;
        let questions = qv.req.questions;
        let collected = qv.collected;
        if let Some(resp) = qv.req.responder {
            let _ = resp.send(Some(collected));
        } else {
            let mut summary = String::from("Ответы на вопросы:\n");
            for (q, a) in questions.iter().zip(collected.iter()) {
                summary.push_str(&format!("- {}: {}\n", q.prompt, a.answers.join(", ")));
            }
            let clean = summary.trim().to_string();
            self.thread
                .messages
                .push(ChatMessage::basic(MessageRole::User, clean.clone()));
            self.thread.updated_at = Utc::now();
            self.scroll_to_bottom();
            if self.busy_label.is_none() {
                self.start_single_agent(agent, clean, Vec::new());
            }
        }
    }

    fn push_system_message(&mut self, text: String) {
        self.thread
            .messages
            .push(ChatMessage::basic(MessageRole::System, text));
    }

    fn paste_from_clipboard(&mut self) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            let img = read_clipboard_image();
            let text = if img.is_none() { read_clipboard_text() } else { None };
            self.apply_clipboard_paste(img, text);
            return;
        };
        self.set_notice("Читаю буфер...");
        let tx = self.tx.clone();
        handle.spawn(async move {
            let (image, text) = tokio::task::spawn_blocking(|| {
                if let Some(img) = read_clipboard_image() {
                    (Some(img), None)
                } else {
                    (None, read_clipboard_text())
                }
            })
            .await
            .unwrap_or((None, None));
            let _ = tx.send(AppEvent::ClipboardPasted { image, text });
        });
    }

    fn apply_clipboard_paste(&mut self, image: Option<Vec<u8>>, text: Option<String>) {
        if let Some(png_bytes) = image {
            let dir = dirs::data_local_dir()
                .unwrap_or_else(|| PathBuf::from("/tmp"))
                .join("duo/attachments");
            if let Err(e) = fs::create_dir_all(&dir) {
                self.set_notice(format!("Ошибка папки вложений: {e}"));
                return;
            }
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let filename = format!("img_{ts}.png");
            let full_path = dir.join(&filename);
            if let Err(e) = fs::write(&full_path, png_bytes) {
                self.set_notice(format!("Не удалось сохранить фото: {e}"));
                return;
            }
            let path_str = full_path.to_string_lossy().to_string();
            if !self.pending_images.contains(&path_str) {
                self.pending_images.push(path_str);
            }
            self.set_notice(format!("Прикреплено фото: {filename}"));
            return;
        }

        if let Some(text) = text {
            self.insert_str(&text);
            self.set_notice("Текст вставлен из буфера");
            return;
        }

        self.set_notice("Буфер пуст или нужен wl-paste / xclip");
    }

    fn attach_image_path(&mut self, raw_path: &str) {
        let cleaned = raw_path.trim_matches('"').trim_matches('\'');
        if let Some(resolved) = resolve_image_path(cleaned, &self.thread.workspace) {
            let name = Path::new(&resolved)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&resolved)
                .to_string();
            if !self.pending_images.contains(&resolved) {
                self.pending_images.push(resolved);
            }
            self.set_notice(format!("Прикреплено фото: {name}"));
        } else {
            self.set_notice(format!("Файл не найден или не изображение: {cleaned}"));
        }
    }

    fn handle_paste(&mut self, raw: &str) {
        let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
        let sanitize_single_line = |s: &str| -> String {
            s.chars()
                .map(|c| if c == '\n' { ' ' } else { c })
                .filter(|&c| !c.is_control() || c == ' ')
                .collect()
        };

        if self.chat_list.open {
            let clean = sanitize_single_line(&normalized);
            if !clean.is_empty() {
                self.chat_list.query.push_str(&clean);
                self.chat_list.selected = 0;
            }
            return;
        }
        if self.model_picker.open || self.usage_modal.open || self.active_permission.is_some() {
            return;
        }
        if let Some(ref mut qv) = self.active_question {
            if qv.typing_custom {
                qv.custom_buf.push_str(&sanitize_single_line(&normalized));
            }
            return;
        }
        if let Some(ref mut pv) = self.active_plan_confirm {
            if pv.typing_revision {
                pv.revision_buf.push_str(&sanitize_single_line(&normalized));
            }
            return;
        }

        if !normalized.contains('\n') {
            let trimmed = normalized.trim().trim_matches('"').trim_matches('\'');
            let candidate = if let Some(rest) = trimmed.strip_prefix("file://") {
                let rest = rest.strip_prefix("localhost").unwrap_or(rest);
                percent_decode(rest)
            } else {
                trimmed.to_string()
            };
            if resolve_image_path(&candidate, &self.thread.workspace).is_some() {
                self.attach_image_path(&candidate);
                return;
            }
        }
        self.insert_str(&normalized);
    }

    fn handle_enter_key(&mut self, modifiers: KeyModifiers, is_press: bool) {
        if modifiers.contains(KeyModifiers::SHIFT) || modifiers.contains(KeyModifiers::ALT) {
            self.insert_newline();
            return;
        }
        if !is_press {
            return;
        }
        let line = &self.input_lines[self.cursor_row];
        let bidx = Self::char_to_byte_idx(line, self.cursor_col);
        let bs_count = line[..bidx].chars().rev().take_while(|&c| c == '\\').count();
        if bs_count % 2 == 1 {
            self.backspace();
            self.insert_newline();
        } else if bs_count >= 2 {
            self.backspace();
            self.submit_input();
        } else {
            self.submit_input();
        }
    }

    fn set_bash_mode(&mut self, active: bool) {
        if self.bash_mode != active {
            self.bash_mode = active;
            self.reset_history_nav();
        }
    }

    fn reset_history_nav(&mut self) {
        self.history_idx = None;
        self.history_draft = None;
    }

    fn push_history_entry(hist: &mut Vec<String>, entry: &str) {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            return;
        }
        if hist.last().is_some_and(|last| last == entry) {
            return;
        }
        while hist.len() >= 200 {
            hist.remove(0);
        }
        hist.push(entry.to_string());
    }

    fn active_history(&self) -> &[String] {
        if self.bash_mode {
            &self.bash_history
        } else {
            &self.prompt_history
        }
    }

    fn history_up(&mut self) {
        let len = self.active_history().len();
        if len == 0 {
            return;
        }
        let next_idx = match self.history_idx {
            None => {
                self.history_draft = Some(self.input_lines.clone());
                len - 1
            }
            Some(idx) => idx.saturating_sub(1),
        };
        let entry = self.active_history()[next_idx].clone();
        self.input_lines = entry.split('\n').map(String::from).collect();
        if self.input_lines.is_empty() {
            self.input_lines.push(String::new());
        }
        self.history_idx = Some(next_idx);
        self.cursor_row = 0;
        self.cursor_col = self.input_lines[0].chars().count();
        self.refresh_completion();
    }

    fn history_down(&mut self) {
        let Some(idx) = self.history_idx else {
            return;
        };
        let len = self.active_history().len();
        if idx + 1 < len {
            let next_idx = idx + 1;
            let entry = self.active_history()[next_idx].clone();
            self.input_lines = entry.split('\n').map(String::from).collect();
            if self.input_lines.is_empty() {
                self.input_lines.push(String::new());
            }
            self.history_idx = Some(next_idx);
        } else {
            let mut restored = self
                .history_draft
                .take()
                .unwrap_or_else(|| vec![String::new()]);
            if restored.is_empty() {
                restored.push(String::new());
            }
            self.input_lines = restored;
            self.history_idx = None;
        }
        self.cursor_row = self.input_lines.len() - 1;
        self.cursor_col = self.input_lines[self.cursor_row].chars().count();
        self.refresh_completion();
    }

    fn insert_str(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if self.input_sel_anchor.is_some() {
            self.delete_input_selection();
        }
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        let parts: Vec<&str> = normalized.split('\n').collect();
        if parts.len() == 1 {
            let line = &mut self.input_lines[self.cursor_row];
            let bidx = Self::char_to_byte_idx(line, self.cursor_col);
            line.insert_str(bidx, parts[0]);
            self.cursor_col += parts[0].chars().count();
        } else {
            let line = &mut self.input_lines[self.cursor_row];
            let bidx = Self::char_to_byte_idx(line, self.cursor_col);
            let tail = line.split_off(bidx);
            line.push_str(parts[0]);
            for (offset, mid) in parts[1..parts.len() - 1].iter().enumerate() {
                self.input_lines
                    .insert(self.cursor_row + 1 + offset, (*mid).to_string());
            }
            let last_part = parts[parts.len() - 1];
            let end_row = self.cursor_row + parts.len() - 1;
            self.input_lines.insert(end_row, format!("{last_part}{tail}"));
            self.cursor_row = end_row;
            self.cursor_col = last_part.chars().count();
        }
        self.reset_history_nav();
        self.refresh_completion();
    }

    // ---- UTF-8 safe multi-line editor helpers ----

    fn is_skill_invocation(&self, trimmed: &str) -> bool {
        let first = trimmed.split_whitespace().next().unwrap_or("");
        self.skills.iter().any(|(s, _)| s == first)
    }

    fn refresh_completion(&mut self) {
        let line = &self.input_lines[self.cursor_row];
        let Some((kind, start_col, query)) =
            detect_token_at_cursor(line, self.cursor_col, self.cursor_row)
        else {
            self.completion_req_id = self.completion_req_id.wrapping_add(1);
            self.completion.dismissed_token = None;
            self.completion.clear();
            return;
        };

        let prefix = match kind {
            CompletionKind::Command => "/",
            CompletionKind::File => "@",
        };
        let full_token = format!("{prefix}{query}");
        if self.completion.dismissed_token.as_ref() == Some(&(start_col, full_token)) {
            self.completion_req_id = self.completion_req_id.wrapping_add(1);
            self.completion.clear();
            return;
        }
        self.completion.dismissed_token = None;

        self.completion.kind = kind;
        self.completion.token_start_col = start_col;
        self.completion.query = query.clone();

        match kind {
            CompletionKind::Command => {
                self.completion_req_id = self.completion_req_id.wrapping_add(1);
                self.completion.items = complete_commands(&query, &self.skills);
                self.completion.active = !self.completion.items.is_empty();
                if self.completion.selected >= self.completion.items.len() {
                    self.completion.selected = 0;
                }
            }
            CompletionKind::File => {
                self.completion_req_id = self.completion_req_id.wrapping_add(1);
                let req_id = self.completion_req_id;
                let ws = self.thread.workspace.clone();
                if let Ok(handle) = tokio::runtime::Handle::try_current() {
                    let tx = self.tx.clone();
                    handle.spawn(async move {
                        if let Ok(items) =
                            tokio::task::spawn_blocking(move || complete_files(&ws, &query)).await
                        {
                            let _ = tx.send(AppEvent::FilesCompleted { req_id, items });
                        }
                    });
                } else {
                    self.completion.items = complete_files(&ws, &query);
                    self.completion.active = !self.completion.items.is_empty();
                    if self.completion.selected >= self.completion.items.len() {
                        self.completion.selected = 0;
                    }
                }
            }
        }
    }

    fn apply_completion(&mut self) {
        let Some(item) = self.completion.current().cloned() else {
            self.completion.clear();
            return;
        };
        let start_col = self.completion.token_start_col;
        let line = &mut self.input_lines[self.cursor_row];
        let start_b = Self::char_to_byte_idx(line, start_col);
        let end_b = Self::char_to_byte_idx(line, self.cursor_col);

        let mut replacement = item.insert.clone();
        if !item.is_dir {
            replacement.push(' ');
        }
        line.replace_range(start_b..end_b, &replacement);
        self.cursor_col = start_col + replacement.chars().count();
        self.reset_history_nav();

        if item.is_dir {
            self.refresh_completion();
        } else {
            self.completion.clear();
        }
    }

    fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
        s.char_indices()
            .nth(char_idx)
            .map(|(b, _)| b)
            .unwrap_or(s.len())
    }

    fn is_word_char(c: char) -> bool {
        c.is_alphanumeric() || c == '_'
    }

    fn insert_char(&mut self, c: char) {
        if self.input_sel_anchor.is_some() {
            self.delete_input_selection();
        }
        let line = &mut self.input_lines[self.cursor_row];
        let bidx = Self::char_to_byte_idx(line, self.cursor_col);
        line.insert(bidx, c);
        self.cursor_col += 1;
        self.reset_history_nav();
        self.refresh_completion();
    }

    fn insert_newline(&mut self) {
        if self.input_sel_anchor.is_some() {
            self.delete_input_selection();
        }
        let line = &mut self.input_lines[self.cursor_row];
        let bidx = Self::char_to_byte_idx(line, self.cursor_col);
        let tail = line.split_off(bidx);
        self.cursor_row += 1;
        self.cursor_col = 0;
        self.input_lines.insert(self.cursor_row, tail);
        self.reset_history_nav();
        self.refresh_completion();
    }

    fn backspace(&mut self) {
        if self.cursor_col > 0 {
            let line = &mut self.input_lines[self.cursor_row];
            let end_b = Self::char_to_byte_idx(line, self.cursor_col);
            let start_b = Self::char_to_byte_idx(line, self.cursor_col - 1);
            line.replace_range(start_b..end_b, "");
            self.cursor_col -= 1;
        } else if self.cursor_row > 0 {
            let cur = self.input_lines.remove(self.cursor_row);
            self.cursor_row -= 1;
            let prev = &mut self.input_lines[self.cursor_row];
            self.cursor_col = prev.chars().count();
            prev.push_str(&cur);
        }
        self.reset_history_nav();
        self.refresh_completion();
    }

    fn delete_char(&mut self) {
        let line = &mut self.input_lines[self.cursor_row];
        let len = line.chars().count();
        if self.cursor_col < len {
            let start_b = Self::char_to_byte_idx(line, self.cursor_col);
            let end_b = Self::char_to_byte_idx(line, self.cursor_col + 1);
            line.replace_range(start_b..end_b, "");
        } else if self.cursor_row + 1 < self.input_lines.len() {
            let next = self.input_lines.remove(self.cursor_row + 1);
            self.input_lines[self.cursor_row].push_str(&next);
        }
        self.reset_history_nav();
        self.refresh_completion();
    }

    fn move_word_left(&mut self) {
        if self.cursor_col == 0 {
            if self.cursor_row > 0 {
                self.cursor_row -= 1;
                self.cursor_col = self.input_lines[self.cursor_row].chars().count();
            }
            self.refresh_completion();
            return;
        }
        let chars: Vec<char> = self.input_lines[self.cursor_row].chars().collect();
        let mut pos = self.cursor_col.min(chars.len());
        while pos > 0 && !Self::is_word_char(chars[pos - 1]) {
            pos -= 1;
        }
        while pos > 0 && Self::is_word_char(chars[pos - 1]) {
            pos -= 1;
        }
        self.cursor_col = pos;
        self.refresh_completion();
    }

    fn move_word_right(&mut self) {
        let chars: Vec<char> = self.input_lines[self.cursor_row].chars().collect();
        if self.cursor_col >= chars.len() {
            if self.cursor_row + 1 < self.input_lines.len() {
                self.cursor_row += 1;
                self.cursor_col = 0;
            }
            self.refresh_completion();
            return;
        }
        let mut pos = self.cursor_col;
        while pos < chars.len() && !Self::is_word_char(chars[pos]) {
            pos += 1;
        }
        while pos < chars.len() && Self::is_word_char(chars[pos]) {
            pos += 1;
        }
        self.cursor_col = pos;
        self.refresh_completion();
    }

    fn delete_word_backward(&mut self) {
        if self.cursor_col == 0 {
            self.backspace();
            return;
        }
        let chars: Vec<char> = self.input_lines[self.cursor_row].chars().collect();
        let orig = self.cursor_col.min(chars.len());
        let mut pos = orig;
        while pos > 0 && !Self::is_word_char(chars[pos - 1]) {
            pos -= 1;
        }
        while pos > 0 && Self::is_word_char(chars[pos - 1]) {
            pos -= 1;
        }
        let line = &mut self.input_lines[self.cursor_row];
        let start_b = Self::char_to_byte_idx(line, pos);
        let end_b = Self::char_to_byte_idx(line, orig);
        line.replace_range(start_b..end_b, "");
        self.cursor_col = pos;
        self.reset_history_nav();
        self.refresh_completion();
    }

    fn delete_word_forward(&mut self) {
        let chars: Vec<char> = self.input_lines[self.cursor_row].chars().collect();
        if self.cursor_col >= chars.len() {
            self.delete_char();
            return;
        }
        let orig = self.cursor_col;
        let mut pos = orig;
        while pos < chars.len() && !Self::is_word_char(chars[pos]) {
            pos += 1;
        }
        while pos < chars.len() && Self::is_word_char(chars[pos]) {
            pos += 1;
        }
        let line = &mut self.input_lines[self.cursor_row];
        let start_b = Self::char_to_byte_idx(line, orig);
        let end_b = Self::char_to_byte_idx(line, pos);
        line.replace_range(start_b..end_b, "");
        self.reset_history_nav();
        self.refresh_completion();
    }

    fn delete_to_line_start(&mut self) {
        if self.cursor_col > 0 {
            let line = &mut self.input_lines[self.cursor_row];
            let end_b = Self::char_to_byte_idx(line, self.cursor_col);
            line.replace_range(0..end_b, "");
            self.cursor_col = 0;
        }
        self.reset_history_nav();
        self.refresh_completion();
    }

    fn delete_to_line_end(&mut self) {
        let line = &mut self.input_lines[self.cursor_row];
        let start_b = Self::char_to_byte_idx(line, self.cursor_col);
        if start_b < line.len() {
            line.truncate(start_b);
        }
        self.reset_history_nav();
        self.refresh_completion();
    }

    fn move_left(&mut self) {
        if self.cursor_col > 0 {
            self.cursor_col -= 1;
        } else if self.cursor_row > 0 {
            self.cursor_row -= 1;
            self.cursor_col = self.input_lines[self.cursor_row].chars().count();
        }
        self.refresh_completion();
    }

    fn move_right(&mut self) {
        let len = self.input_lines[self.cursor_row].chars().count();
        if self.cursor_col < len {
            self.cursor_col += 1;
        } else if self.cursor_row + 1 < self.input_lines.len() {
            self.cursor_row += 1;
            self.cursor_col = 0;
        }
        self.refresh_completion();
    }

    fn move_up(&mut self) {
        if self.cursor_row > 0 {
            self.cursor_row -= 1;
            let len = self.input_lines[self.cursor_row].chars().count();
            self.cursor_col = self.cursor_col.min(len);
        }
        self.refresh_completion();
    }

    fn move_down(&mut self) {
        if self.cursor_row + 1 < self.input_lines.len() {
            self.cursor_row += 1;
            let len = self.input_lines[self.cursor_row].chars().count();
            self.cursor_col = self.cursor_col.min(len);
        }
        self.refresh_completion();
    }

    fn take_input_text(&mut self) -> String {
        let joined = self.input_lines.join("\n");
        self.input_lines = vec![String::new()];
        self.cursor_row = 0;
        self.cursor_col = 0;
        self.input_sel_anchor = None;
        self.reset_history_nav();
        self.completion.dismissed_token = None;
        self.completion.clear();
        joined
    }

    fn input_selected_bounds(&self) -> Option<((usize, usize), (usize, usize))> {
        let anchor = self.input_sel_anchor?;
        let cur = (self.cursor_row, self.cursor_col);
        if anchor == cur {
            return None;
        }
        if anchor < cur {
            Some((anchor, cur))
        } else {
            Some((cur, anchor))
        }
    }

    fn extract_input_selection(&self) -> Option<String> {
        let ((r0, c0), (r1, c1)) = self.input_selected_bounds()?;
        if r0 == r1 {
            let line = self.input_lines.get(r0)?;
            let b0 = Self::char_to_byte_idx(line, c0);
            let b1 = Self::char_to_byte_idx(line, c1);
            return Some(line[b0..b1].to_string());
        }
        let mut out = String::new();
        for r in r0..=r1 {
            let Some(line) = self.input_lines.get(r) else {
                continue;
            };
            if r == r0 {
                let b0 = Self::char_to_byte_idx(line, c0);
                out.push_str(&line[b0..]);
            } else if r == r1 {
                out.push('\n');
                let b1 = Self::char_to_byte_idx(line, c1);
                out.push_str(&line[..b1]);
            } else {
                out.push('\n');
                out.push_str(line);
            }
        }
        Some(out)
    }

    fn delete_input_selection(&mut self) -> bool {
        let Some(((r0, c0), (r1, c1))) = self.input_selected_bounds() else {
            self.input_sel_anchor = None;
            return false;
        };
        self.input_sel_anchor = None;
        if r0 == r1 {
            if let Some(line) = self.input_lines.get_mut(r0) {
                let b0 = Self::char_to_byte_idx(line, c0);
                let b1 = Self::char_to_byte_idx(line, c1);
                line.replace_range(b0..b1, "");
            }
        } else if r0 < self.input_lines.len() && r1 < self.input_lines.len() {
            let prefix = {
                let l0 = &self.input_lines[r0];
                let b0 = Self::char_to_byte_idx(l0, c0);
                l0[..b0].to_string()
            };
            let suffix = {
                let l1 = &self.input_lines[r1];
                let b1 = Self::char_to_byte_idx(l1, c1);
                l1[b1..].to_string()
            };
            self.input_lines.drain(r0 + 1..=r1);
            self.input_lines[r0] = format!("{prefix}{suffix}");
        }
        self.cursor_row = r0.min(self.input_lines.len().saturating_sub(1));
        let max_c = self.input_lines[self.cursor_row].chars().count();
        self.cursor_col = c0.min(max_c);
        self.reset_history_nav();
        self.refresh_completion();
        true
    }

    fn set_cursor_from_input_click(&mut self, col_x: u16, row_y: u16) {
        if self.input_rect.height == 0 || self.input_rect.width == 0 {
            return;
        }
        let vis_idx = (row_y.saturating_sub(self.input_rect.y) as usize)
            .min(self.input_row_map.len().saturating_sub(1));
        let Some(rm) = self.input_row_map.get(vis_idx) else {
            return;
        };
        let target_col =
            (col_x.saturating_sub(self.input_rect.x) as usize).saturating_sub(rm.prefix_cols);
        let Some(line) = self.input_lines.get(rm.raw_row) else {
            return;
        };
        let chars: Vec<char> = line.chars().collect();
        let seg_start = rm.seg_start.min(chars.len());
        let seg_end = rm.seg_end.min(chars.len());
        let mut acc_w = 0usize;
        let mut new_col = seg_end;
        for (idx, &ch) in chars[seg_start..seg_end].iter().enumerate() {
            let w = if ch == '\t' {
                4
            } else {
                ch.width().unwrap_or(1).max(1)
            };
            if target_col < acc_w + w {
                new_col = seg_start + idx;
                break;
            }
            acc_w += w;
        }
        self.cursor_row = rm.raw_row;
        self.cursor_col = new_col;
    }

    fn extract_current_mouse_selection(&self, sel: TextSelection) -> String {
        match sel.target {
            SelectionTarget::Feed => {
                extract_selected_text(&self.feed_rows, self.feed_rect, sel.start, sel.end)
            }
            SelectionTarget::Input => {
                extract_selected_text(&self.input_rows, self.input_rect, sel.start, sel.end)
            }
        }
    }
}

fn local_or_system_binary(name: &str) -> PathBuf {
    if let Some(home) = dirs::home_dir() {
        let local = home.join(".local/bin").join(name);
        if local.is_file() {
            return local;
        }
    }
    PathBuf::from(name)
}

fn wl_paste_binary() -> PathBuf {
    local_or_system_binary("wl-paste")
}

/// Resolve a clicked URL or `file://` link into a target suitable for `xdg-open`.
fn resolve_open_target(raw_url: &str) -> String {
    let trimmed = raw_url.trim();
    let Some(rest) = trimmed.strip_prefix("file://") else {
        return trimmed.to_string();
    };
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let decoded = percent_decode(rest);
    if !Path::new(&decoded).exists() {
        if let Some((path_only, _)) = decoded.split_once('#') {
            if Path::new(path_only).exists() {
                return path_only.to_string();
            }
        }
    }
    decoded
}

/// Normalize an OSC 8 URI: strip ASCII control characters and remove `#L...` fragments
/// on local `file://` URLs when the fragment-stripped path exists on disk.
fn osc8_uri(raw_url: &str) -> String {
    let clean: String = raw_url
        .trim()
        .chars()
        .filter(|&c| (c as u32) >= 0x20 && (c as u32) != 0x7f)
        .collect();
    if let Some(rest) = clean.strip_prefix("file://") {
        let rest_path = rest.strip_prefix("localhost").unwrap_or(rest);
        let decoded = percent_decode(rest_path);
        if !Path::new(&decoded).exists() {
            if let Some((base_uri, _)) = clean.split_once('#') {
                if let Some((path_only, _)) = decoded.split_once('#') {
                    if Path::new(path_only).exists() {
                        return base_uri.to_string();
                    }
                }
            }
        }
    }
    clean
}

fn push_sgr_color(out: &mut Vec<u8>, color: Color, is_bg: bool) {
    use std::io::Write;
    let base: u8 = if is_bg { 40 } else { 30 };
    match color {
        Color::Reset => {}
        Color::Black => {
            let _ = write!(out, ";{base}");
        }
        Color::Red => {
            let _ = write!(out, ";{}", base + 1);
        }
        Color::Green => {
            let _ = write!(out, ";{}", base + 2);
        }
        Color::Yellow => {
            let _ = write!(out, ";{}", base + 3);
        }
        Color::Blue => {
            let _ = write!(out, ";{}", base + 4);
        }
        Color::Magenta => {
            let _ = write!(out, ";{}", base + 5);
        }
        Color::Cyan => {
            let _ = write!(out, ";{}", base + 6);
        }
        Color::Gray => {
            let _ = write!(out, ";{}", base + 7);
        }
        Color::DarkGray => {
            let _ = write!(out, ";{}", base + 60);
        }
        Color::LightRed => {
            let _ = write!(out, ";{}", base + 61);
        }
        Color::LightGreen => {
            let _ = write!(out, ";{}", base + 62);
        }
        Color::LightYellow => {
            let _ = write!(out, ";{}", base + 63);
        }
        Color::LightBlue => {
            let _ = write!(out, ";{}", base + 64);
        }
        Color::LightMagenta => {
            let _ = write!(out, ";{}", base + 65);
        }
        Color::LightCyan => {
            let _ = write!(out, ";{}", base + 66);
        }
        Color::White => {
            let _ = write!(out, ";{}", base + 67);
        }
        Color::Indexed(idx) => {
            let prefix = if is_bg { 48 } else { 38 };
            let _ = write!(out, ";{prefix};5;{idx}");
        }
        Color::Rgb(r, g, b) => {
            let prefix = if is_bg { 48 } else { 38 };
            let _ = write!(out, ";{prefix};2;{r};{g};{b}");
        }
    }
}

fn write_sgr_style(out: &mut Vec<u8>, style: Style) {
    out.extend_from_slice(b"\x1b[0");
    if style.add_modifier.contains(Modifier::BOLD) {
        out.extend_from_slice(b";1");
    }
    if style.add_modifier.contains(Modifier::DIM) {
        out.extend_from_slice(b";2");
    }
    if style.add_modifier.contains(Modifier::ITALIC) {
        out.extend_from_slice(b";3");
    }
    if style.add_modifier.contains(Modifier::UNDERLINED) {
        out.extend_from_slice(b";4");
    }
    if style.add_modifier.contains(Modifier::REVERSED) {
        out.extend_from_slice(b";7");
    }
    if style.add_modifier.contains(Modifier::CROSSED_OUT) {
        out.extend_from_slice(b";9");
    }
    if let Some(fg) = style.fg {
        push_sgr_color(out, fg, false);
    }
    if let Some(bg) = style.bg {
        push_sgr_color(out, bg, true);
    }
    out.push(b'm');
}

fn write_osc8_overlay(
    out: &mut impl std::io::Write,
    clear_cells: &[(u16, u16, String, Style)],
    runs: &[Osc8Run],
    cursor_pos: Option<(u16, u16)>,
) -> std::io::Result<()> {
    use std::io::Write;
    let mut buf: Vec<u8> = Vec::with_capacity(512);
    buf.extend_from_slice(b"\x1b[?25l");

    if !clear_cells.is_empty() {
        buf.extend_from_slice(b"\x1b]8;;\x1b\\");
        for (x, y, sym, style) in clear_cells {
            let _ = write!(&mut buf, "\x1b[{};{}H", y + 1, x + 1);
            write_sgr_style(&mut buf, *style);
            buf.extend_from_slice(sym.as_bytes());
        }
    }

    for run in runs {
        let uri = osc8_uri(&run.url);
        let _ = write!(&mut buf, "\x1b[{};{}H", run.y + 1, run.x_start + 1);
        let _ = write!(&mut buf, "\x1b]8;id=duo-{};{}\x1b\\", run.link_id, uri);
        for cell in &run.cells {
            write_sgr_style(&mut buf, cell.style);
            buf.extend_from_slice(cell.symbol.as_bytes());
        }
        buf.extend_from_slice(b"\x1b]8;;\x1b\\");
    }

    buf.extend_from_slice(b"\x1b[0m");
    if let Some((cx, cy)) = cursor_pos {
        let _ = write!(&mut buf, "\x1b[{};{}H\x1b[?25h", cy + 1, cx + 1);
    }

    out.write_all(&buf)?;
    out.flush()
}

/// Open a URL or local `file://` path asynchronously without blocking or corrupting the TUI.
fn spawn_open_link(url: &str) {
    let target = resolve_open_target(url);
    tokio::task::spawn_blocking(move || {
        let _ = StdCommand::new("xdg-open")
            .arg(&target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    });
}

fn pipe_clipboard_cmd(bin: &Path, args: &[&str], data: &[u8]) -> bool {
    use std::io::Write;
    let Ok(mut child) = StdCommand::new(bin)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        if stdin.write_all(data).is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return false;
        }
    }
    child.wait().map(|s| s.success()).unwrap_or(false)
}

async fn write_clipboard_text(text: &str) {
    let data = text.as_bytes().to_vec();
    let _ = tokio::task::spawn_blocking(move || {
        let wl_copy = local_or_system_binary("wl-copy");
        if pipe_clipboard_cmd(&wl_copy, &[], &data) {
            return;
        }
        let _ = pipe_clipboard_cmd(Path::new("xclip"), &["-selection", "clipboard", "-in"], &data);
    })
    .await;
}

fn run_clipboard_cmd(bin: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let out = StdCommand::new(bin).args(args).output().ok()?;
    if out.status.success() && !out.stdout.is_empty() {
        Some(out.stdout)
    } else {
        None
    }
}

fn read_clipboard_image() -> Option<Vec<u8>> {
    let wl = wl_paste_binary();
    if let Some(bytes) = run_clipboard_cmd(&wl, &["--no-newline", "--type", "image/png"]) {
        if bytes.starts_with(b"\x89PNG") || bytes.len() > 32 {
            return Some(bytes);
        }
    }
    if let Some(bytes) = run_clipboard_cmd(
        Path::new("xclip"),
        &["-selection", "clipboard", "-t", "image/png", "-o"],
    ) {
        if bytes.starts_with(b"\x89PNG") || bytes.len() > 32 {
            return Some(bytes);
        }
    }
    None
}

fn read_clipboard_text() -> Option<String> {
    let wl = wl_paste_binary();
    if let Some(bytes) = run_clipboard_cmd(&wl, &["--no-newline"]) {
        if let Ok(s) = String::from_utf8(bytes) {
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    if let Some(bytes) =
        run_clipboard_cmd(Path::new("xclip"), &["-selection", "clipboard", "-o"])
    {
        if let Ok(s) = String::from_utf8(bytes) {
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    None
}

fn is_image_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"
            )
        })
        .unwrap_or(false)
}

fn resolve_image_path(raw: &str, workspace: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let expanded = if let Some(rest) = trimmed.strip_prefix("~/") {
        dirs::home_dir()?.join(rest)
    } else {
        let p = PathBuf::from(trimmed);
        if p.is_absolute() {
            p
        } else {
            Path::new(workspace).join(p)
        }
    };
    if expanded.is_file() && is_image_extension(&expanded) {
        let canonical = fs::canonicalize(&expanded).unwrap_or(expanded);
        Some(canonical.to_string_lossy().to_string())
    } else {
        None
    }
}

fn extract_at_images(text: &str, workspace: &str) -> Vec<String> {
    let mut found = Vec::new();
    for token in text.split_whitespace() {
        let Some(after_at) = token.strip_prefix('@') else {
            continue;
        };
        let clean = after_at.trim_end_matches(|c| matches!(c, ',' | ';' | ')' | ']' | '"' | '\''));
        if let Some(resolved) = resolve_image_path(clean, workspace) {
            if !found.contains(&resolved) {
                found.push(resolved);
            }
        }
    }
    found
}

/// Script-aware token estimator (~4 chars/token for ASCII, ~2.2 chars/token for Cyrillic/UTF-8).
fn estimate_tokens(text: &str) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let mut ascii = 0usize;
    let mut non_ascii = 0usize;
    for ch in text.chars() {
        if ch.is_ascii() {
            ascii += 1;
        } else {
            non_ascii += 1;
        }
    }
    (ascii as f32 / 4.0) + (non_ascii as f32 / 2.2)
}

/// Compute generation speed (tok/s) accurately for both short fast streams and long multi-step turns:
/// - Uses unbiased post-first-chunk active streaming span (excluding process startup, TTFT, and tool pauses)
///   when visible text streamed across >= 2 chunks over >= 15ms.
/// - Rejects instant pipe-buffered bursts (>800 tok/s) and whole-turn tool/reasoning payloads mismatched to visible text.
/// - Always falls back to total_tok / gen_turn_secs so tok/s never disappears on short or single-chunk replies.
fn compute_effective_tps(
    visible_output: u64,
    total_output: u64,
    stream_chars: usize,
    active_stream_chars: usize,
    delta_chunks: usize,
    active_stream_secs: f32,
    gen_turn_secs: f32,
) -> Option<f32> {
    let total_tok = total_output.max(visible_output);
    if total_tok == 0 {
        return None;
    }
    // Cyrillic/emoji can tokenize around ~1.2-2.2 chars/token; if visible_output exceeds ~chars/1.1,
    // it includes tool-call payloads or thoughts produced outside the visible text stream.
    let max_stream_tokens = (stream_chars as f32 / 1.1).max(20.0);
    let matches_visible_stream = visible_output > 0
        && stream_chars > 0
        && active_stream_chars >= 2
        && (visible_output as f32) <= max_stream_tokens
        && delta_chunks >= 2
        && active_stream_secs >= 0.015;

    if matches_visible_stream {
        let frac = (active_stream_chars as f32 / stream_chars as f32).clamp(0.1, 1.0);
        let stream_tok = (visible_output as f32 * frac).max(1.0);
        let stream_rate = stream_tok / active_stream_secs;
        if stream_rate <= 800.0 || gen_turn_secs <= active_stream_secs * 2.0 {
            return Some(stream_rate);
        }
    }

    if gen_turn_secs > 0.0 {
        Some(total_tok as f32 / gen_turn_secs.max(0.05))
    } else {
        None
    }
}

pub fn extract_selected_text(
    rows: &[SelectableRow],
    rect: Rect,
    start: (u16, u16),
    end: (u16, u16),
) -> String {
    if rows.is_empty() || rect.height == 0 || rect.width == 0 {
        return String::new();
    }
    let ((sy, sx), (ey, ex)) = if (start.1, start.0) <= (end.1, end.0) {
        ((start.1, start.0), (end.1, end.0))
    } else {
        ((end.1, end.0), (start.1, start.0))
    };

    let top = rect.y;
    let bot = rect.y + rect.height.saturating_sub(1);
    if ey < top || sy > bot {
        return String::new();
    }

    let y0 = sy.max(top);
    let y1 = ey.min(bot);
    let mut result = String::new();

    for y in y0..=y1 {
        let row_idx = (y - rect.y) as usize;
        let Some(row) = rows.get(row_idx) else {
            if y > y0 {
                result.push('\n');
            }
            continue;
        };

        let raw_c0 = if y == sy {
            sx.saturating_sub(rect.x) as usize
        } else {
            0
        };
        let c1_incl = if y == ey {
            if ex < rect.x {
                if y > y0 && row.join_prev == RowWrapJoin::Newline {
                    result.push('\n');
                }
                continue;
            }
            (ex - rect.x) as usize
        } else {
            usize::MAX
        };

        let c0 = if y == y0 {
            if raw_c0 < row.lead_skip_cols && c1_incl >= row.lead_skip_cols {
                row.lead_skip_cols
            } else {
                raw_c0
            }
        } else {
            match row.join_prev {
                RowWrapJoin::Newline => row.lead_skip_cols,
                RowWrapJoin::SoftSpace | RowWrapJoin::SoftDirect => row.cont_prefix_cols,
            }
        };

        let piece = if c0 > c1_incl {
            String::new()
        } else {
            let mut out = String::new();
            let mut col = 0usize;
            for ch in row.text.chars() {
                let w = ch.width().unwrap_or(1).max(1);
                let ch_end = col + w - 1;
                if ch_end >= c0 && col <= c1_incl {
                    out.push(ch);
                }
                col += w;
                if col > c1_incl {
                    break;
                }
            }
            out.trim_end().to_string()
        };

        if y == y0 {
            result.push_str(&piece);
        } else {
            match row.join_prev {
                RowWrapJoin::Newline => {
                    result.push('\n');
                    result.push_str(&piece);
                }
                RowWrapJoin::SoftSpace => {
                    if !result.is_empty()
                        && !piece.is_empty()
                        && !result.ends_with(char::is_whitespace)
                        && !piece.starts_with(char::is_whitespace)
                    {
                        result.push(' ');
                    }
                    result.push_str(&piece);
                }
                RowWrapJoin::SoftDirect => {
                    result.push_str(&piece);
                }
            }
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_at_images_filters_existing_image_files() {
        let tmp = std::env::temp_dir().join("duo_img_test");
        let _ = fs::create_dir_all(&tmp);
        let img = tmp.join("screen.PNG");
        let txt = tmp.join("notes.txt");
        fs::write(&img, b"fake").unwrap();
        fs::write(&txt, b"hello").unwrap();

        let prompt = "Глянь @screen.PNG, и не трогай @notes.txt и @missing.png";
        let res = extract_at_images(prompt, &tmp.to_string_lossy());
        assert_eq!(res.len(), 1);
        assert!(res[0].ends_with("screen.PNG"));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_compute_effective_tps_single_chunk_vs_stream() {
        // Short fast Cyrillic streamed reply (~12 tokens over 0.14s after 9.3s startup/TTFT)
        // must report real decode speed (~72.9 tok/s), NOT 12/9.3 = 1.3 tok/s!
        let tps_short_fast =
            compute_effective_tps(12, 12, 20, 17, 6, 0.14, 9.3).unwrap();
        assert!((tps_short_fast - (12.0 * (17.0 / 20.0) / 0.14)).abs() < 0.05);

        // Very fast short stream (30ms across 3 chunks) still measures real decode speed.
        let tps_very_fast =
            compute_effective_tps(16, 16, 36, 28, 3, 0.03, 24.7).unwrap();
        assert!((tps_very_fast - (16.0 * (28.0 / 36.0) / 0.03)).abs() < 0.1);

        // Tiny unstreamed 1-chunk reply still displays fallback rate instead of disappearing.
        let tps_tiny_single = compute_effective_tps(12, 12, 13, 0, 1, 0.0, 6.9).unwrap();
        assert!((tps_tiny_single - (12.0 / 6.9)).abs() < 0.01);

        // Long single-chunk flush after 14s divides by gen_turn_secs, not 0.05s.
        let tps_single = compute_effective_tps(280, 280, 950, 0, 1, 0.05, 14.0).unwrap();
        assert!((tps_single - 20.0).abs() < 0.01);

        // Smooth multi-chunk stream matching text length uses unbiased post-first-chunk active span.
        let tps_stream = compute_effective_tps(200, 200, 700, 686, 12, 4.0, 10.0).unwrap();
        assert!((tps_stream - 49.0).abs() < 0.05);

        // Multi-step turn with tool calls + short final reply must use gen_turn_secs,
        // NOT divide whole-turn tokens by the final reply's sub-second stream span.
        let tps_multi = compute_effective_tps(1833, 3200, 310, 290, 15, 0.8, 160.0).unwrap();
        assert!((tps_multi - 20.0).abs() < 0.01);

        // Buffered burst delivering 500 tokens in 0.42s (>800 tok/s) falls back to gen_turn_secs.
        let tps_burst = compute_effective_tps(500, 500, 1800, 1700, 5, 0.42, 7.0).unwrap();
        assert!((tps_burst - (500.0 / 7.0)).abs() < 0.01);

        // Cyrillic estimator produces more tokens per char than ASCII.
        assert!(estimate_tokens("Привет мир") > estimate_tokens("Hello wld!"));
    }

    #[test]
    fn test_osc8_uri_sanitizes_controls_and_existing_file_fragments() {
        assert_eq!(
            osc8_uri(" https://example.com/a\x1b\n?b=1\x7f "),
            "https://example.com/a?b=1"
        );

        let tmp = std::env::temp_dir().join("duo_osc8_uri_test");
        let _ = fs::create_dir_all(&tmp);
        let file = tmp.join("demo.rs");
        fs::write(&file, b"fn main() {}").unwrap();

        let with_frag = format!("file://{}#L10-L20", file.display());
        let expected = format!("file://{}", file.display());
        assert_eq!(osc8_uri(&with_frag), expected);

        let missing_with_frag = "file:///nonexistent_duo_path_xyz.rs#L5";
        assert_eq!(osc8_uri(missing_with_frag), missing_with_frag);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_write_sgr_style_encodes_modifiers_and_rgb() {
        let mut buf = Vec::new();
        let st = Style::default()
            .fg(Color::Rgb(122, 162, 247))
            .bg(Color::Rgb(46, 52, 70))
            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED);
        write_sgr_style(&mut buf, st);
        let s = String::from_utf8(buf).unwrap();
        assert_eq!(s, "\x1b[0;1;4;38;2;122;162;247;48;2;46;52;70m");
    }

    fn make_test_app() -> App {
        let (tx, _rx) = mpsc::unbounded_channel();
        App {
            config: AppConfig::default(),
            base_config: AppConfig::default(),
            active_project_config: None,
            theme: Theme::default(),
            thread: DuoThread::new("/tmp".to_string()),
            mode: ChatMode::Gemini,
            bash_mode: false,
            orch_dir: OrchDirection::GeminiToGpt,
            safety: SafetyMode::Safe,
            quota: QuotaInfo::default(),
            input_lines: vec![String::new()],
            cursor_row: 0,
            cursor_col: 0,
            prompt_history: Vec::new(),
            bash_history: Vec::new(),
            global_prompt_history: Vec::new(),
            global_bash_history: Vec::new(),
            history_idx: None,
            history_draft: None,
            scroll_anchor_top: None,
            max_scroll: 0,
            busy_label: None,
            streaming_msg_idx: None,
            spinner_tick: 0,
            turn_started_at: None,
            prompt_sent_at: None,
            last_delta_at: None,
            active_stream_secs: 0.0,
            active_stream_chars: 0,
            active_stream_est_tokens: 0.0,
            delta_chunks: 0,
            stream_chars: 0,
            live_tps: None,
            turn_agy_in: 0,
            turn_agy_out: 0,
            cancel_tx: None,
            steer_tx: None,
            active_agent: None,
            active_turn_id: 0,
            active_plan_confirm: None,
            active_permission: None,
            active_question: None,
            prev_workspace: None,
            show_tool_details: false,
            tasks: Vec::new(),
            tasks_expanded: true,
            rendered_links: Vec::new(),
            copy_blocks: Vec::new(),
            hovered_copy_btn: false,
            feed_rect: Rect::default(),
            feed_rows: Vec::new(),
            input_rect: Rect::default(),
            input_rows: Vec::new(),
            input_row_map: Vec::new(),
            input_sel_anchor: None,
            selection: None,
            scroll_bottom_bar: None,
            chat_list: ChatListState::default(),
            model_picker: ModelPickerState::default(),
            usage_modal: UsageModalState::default(),
            theme_picker: ThemePickerState::default(),
            settings_modal: SettingsModalState::default(),
            diff_modal: DiffModalState::default(),
            keys_modal: KeysModalState::default(),
            search_active: false,
            search_typing: false,
            search_query: String::new(),
            search_matches: Vec::new(),
            search_current: 0,
            search_pending_jump: false,
            scroll_anim_target: None,
            scroll_anim_pos: None,
            completion: CompletionState::default(),
            skills: Vec::new(),
            pending_images: Vec::new(),
            queued_prompts: VecDeque::new(),
            mouse_pos: None,
            hovered_link: None,
            pointer_cursor_active: false,
            last_osc8_runs: Vec::new(),
            last_osc8_area: Rect::default(),
            notice: None,
            notice_at: None,
            md_cache: MarkdownRenderCache::default(),
            explicit_mode: None,
            user_interacted_before_continue: false,
            completion_req_id: 0,
            needs_redraw: true,
            last_dot_hover: false,
            should_quit: false,
            tx,
        }
    }

    #[test]
    fn test_backslash_enter_continuation_and_escape() {
        let mut app = make_test_app();
        app.insert_str("первая\\");
        app.handle_enter_key(KeyModifiers::NONE, true);
        assert_eq!(app.input_lines, vec!["первая", ""]);
        assert_eq!((app.cursor_row, app.cursor_col), (1, 0));

        // Even number of backslashes (`\\`) unescapes to `\` and submits.
        let mut app2 = make_test_app();
        app2.insert_str("/clear\\\\");
        app2.handle_enter_key(KeyModifiers::NONE, true);
        assert_eq!(app2.prompt_history, vec!["/clear\\"]);
        assert_eq!(app2.input_lines, vec![""]);
    }

    #[test]
    fn test_readline_editing_utf8_words_and_lines() {
        let mut app = make_test_app();
        app.insert_str("Привет мир foo_bar тест");
        app.move_word_left();
        assert_eq!(app.cursor_col, 19); // before "тест"
        app.delete_word_backward();
        assert_eq!(app.input_lines[0], "Привет мир тест");
        app.delete_to_line_start();
        assert_eq!(app.input_lines[0], "тест");
        app.cursor_col = 2;
        app.delete_to_line_end();
        assert_eq!(app.input_lines[0], "те");

        app.insert_str(" abc def");
        app.cursor_col = 2;
        app.delete_word_forward();
        assert_eq!(app.input_lines[0], "те def");
    }

    #[test]
    fn test_history_navigation_preserves_draft_and_separates_bash() {
        let mut app = make_test_app();
        App::push_history_entry(&mut app.prompt_history, "первый");
        App::push_history_entry(&mut app.prompt_history, "второй\nмногострочный");
        App::push_history_entry(&mut app.bash_history, "ls -la");

        app.insert_str("черновик");
        app.history_up();
        assert_eq!(app.input_lines, vec!["второй", "многострочный"]);
        assert_eq!((app.cursor_row, app.cursor_col), (0, 6));
        app.history_up();
        assert_eq!(app.input_lines, vec!["первый"]);
        app.history_down();
        assert_eq!(app.input_lines, vec!["второй", "многострочный"]);
        assert_eq!((app.cursor_row, app.cursor_col), (1, 13));
        app.history_down();
        assert_eq!(app.input_lines, vec!["черновик"]);
        assert!(app.history_idx.is_none());

        app.set_bash_mode(true);
        app.history_up();
        assert_eq!(app.input_lines, vec!["ls -la"]);
    }

    #[test]
    fn test_insert_str_normalizes_crlf_and_cr() {
        let mut app = make_test_app();
        app.insert_str("aaX");
        app.cursor_col = 2;
        app.insert_str("11\r\n22\r33");
        assert_eq!(app.input_lines, vec!["aa11", "22", "33X"]);
        assert_eq!((app.cursor_row, app.cursor_col), (2, 2));
    }

    #[test]
    fn test_extract_selected_text_single_and_multiline() {
        let rows = vec![
            SelectableRow {
                text: "Привет мир".to_string(),
                ..Default::default()
            },
            SelectableRow {
                text: "cargo test --offline".to_string(),
                ..Default::default()
            },
            SelectableRow {
                text: "Третья строка".to_string(),
                ..Default::default()
            },
        ];
        let rect = Rect::new(2, 5, 40, 3);

        // Forward single-line slice
        assert_eq!(
            extract_selected_text(&rows, rect, (2, 5), (7, 5)),
            "Привет"
        );
        // Reverse multiline slice
        assert_eq!(
            extract_selected_text(&rows, rect, (7, 7), (9, 5)),
            "мир\ncargo test --offline\nТретья"
        );
        // Out of bounds returns empty
        assert_eq!(extract_selected_text(&rows, rect, (2, 0), (5, 2)), "");
    }

    #[test]
    fn test_apply_tool_update_in_place() {
        let mut app = make_test_app();
        app.apply_tool_update(
            AgentKind::Gpt,
            ToolCallUpdate {
                call_id: "c1".to_string(),
                status: crate::types::ToolStatus::Running,
                category: crate::types::ToolCategory::Command,
                summary: "run cargo test".to_string(),
                target: Some("cargo test".to_string()),
                diff: None,
            },
        );
        assert_eq!(app.thread.messages.len(), 1);
        assert_eq!(
            app.thread.messages[0].tool_status,
            Some(crate::types::ToolStatus::Running)
        );

        app.apply_tool_update(
            AgentKind::Gpt,
            ToolCallUpdate {
                call_id: "c1".to_string(),
                status: crate::types::ToolStatus::Success,
                category: crate::types::ToolCategory::Command,
                summary: "run cargo test (ok)".to_string(),
                target: None,
                diff: None,
            },
        );
        assert_eq!(app.thread.messages.len(), 1);
        assert_eq!(app.thread.messages[0].content, "codex: run cargo test (ok)");
        assert_eq!(
            app.thread.messages[0].tool_status,
            Some(crate::types::ToolStatus::Success)
        );
        assert_eq!(
            app.thread.messages[0].tool_target.as_deref(),
            Some("cargo test")
        );
    }

    #[test]
    fn test_ctrl_c_copies_selection_without_quitting() {
        let mut app = make_test_app();
        app.feed_rect = Rect::new(1, 2, 30, 2);
        app.feed_rows = vec![
            SelectableRow {
                text: "hello duo".to_string(),
                ..Default::default()
            },
            SelectableRow {
                text: "second line".to_string(),
                ..Default::default()
            },
        ];
        app.selection = Some(TextSelection {
            target: SelectionTarget::Feed,
            start: (1, 2),
            end: (5, 2),
            active: false,
        });
        app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(!app.should_quit);
        assert!(app.selection.is_none());
        assert_eq!(app.notice.as_deref(), Some("Выделенный текст скопирован"));

        // Plain Ctrl+C with no active selection still quits
        app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(app.should_quit);
    }

    #[test]
    fn test_scroll_up_stays_anchored_on_growth_and_reattaches() {
        let mut app = make_test_app();
        app.config.smooth_scroll = false;
        app.max_scroll = 30;

        // Scroll up 6 lines -> anchored at line 24 from the top.
        app.scroll_up(6);
        assert_eq!(app.scroll_anchor_top, Some(24));
        assert!(app.is_scrolled_up());

        // Simulate streaming growth: max_scroll grows to 50, anchor stays at 24.
        app.max_scroll = 50;
        assert_eq!(app.scroll_anchor_top, Some(24));

        // Scroll down past the new bottom re-attaches auto-follow (`None`).
        app.scroll_down(30);
        assert_eq!(app.scroll_anchor_top, None);
        assert!(!app.is_scrolled_up());
    }

    #[test]
    fn test_submit_while_busy_queues_prompt_and_esc_restores_it() {
        let mut app = make_test_app();
        app.busy_label = Some("Gemini думает...".to_string());
        app.insert_str("следующий вопрос");
        app.submit_input();

        assert_eq!(app.input_lines, vec![""]);
        assert_eq!(app.queued_prompts.len(), 1);
        assert_eq!(app.queued_prompts[0].text, "следующий вопрос");

        // Esc cancels active run and restores queued prompt back into input box.
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.busy_label.is_none());
        assert!(app.queued_prompts.is_empty());
        assert_eq!(app.input_lines, vec!["следующий вопрос"]);
    }

    #[test]
    fn test_send_immediately_steers_active_turn_and_ignores_stale_events() {
        let mut app = make_test_app();
        app.mode = ChatMode::Gpt;
        app.active_agent = Some(AgentKind::Gpt);
        app.active_turn_id = 7;
        app.busy_label = Some("GPT думает...".to_string());
        app.thread
            .messages
            .push(ChatMessage::basic(MessageRole::User, "Первый запрос"));
        app.thread
            .messages
            .push(ChatMessage::basic(MessageRole::Assistant(AgentKind::Gpt), "Частичный "));
        app.streaming_msg_idx = Some(1);

        let (stx, mut srx) = mpsc::unbounded_channel();
        app.steer_tx = Some(stx);

        // Alt+I toggles Queue -> SendImmediately
        assert_eq!(app.config.busy_send_mode, BusySendMode::Queue);
        app.handle_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::ALT));
        assert_eq!(app.config.busy_send_mode, BusySendMode::SendImmediately);

        // Submit while busy in SendImmediately mode steers active turn without queuing.
        app.insert_str("Уточнение сразу");
        app.submit_input();
        assert!(app.queued_prompts.is_empty());
        let steered = srx.try_recv().expect("expected SteerMessage on steer_tx");
        assert_eq!(steered.prompt, "Уточнение сразу");
        assert_eq!(app.thread.messages.len(), 4);
        assert!(matches!(app.thread.messages[2].role, MessageRole::User));
        assert_eq!(app.thread.messages[2].content, "Уточнение сразу");
        assert!(matches!(
            app.thread.messages[3].role,
            MessageRole::Assistant(AgentKind::Gpt)
        ));
        assert_eq!(app.streaming_msg_idx, Some(3));

        // Stale events from an older turn_id are ignored cleanly.
        app.handle_app_event(AppEvent::SingleBackend(
            6,
            AgentKind::Gpt,
            BackendEvent::Error("stale cancel".into()),
        ));
        assert!(app.busy_label.is_some());
        assert_eq!(app.thread.messages.len(), 4);
    }

    #[test]
    fn test_apply_tool_update_scopes_to_current_turn_and_no_double_prefix() {
        let mut app = make_test_app();

        // Turn 1: user prompt + thought + completed assistant reply.
        app.thread
            .messages
            .push(ChatMessage::basic(MessageRole::User, "Первый вопрос"));
        app.apply_tool_update(
            AgentKind::Gemini,
            ToolCallUpdate {
                call_id: "agy-thought".into(),
                category: crate::types::ToolCategory::Thought,
                status: crate::types::ToolStatus::Thought,
                summary: "Thought for 5s (turn 1)".into(),
                target: None,
                diff: None,
            },
        );
        app.thread.messages.push(ChatMessage::basic(
            MessageRole::Assistant(AgentKind::Gemini),
            "Ответ 1",
        ));

        // Turn 2: new user prompt + live streaming slot + new tools.
        app.thread
            .messages
            .push(ChatMessage::basic(MessageRole::User, "Второй вопрос"));
        app.thread.messages.push(ChatMessage::basic(
            MessageRole::Assistant(AgentKind::Gemini),
            String::new(),
        ));
        app.streaming_msg_idx = Some(app.thread.messages.len() - 1);

        // Thought in Turn 2 has the same call_id "agy-thought" -> must NOT overwrite Turn 1!
        app.apply_tool_update(
            AgentKind::Gemini,
            ToolCallUpdate {
                call_id: "agy-thought".into(),
                category: crate::types::ToolCategory::Thought,
                status: crate::types::ToolStatus::Thought,
                summary: "Thought for 1s (turn 2)".into(),
                target: None,
                diff: None,
            },
        );
        // Empty call_id search_web -> must keep single prefix and NOT collide with another empty call_id.
        app.apply_tool_update(
            AgentKind::Gemini,
            ToolCallUpdate {
                call_id: String::new(),
                category: crate::types::ToolCategory::Other,
                status: crate::types::ToolStatus::Success,
                summary: "agy: search query one".into(),
                target: Some("query one".into()),
                diff: None,
            },
        );
        app.apply_tool_update(
            AgentKind::Gemini,
            ToolCallUpdate {
                call_id: String::new(),
                category: crate::types::ToolCategory::Other,
                status: crate::types::ToolStatus::Success,
                summary: "agy: search query two".into(),
                target: Some("query two".into()),
                diff: None,
            },
        );

        assert_eq!(app.thread.messages[1].content, "agy: Thought for 5s (turn 1)");
        assert_eq!(app.thread.messages[4].content, "agy: Thought for 1s (turn 2)");
        assert_eq!(app.thread.messages[5].content, "agy: search query one");
        assert_eq!(app.thread.messages[6].content, "agy: search query two");
        assert!(app.thread.messages[5].tool_call_id.is_none());
    }

    #[test]
    fn test_new_chat_applies_mode_and_safety_settings() {
        let mut app = make_test_app();
        app.config.default_mode = ChatMode::Gemini;
        app.config.default_safety_mode = SafetyMode::Safe;
        app.config.reset_safety_on_new_chat = true;
        app.config.new_chat_mode = NewChatModePolicy::Gpt;
        app.mode = ChatMode::Orch;
        app.safety = SafetyMode::Auto;

        app.new_chat();
        assert_eq!(app.mode, ChatMode::Gpt);
        assert_eq!(app.safety, SafetyMode::Safe);

        // KeepCurrent preserves current mode, and reset_safety=false preserves current safety.
        app.config.new_chat_mode = NewChatModePolicy::KeepCurrent;
        app.config.reset_safety_on_new_chat = false;
        app.mode = ChatMode::Orch;
        app.safety = SafetyMode::Plan;

        app.new_chat();
        assert_eq!(app.mode, ChatMode::Orch);
        assert_eq!(app.safety, SafetyMode::Plan);

        // UseDefault restores config.default_mode (or last_used_mode if remember_last_mode).
        app.config.new_chat_mode = NewChatModePolicy::UseDefault;
        app.config.default_mode = ChatMode::Gemini;
        app.new_chat();
        assert_eq!(app.mode, ChatMode::Gemini);
    }

    #[test]
    fn test_settings_modal_cancel_and_reset() {
        let mut app = make_test_app();
        app.base_config.scroll_lines_per_tick = 3;
        app.config.scroll_lines_per_tick = 3;
        app.settings_modal.open_with(&app.base_config);
        app.settings_modal.set_tab(SettingsTab::Interface);
        app.settings_modal.selected = 3; // scroll_lines_per_tick

        app.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert_eq!(app.config.scroll_lines_per_tick, 4);

        // Esc rolls back changes
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(!app.settings_modal.open);
        assert_eq!(app.config.scroll_lines_per_tick, 3);

        // 'r' resets to AppConfig::default()
        app.base_config.scroll_lines_per_tick = 7;
        app.config.scroll_lines_per_tick = 7;
        app.settings_modal.open_with(&app.base_config);
        app.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
        assert_eq!(app.config.scroll_lines_per_tick, 3);
    }

    #[test]
    fn test_sync_history_from_thread_promotes_chat_messages_to_top() {
        let mut app = make_test_app();
        app.global_prompt_history = vec![
            "старый глобальный запрос".to_string(),
            "первое сообщение чата".to_string(),
        ];
        app.thread.messages = vec![
            ChatMessage::basic(MessageRole::User, "первое сообщение чата"),
            ChatMessage::basic(MessageRole::Assistant(AgentKind::Gemini), "ответ"),
            ChatMessage::basic(MessageRole::User, "последнее сообщение чата"),
        ];
        app.sync_history_from_thread();

        // First Up press selects the last user message of this chat
        app.history_up();
        assert_eq!(app.input_lines, vec!["последнее сообщение чата"]);
        // Second Up press selects the earlier user message of this chat (promoted without duplicate)
        app.history_up();
        assert_eq!(app.input_lines, vec!["первое сообщение чата"]);
        // Third Up press reaches global persistent history
        app.history_up();
        assert_eq!(app.input_lines, vec!["старый глобальный запрос"]);
    }

    #[test]
    fn test_smooth_scroll_step_eases_and_reattaches() {
        let mut app = make_test_app();
        app.config.smooth_scroll = true;
        app.max_scroll = 60;

        app.scroll_up(30);
        assert_eq!(app.scroll_anim_target, Some(30));
        let first_top = app.scroll_anchor_top.expect("should step away from bottom");
        assert!(first_top < 60 && first_top > 30, "first step {first_top} should ease toward 30");

        for _ in 0..40 {
            app.step_smooth_scroll();
            if app.scroll_anim_target.is_none() {
                break;
            }
        }
        assert_eq!(app.scroll_anim_target, None);
        assert_eq!(app.scroll_anchor_top, Some(30));

        // Scroll back down to the bottom and ensure smooth reattach to None.
        app.scroll_down(30);
        for _ in 0..40 {
            app.step_smooth_scroll();
            if app.scroll_anim_target.is_none() {
                break;
            }
        }
        assert_eq!(app.scroll_anim_target, None);
        assert_eq!(app.scroll_anchor_top, None);
        assert!(!app.is_scrolled_up());
    }

    #[test]
    fn test_keymap_profile_ctrl_f_search_vs_readline() {
        let mut app = make_test_app();
        app.config.keymap_profile = KeymapProfile::Standard;
        app.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
        assert!(app.search_active);
        assert!(app.search_typing);

        app.close_search();
        app.config.keymap_profile = KeymapProfile::Readline;
        app.insert_str("abc");
        app.cursor_col = 0;
        app.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
        assert!(!app.search_active);
        assert_eq!(app.cursor_col, 1);

        // Ctrl+/ opens search in Readline profile
        app.handle_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::CONTROL));
        assert!(app.search_active);
        app.close_search();

        // '?' opens keys modal when input is empty
        app.input_lines = vec![String::new()];
        app.cursor_col = 0;
        app.handle_key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
        assert!(app.keys_modal.open);
        app.keys_modal.open = false;

        // Custom keybind overrides action shortcut
        app.config.custom_keybinds.insert("diff".into(), "F6".into());
        app.handle_key(KeyEvent::new(KeyCode::F(6), KeyModifiers::NONE));
        assert!(app.diff_modal.open);
    }

    #[test]
    fn test_fork_and_search_navigation() {
        let mut app = make_test_app();
        let orig_id = app.thread.id.clone();
        app.thread.agy_session_id = Some("agy-123".into());
        app.thread.messages.push(ChatMessage::basic(MessageRole::User, "hello world"));
        app.thread
            .messages
            .push(ChatMessage::basic(MessageRole::Assistant(AgentKind::Gemini), "reply one"));

        app.handle_slash_command("/fork My Branch");
        assert_ne!(app.thread.id, orig_id);
        assert_eq!(app.thread.title, "My Branch");
        assert!(app.thread.agy_session_id.is_none());
        // Original 2 messages + system fork notice
        assert_eq!(app.thread.messages.len(), 3);

        // Search navigation (n / N)
        app.max_scroll = 100;
        app.feed_rect = Rect::new(0, 0, 80, 20);
        app.search_active = true;
        app.search_typing = false;
        app.search_query = "hello".into();
        app.search_matches = vec![15, 70];
        app.search_current = 0;

        app.handle_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
        assert_eq!(app.search_current, 1);
        assert_eq!(app.scroll_anchor_top, Some(60));

        app.handle_key(KeyEvent::new(KeyCode::Char('N'), KeyModifiers::SHIFT));
        assert_eq!(app.search_current, 0);
        assert_eq!(app.scroll_anchor_top, Some(5));
    }

    #[test]
    fn test_extract_selected_text_unwraps_soft_wraps_and_preserves_hard_breaks() {
        let rows = vec![
            SelectableRow {
                text: "> Первый длинный абзац".to_string(),
                join_prev: RowWrapJoin::Newline,
                cont_prefix_cols: 0,
                lead_skip_cols: 2,
            },
            SelectableRow {
                text: "  перенесённый по ширине".to_string(),
                join_prev: RowWrapJoin::SoftSpace,
                cont_prefix_cols: 2,
                lead_skip_cols: 2,
            },
            SelectableRow {
                text: "  и https://example.com/path/to/".to_string(),
                join_prev: RowWrapJoin::SoftSpace,
                cont_prefix_cols: 2,
                lead_skip_cols: 2,
            },
            SelectableRow {
                text: "  resource.txt".to_string(),
                join_prev: RowWrapJoin::SoftDirect,
                cont_prefix_cols: 2,
                lead_skip_cols: 2,
            },
            SelectableRow {
                text: String::new(),
                join_prev: RowWrapJoin::Newline,
                cont_prefix_cols: 0,
                lead_skip_cols: 0,
            },
            SelectableRow {
                text: "Второй абзац.".to_string(),
                join_prev: RowWrapJoin::Newline,
                cont_prefix_cols: 0,
                lead_skip_cols: 0,
            },
        ];
        let rect = Rect::new(0, 0, 40, 6);
        let copied = extract_selected_text(&rows, rect, (0, 0), (20, 5));
        assert_eq!(
            copied,
            "Первый длинный абзац перенесённый по ширине и https://example.com/path/to/resource.txt\n\nВторой абзац."
        );
    }

    #[test]
    fn test_input_mouse_and_keyboard_selection_copy() {
        let mut app = make_test_app();
        app.insert_str("нужно реализовать\nотправление");
        // Cursor is at (1, 11). Shift+Home selects "отправление" on row 1.
        app.handle_key(KeyEvent::new(KeyCode::Home, KeyModifiers::SHIFT));
        assert_eq!(app.extract_input_selection().as_deref(), Some("отправление"));

        // Ctrl+C copies input selection without quitting!
        app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(!app.should_quit);
        assert!(app.input_sel_anchor.is_none());
        assert_eq!(app.notice.as_deref(), Some("Выделенный текст скопирован"));

        // Alt+A selects all lines, typing replaces selection cleanly.
        app.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::ALT));
        assert_eq!(
            app.extract_input_selection().as_deref(),
            Some("нужно реализовать\nотправление")
        );
        app.handle_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE));
        assert_eq!(app.input_lines, vec!["z"]);

        // Soft-wrapped input mouse selection unwraps properly via input_rect + input_rows.
        app.input_rect = Rect::new(1, 20, 30, 2);
        app.input_rows = vec![
            SelectableRow {
                text: "> нужно".to_string(),
                join_prev: RowWrapJoin::Newline,
                cont_prefix_cols: 0,
                lead_skip_cols: 2,
            },
            SelectableRow {
                text: "  реализовать".to_string(),
                join_prev: RowWrapJoin::SoftSpace,
                cont_prefix_cols: 2,
                lead_skip_cols: 2,
            },
        ];
        app.selection = Some(TextSelection {
            target: SelectionTarget::Input,
            start: (1, 20),
            end: (16, 21),
            active: false,
        });
        let extracted = app.extract_current_mouse_selection(app.selection.unwrap());
        assert_eq!(extracted, "нужно реализовать");
    }

    #[test]
    fn global_shortcut_precedes_modal_and_chat_list_captures_escape() {
        let mut app = make_test_app();
        app.chat_list.open = true;
        app.chat_list.renaming = true;
        app.model_picker.open = true;
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(!app.chat_list.renaming);
        assert!(app.chat_list.open && app.model_picker.open);
        app.handle_key(KeyEvent::new(KeyCode::Char('й'), KeyModifiers::CONTROL));
        assert!(app.should_quit);
    }
}
