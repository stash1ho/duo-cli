use crate::types::{ChatMode, OrchDirection, SafetyMode, ThreadKind};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ChatScope {
    #[default]
    CurrentDir,
    AllPc,
}

impl ChatScope {
    pub fn toggle(&self) -> Self {
        match self {
            ChatScope::CurrentDir => ChatScope::AllPc,
            ChatScope::AllPc => ChatScope::CurrentDir,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            ChatScope::CurrentDir => "Текущая папка",
            ChatScope::AllPc => "Все на ПК",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ChatKindFilter {
    #[default]
    All,
    Mix,
    Gemini,
    ChatGpt,
}

impl ChatKindFilter {
    pub fn next(&self) -> Self {
        match self {
            ChatKindFilter::All => ChatKindFilter::Mix,
            ChatKindFilter::Mix => ChatKindFilter::Gemini,
            ChatKindFilter::Gemini => ChatKindFilter::ChatGpt,
            ChatKindFilter::ChatGpt => ChatKindFilter::All,
        }
    }

    pub fn prev(&self) -> Self {
        match self {
            ChatKindFilter::All => ChatKindFilter::ChatGpt,
            ChatKindFilter::Mix => ChatKindFilter::All,
            ChatKindFilter::Gemini => ChatKindFilter::Mix,
            ChatKindFilter::ChatGpt => ChatKindFilter::Gemini,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            ChatKindFilter::All => "Все",
            ChatKindFilter::Mix => "MIX",
            ChatKindFilter::Gemini => "Gemini",
            ChatKindFilter::ChatGpt => "ChatGPT",
        }
    }

    pub fn matches(&self, kind: ThreadKind) -> bool {
        match self {
            ChatKindFilter::All => true,
            ChatKindFilter::Mix => kind == ThreadKind::Mix,
            ChatKindFilter::Gemini => kind == ThreadKind::Agy,
            ChatKindFilter::ChatGpt => kind == ThreadKind::Gpt,
        }
    }
}

/// Preset hotkey layout profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum KeymapProfile {
    #[default]
    Standard,
    Readline,
    VimLite,
}

impl KeymapProfile {
    #[allow(dead_code)]
    pub fn label(&self) -> &'static str {
        match self {
            Self::Standard => "Standard (Ctrl+F поиск, Ctrl+D diff)",
            Self::Readline => "Readline (Ctrl+F/D курсор, Ctrl+/ поиск)",
            Self::VimLite => "VimLite (Standard + Alt+J/K скролл)",
        }
    }

    pub fn short_label(&self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::Readline => "Readline",
            Self::VimLite => "VimLite",
        }
    }

    pub fn cycle(&self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Standard, true) | (Self::VimLite, false) => Self::Readline,
            (Self::Readline, true) | (Self::Standard, false) => Self::VimLite,
            (Self::VimLite, true) | (Self::Readline, false) => Self::Standard,
        }
    }
}

/// Optional per-project overrides loaded from `.duo.toml`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectConfig {
    pub default_mode: Option<ChatMode>,
    pub default_safety_mode: Option<SafetyMode>,
    pub default_orch_direction: Option<OrchDirection>,
    pub agy_model: Option<String>,
    pub agy_effort: Option<String>,
    pub agy_orch_planner_model: Option<String>,
    pub agy_orch_planner_effort: Option<String>,
    pub agy_orch_executor_model: Option<String>,
    pub agy_orch_executor_effort: Option<String>,
    pub codex_model: Option<String>,
    pub codex_effort: Option<String>,
    pub max_orch_iterations: Option<usize>,
    pub confirm_orch_plan: Option<bool>,
    pub handoff_enabled: Option<bool>,
    pub handoff_max_messages: Option<usize>,
    pub bash_shell: Option<String>,
    pub bash_max_output_kb: Option<usize>,
    pub smooth_scroll: Option<bool>,
    pub busy_send_mode: Option<BusySendMode>,
}

