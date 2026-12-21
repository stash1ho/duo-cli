use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Supported underlying CLI agents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AgentKind {
    Gemini,
    Gpt,
}

impl AgentKind {
    pub fn label(&self) -> &'static str {
        match self {
            AgentKind::Gemini => "Gemini",
            AgentKind::Gpt => "GPT",
        }
    }

    pub fn cli_name(&self) -> &'static str {
        match self {
            AgentKind::Gemini => "agy",
            AgentKind::Gpt => "codex",
        }
    }

    pub fn other(&self) -> Self {
        match self {
            AgentKind::Gemini => AgentKind::Gpt,
            AgentKind::Gpt => AgentKind::Gemini,
        }
    }
}

/// Active interaction mode in the chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChatMode {
    Gemini,
    Gpt,
    Orch,
}

impl ChatMode {
    pub fn next(&self) -> Self {
        match self {
            ChatMode::Gemini => ChatMode::Gpt,
            ChatMode::Gpt => ChatMode::Orch,
            ChatMode::Orch => ChatMode::Gemini,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            ChatMode::Gemini => "Gemini",
            ChatMode::Gpt => "GPT",
            ChatMode::Orch => "Orch",
        }
    }
}

/// Direction of orchestration: who plans/reviews and who executes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrchDirection {
    GeminiToGpt,
    GptToGemini,
}

impl OrchDirection {
    pub fn planner(&self) -> AgentKind {
        match self {
            OrchDirection::GeminiToGpt => AgentKind::Gemini,
            OrchDirection::GptToGemini => AgentKind::Gpt,
        }
    }

    pub fn worker(&self) -> AgentKind {
        match self {
            OrchDirection::GeminiToGpt => AgentKind::Gpt,
            OrchDirection::GptToGemini => AgentKind::Gemini,
        }
    }

    pub fn toggle(&self) -> Self {
        match self {
            OrchDirection::GeminiToGpt => OrchDirection::GptToGemini,
            OrchDirection::GptToGemini => OrchDirection::GeminiToGpt,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            OrchDirection::GeminiToGpt => "Gemini → GPT",
            OrchDirection::GptToGemini => "GPT → Gemini",
        }
    }
}

/// Execution / permission safety mode passed down to agy and codex.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SafetyMode {
    Plan,
    Safe,
    Auto,
}

impl SafetyMode {
    pub fn next(&self) -> Self {
        match self {
            SafetyMode::Plan => SafetyMode::Safe,
            SafetyMode::Safe => SafetyMode::Auto,
            SafetyMode::Auto => SafetyMode::Plan,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            SafetyMode::Plan => "Plan",
            SafetyMode::Safe => "Safe",
            SafetyMode::Auto => "Auto",
        }
    }

    pub fn agy_mode_flag(&self) -> &'static str {
        match self {
            SafetyMode::Plan => "plan",
            SafetyMode::Safe => "accept-edits",
            SafetyMode::Auto => "auto",
        }
    }
}

/// Role of a message inside the unified chat feed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MessageRole {
    User,
    Assistant(AgentKind),
    OrchStep {
        from: AgentKind,
        to: AgentKind,
        phase: String,
    },
    Tool(AgentKind),
    Bash {
        command: String,
        exit_code: Option<i32>,
    },
    System,
}

/// Execution state of an individual tool or reasoning step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ToolStatus {
    Running,
    Success,
    Error,
    Cancelled,
    Thought,
}

/// High-level grouping category for tool activity feed collapsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ToolCategory {
    Explore,
    Command,
    Edit,
    Thought,
    Other,
}

/// Execution state for live checklist items (`tasks` panel).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskStatus {
    Pending,
    InProgress,
    Done,
    Failed,
    Skipped,
}

/// A single task checklist item rendered above the prompt input box.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskStep {
    pub title: String,
    pub status: TaskStatus,
}

