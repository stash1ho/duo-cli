use crate::app::state::{
    AgentRuntimeState, App, InputState, ModalState, NoticeState, ScrollState, SearchState,
    SelectionState, TrackedThread, ViewportState,
};
use crate::complete::CompletionState;
use crate::config::AppConfig;
use crate::store::{HistoryStore, StorePaths};
use crate::theme::Theme;
use crate::types::{ChatMode, DuoThread, OrchDirection, QuotaInfo, SafetyMode};
use crate::ui::chat_list::ChatListState;
use crate::ui::command_palette::CommandPaletteState;
use crate::ui::diff_modal::DiffModalState;
use crate::ui::keys_modal::KeysModalState;
use crate::ui::model_picker::ModelPickerState;
use crate::ui::settings_modal::SettingsModalState;
use crate::ui::theme_picker::ThemePickerState;
use crate::ui::usage_modal::UsageModalState;
use tokio::sync::mpsc;

pub(super) fn make_test_app() -> App {
    let dir = std::env::temp_dir().join(format!("duo-test-app-{}", uuid::Uuid::new_v4()));
    let (app, _rx) = make_test_app_with_history(HistoryStore::new_sync(StorePaths::in_dir(&dir)));
    app
}

pub(super) fn make_test_app_with_history(
    history: HistoryStore,
) -> (App, mpsc::UnboundedReceiver<crate::app::state::AppEvent>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let app = App {
        config: AppConfig::default(),
        base_config: AppConfig::default(),
        active_project_config: None,
        theme: Theme::default(),
        thread: TrackedThread::new(DuoThread::new("/tmp".to_string())),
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
        expanded_tool_groups: std::collections::HashMap::new(),
        tool_groups_ui_rev: 0,
        focused_tool_group: None,
        tasks: Vec::new(),
        tasks_expanded: true,
        viewport: ViewportState::default(),
        selection: SelectionState::default(),
        search: SearchState::default(),
        skills: Vec::new(),
        notice: NoticeState::default(),
        recent_actions: std::collections::VecDeque::new(),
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