/// What happens when submitting a message while an agent is already generating a response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BusySendMode {
    #[default]
    Queue,
    SendImmediately,
}

impl BusySendMode {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Queue => "Queue (в очередь)",
            Self::SendImmediately => "Send Immediately (сразу)",
        }
    }

    pub fn short_label(&self) -> &'static str {
        match self {
            Self::Queue => "очередь",
            Self::SendImmediately => "сразу",
        }
    }

    pub fn toggle(&self) -> Self {
        match self {
            Self::Queue => Self::SendImmediately,
            Self::SendImmediately => Self::Queue,
        }
    }
}

/// What `duo` opens on startup when launched without `-c` or `-r`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum StartupAction {
    #[default]
    NewChat,
    ContinueLast,
    OpenChats,
}

impl StartupAction {
    pub fn label(&self) -> &'static str {
        match self {
            Self::NewChat => "Новый чат",
            Self::ContinueLast => "Последний чат в папке",
            Self::OpenChats => "Список чатов (/chats)",
        }
    }

    pub fn cycle(&self, forward: bool) -> Self {
        match (self, forward) {
            (Self::NewChat, true) | (Self::OpenChats, false) => Self::ContinueLast,
            (Self::ContinueLast, true) | (Self::NewChat, false) => Self::OpenChats,
            (Self::OpenChats, true) | (Self::ContinueLast, false) => Self::NewChat,
        }
    }
}

/// Which mode becomes active when creating a new chat (`Ctrl+N` / `/new`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum NewChatModePolicy {
    #[default]
    UseDefault,
    KeepCurrent,
    Gemini,
    Gpt,
    Orch,
}

impl NewChatModePolicy {
    pub fn label(&self) -> &'static str {
        match self {
            Self::UseDefault => "Как при запуске (дефолтный)",
            Self::KeepCurrent => "Оставлять текущий",
            Self::Gemini => "Всегда Gemini",
            Self::Gpt => "Всегда GPT",
            Self::Orch => "Всегда Orch",
        }
    }

    pub fn cycle(&self, forward: bool) -> Self {
        const ALL: [NewChatModePolicy; 5] = [
            NewChatModePolicy::UseDefault,
            NewChatModePolicy::KeepCurrent,
            NewChatModePolicy::Gemini,
            NewChatModePolicy::Gpt,
            NewChatModePolicy::Orch,
        ];
        let idx = ALL.iter().position(|x| x == self).unwrap_or(0);
        let next = if forward {
            (idx + 1) % ALL.len()
        } else if idx == 0 {
            ALL.len() - 1
        } else {
            idx - 1
        };
        ALL[next]
    }
}

/// Behavior of the live `tasks` checklist above the prompt box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TasksPanelBehavior {
    #[default]
    Expanded,
    Collapsed,
    AutoHideAfterTurn,
}

impl TasksPanelBehavior {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Expanded => "Развёрнута",
            Self::Collapsed => "Свёрнута по умолчанию",
            Self::AutoHideAfterTurn => "Скрывать после ответа",
        }
    }

    pub fn cycle(&self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Expanded, true) | (Self::AutoHideAfterTurn, false) => Self::Collapsed,
            (Self::Collapsed, true) | (Self::Expanded, false) => Self::AutoHideAfterTurn,
            (Self::AutoHideAfterTurn, true) | (Self::Collapsed, false) => Self::Expanded,
        }
    }
}

/// Mouse click mode for links in chat messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum LinkClickMode {
    #[default]
    CtrlClick,
    PlainClick,
}

impl LinkClickMode {
    pub fn label(&self) -> &'static str {
        match self {
            Self::CtrlClick => "Только Ctrl+клик",
            Self::PlainClick => "Обычный клик",
        }
    }

    pub fn cycle(&self, _forward: bool) -> Self {
        match self {
            Self::CtrlClick => Self::PlainClick,
            Self::PlainClick => Self::CtrlClick,
        }
    }
}