/// Structured live tool call update emitted by AGY / Codex backends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCallUpdate {
    pub call_id: String,
    pub category: ToolCategory,
    pub status: ToolStatus,
    pub summary: String,
    pub target: Option<String>,
    pub diff: Option<String>,
    pub tool_name: Option<String>,
    pub command: Option<String>,
    pub files: Vec<String>,
    pub output: Option<String>,
    pub error: Option<String>,
}

/// A single rendered message in a DuoThread.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: String,
    pub timestamp: DateTime<Utc>,
    pub role: MessageRole,
    pub content: String,
    pub model: Option<String>,
    #[serde(default)]
    pub tokens_per_sec: Option<f32>,
    #[serde(default)]
    pub response_secs: Option<f32>,
    #[serde(default)]
    pub images: Vec<String>,
    #[serde(default)]
    pub tool_call_id: Option<String>,
    #[serde(default)]
    pub tool_status: Option<ToolStatus>,
    #[serde(default)]
    pub tool_category: Option<ToolCategory>,
    #[serde(default)]
    pub tool_target: Option<String>,
    #[serde(default)]
    pub tool_diff: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_command: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_error: Option<String>,
}

impl ChatMessage {
    pub fn basic(role: MessageRole, content: impl Into<String>) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            timestamp: Utc::now(),
            role,
            content: content.into(),
            model: None,
            tokens_per_sec: None,
            response_secs: None,
            images: Vec::new(),
            tool_call_id: None,
            tool_status: None,
            tool_category: None,
            tool_target: None,
            tool_diff: None,
            turn_id: None,
            item_id: None,
            tool_name: None,
            tool_command: None,
            tool_files: Vec::new(),
            tool_output: None,
            tool_error: None,
        }
    }
}

/// Source/composition badge for the unified history list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThreadKind {
    Agy,
    Gpt,
    Mix,
}

impl ThreadKind {
    pub fn badge(&self) -> &'static str {
        match self {
            ThreadKind::Agy => "AGY",
            ThreadKind::Gpt => "GPT",
            ThreadKind::Mix => "MIX",
        }
    }
}

/// Unified persisted conversation linking optional native AGY and Codex session IDs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuoThread {
    pub id: String,
    pub title: String,
    pub workspace: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub agy_session_id: Option<String>,
    pub codex_session_id: Option<String>,
    pub messages: Vec<ChatMessage>,
    pub last_synced_agy_idx: usize,
    pub last_synced_codex_idx: usize,
    #[serde(default)]
    pub pinned: bool,
}

impl DuoThread {
    pub fn new(workspace: String) -> Self {
        let now = Utc::now();
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            title: "Новый чат".to_string(),
            workspace,
            created_at: now,
            updated_at: now,
            agy_session_id: None,
            codex_session_id: None,
            messages: Vec::new(),
            last_synced_agy_idx: 0,
            last_synced_codex_idx: 0,
            pinned: false,
        }
    }

    pub fn kind(&self) -> ThreadKind {
        match (&self.agy_session_id, &self.codex_session_id) {
            (Some(_), Some(_)) => ThreadKind::Mix,
            (Some(_), None) => ThreadKind::Agy,
            (None, Some(_)) => ThreadKind::Gpt,
            (None, None) => ThreadKind::Mix,
        }
    }
}

/// Entry shown in the unified `/chats` modal.
#[derive(Debug, Clone)]
pub struct ChatListEntry {
    pub id: String,
    pub title: String,
    pub updated_at: String,
    pub sort_ts: i64,
    pub kind: ThreadKind,
    pub agy_id: Option<String>,
    pub codex_id: Option<String>,
    pub duo_thread_id: Option<String>,
    pub workspaces: Vec<String>,
    pub pinned: bool,
}

/// Selectable model entry for AGY or Codex.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelOption {
    pub id: String,
    pub display_name: String,
    pub efforts: Vec<String>,
    pub default_effort: String,
}

