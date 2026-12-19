use crate::app::state::{
    AgentRuntimeState, App, InputState, ModalState, ScrollState, SearchState, SelectionState,
};
use crate::complete::CompletionState;
use crate::config::AppConfig;
use crate::theme::Theme;
use crate::types::{ChatMode, DuoThread, OrchDirection, QuotaInfo, SafetyMode};
use crate::ui::chat_list::ChatListState;
use crate::ui::diff_modal::DiffModalState;
use crate::ui::keys_modal::KeysModalState;
use crate::ui::model_picker::ModelPickerState;
use crate::ui::settings_modal::SettingsModalState;
use crate::ui::theme_picker::ThemePickerState;
use crate::ui::usage_modal::UsageModalState;
use crate::ui::MarkdownRenderCache;
use ratatui::layout::Rect;
use tokio::sync::mpsc;

pub(super) fn make_test_app() -> App {
    let (tx, _rx) = mpsc::unbounded_channel();
    App {
        config: AppConfig::default(),
        base_config: AppConfig::default(),
        active_project_config: None,
        theme: Theme::default(),
        thread: DuoThread::new("/tmp".to_string()),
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
            model_picker: ModelPickerState::default(),
            usage_modal: UsageModalState::default(),
            theme_picker: ThemePickerState::default(),
            settings_modal: SettingsModalState::default(),
            diff_modal: DiffModalState::default(),
            keys_modal: KeysModalState::default(),
        },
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
        selection: SelectionState::default(),
        search: SearchState::default(),
        skills: Vec::new(),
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
        needs_redraw: true,
        last_dot_hover: false,
        should_quit: false,
        tx,
        save_tx: None,
        save_task: None,
    }
}