/// Subscription quota & token telemetry displayed in the bottom status bar.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct QuotaInfo {
    pub codex_5h_used: Option<f64>,
    pub codex_5h_reset: Option<i64>,
    pub codex_7d_used: Option<f64>,
    pub codex_7d_reset: Option<i64>,
    pub codex_plan: Option<String>,
    pub agy_session_in: u64,
    pub agy_session_out: u64,
    pub agy_status: String,
    pub agy_5h_tokens: u64,
    pub agy_5h_turns: u64,
    pub agy_7d_tokens: u64,
    pub agy_7d_turns: u64,
    pub agy_5h_gemini_tokens: u64,
    pub agy_5h_claude_tokens: u64,
    pub agy_7d_gemini_tokens: u64,
    pub agy_7d_claude_tokens: u64,
    pub agy_gemini_5h_rem: Option<f64>,
    pub agy_gemini_5h_reset: Option<i64>,
    pub agy_gemini_7d_rem: Option<f64>,
    pub agy_gemini_7d_reset: Option<i64>,
    pub agy_claude_5h_rem: Option<f64>,
    pub agy_claude_5h_reset: Option<i64>,
    pub agy_claude_7d_rem: Option<f64>,
    pub agy_claude_7d_reset: Option<i64>,
    pub updated_at: Option<String>,
}

/// Single selectable option in a Safe-mode tool permission prompt.
#[derive(Debug, Clone)]
pub struct PermissionOption {
    pub id: String,
    pub label: String,
    pub is_allow: bool,
}

/// Interactive permission prompt raised by `agy acp` or `codex app-server`.
#[derive(Debug)]
pub struct PermissionRequest {
    pub agent: AgentKind,
    pub title: String,
    pub detail: String,
    pub options: Vec<PermissionOption>,
    pub responder: tokio::sync::oneshot::Sender<Option<String>>,
}

/// Option inside an interactive agent question.
#[derive(Debug, Clone)]
pub struct QuestionOption {
    pub label: String,
    pub description: String,
}

/// A single structured question emitted by `ask_question` or `requestUserInput`.
#[derive(Debug, Clone)]
pub struct QuestionItem {
    pub id: String,
    pub header: String,
    pub prompt: String,
    pub options: Vec<QuestionOption>,
    pub multi_select: bool,
}

/// User answer for one `QuestionItem`.
#[derive(Debug, Clone)]
pub struct QuestionAnswer {
    pub id: String,
    pub answers: Vec<String>,
}

/// Interactive user question request (`responder` is `Some` for Codex RPC, `None` for AGY ACP).
#[derive(Debug)]
pub struct QuestionRequest {
    pub agent: AgentKind,
    pub questions: Vec<QuestionItem>,
    pub responder: Option<tokio::sync::oneshot::Sender<Option<Vec<QuestionAnswer>>>>,
}

/// Mid-turn user message sent immediately while an agent turn is active ("Send Immediately" / steer).
#[derive(Debug, Clone)]
pub struct SteerMessage {
    pub prompt: String,
    pub images: Vec<String>,
}

/// Streaming events emitted by `agy` / `codex` backend runners.
#[derive(Debug)]
pub enum BackendEvent {
    SessionId(AgentKind, String),
    PromptSent,
    SteerApplied(String),
    SteerFallback(SteerMessage),
    TextItemBoundary(String),
    TextDelta(String),
    ToolUpdate(ToolCallUpdate),
    TasksUpdated(Vec<TaskStep>),
    Usage {
        agent: AgentKind,
        input: u64,
        output: u64,
        visible_output: u64,
        cumulative: bool,
    },
    RateLimits {
        codex_5h_used: Option<f64>,
        codex_5h_reset: Option<i64>,
        codex_7d_used: Option<f64>,
        codex_7d_reset: Option<i64>,
    },
    RequestPermission(PermissionRequest),
    RequestQuestion(QuestionRequest),
    Done {
        final_text: String,
    },
    Error(String),
}

/// Truncate a string safely at UTF-8 character boundaries.
pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    if max_chars <= 1 {
        return s.chars().take(max_chars).collect();
    }
    let mut out: String = s.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

/// Decode percent-encoded UTF-8 sequences (e.g. `file://` URIs) lossily.
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
