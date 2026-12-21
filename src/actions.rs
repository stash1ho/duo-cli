use crate::config::KeymapProfile;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActionId {
    CommandPalette,
    OpenChats,
    NewChat,
    ClearChat,
    ForkChat,
    ExportChat,
    OpenModels,
    CycleChatMode,
    ModeGemini,
    ModeGpt,
    ModeOrch,
    ToggleOrchDir,
    CycleSafety,
    ToggleSendMode,
    OpenSearch,
    OpenDiff,
    ToggleTasks,
    ToggleTools,
    ToggleBash,
    PasteClipboard,
    CopyLastReply,
    ClearAttachments,
    OpenUsage,
    OpenTheme,
    OpenSettings,
    OpenKeys,
    ToggleCompactUi,
    ScrollToBottom,
    CancelOrStop,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActionCategory {
    Navigation,
    Chat,
    ModelsAndModes,
    ToolsAndView,
    Interface,
    System,
}

impl ActionCategory {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Navigation => "Навигация",
            Self::Chat => "Диалог",
            Self::ModelsAndModes => "Модели и режимы",
            Self::ToolsAndView => "Инструменты",
            Self::Interface => "Интерфейс",
            Self::System => "Система",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Navigation => "Навиг.",
            Self::Chat => "Чат",
            Self::ModelsAndModes => "Модели",
            Self::ToolsAndView => "Инстр.",
            Self::Interface => "Вид",
            Self::System => "Сист.",
        }
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActionContext {
    Global,
    NormalInput,
    Streaming,
    QueueActive,
    Selection,
    Search,
    Bash,
    Modal,
    Overlay,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
pub struct ActionSpec {
    pub id: ActionId,
    pub config_key: &'static str,
    pub title: &'static str,
    pub title_en: &'static str,
    pub description: &'static str,
    pub keywords: &'static str,
    pub category: ActionCategory,
    pub slash_command: Option<&'static str>,
    pub contexts: &'static [ActionContext],
    pub rebindable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionAvailability {
    Enabled,
    Disabled(&'static str),
}

impl ActionAvailability {
    pub fn is_enabled(self) -> bool {
        matches!(self, Self::Enabled)
    }

    pub fn disabled_reason(self) -> Option<&'static str> {
        match self {
            Self::Enabled => None,
            Self::Disabled(reason) => Some(reason),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ActionContextSnapshot {
    pub is_busy: bool,
    pub has_messages: bool,
    pub has_assistant_reply: bool,
    pub has_tasks: bool,
    pub has_attachments: bool,
    pub is_orch_mode: bool,
    pub is_scrolled_up: bool,
    pub bash_mode: bool,
    pub has_queued: bool,
}

pub fn action_availability(id: ActionId, ctx: &ActionContextSnapshot) -> ActionAvailability {
    match id {
        ActionId::ClearChat => {
            if ctx.is_busy {
                ActionAvailability::Disabled("Идёт генерация ответа")
            } else if !ctx.has_messages {
                ActionAvailability::Disabled("Текущий чат уже пуст")
            } else {
                ActionAvailability::Enabled
            }
        }
        ActionId::ForkChat => {
            if ctx.is_busy {
                ActionAvailability::Disabled("Дождитесь ответа или нажмите Esc")
            } else if !ctx.has_messages {
                ActionAvailability::Disabled("Нет сообщений для ветвления")
            } else {
                ActionAvailability::Enabled
            }
        }
        ActionId::ExportChat => {
            if !ctx.has_messages {
                ActionAvailability::Disabled("Нечего экспортировать: чат пуст")
            } else {
                ActionAvailability::Enabled
            }
        }
        ActionId::CycleChatMode | ActionId::ModeGemini | ActionId::ModeGpt | ActionId::ModeOrch => {
            if ctx.is_busy {
                ActionAvailability::Disabled("Дождитесь завершения активного хода")
            } else {
                ActionAvailability::Enabled
            }
        }
        ActionId::ToggleOrchDir => {
            if !ctx.is_orch_mode {
                ActionAvailability::Disabled("Доступно в режиме оркестратора (/orch)")
            } else {
                ActionAvailability::Enabled
            }
        }
        ActionId::CopyLastReply => {
            if !ctx.has_assistant_reply {
                ActionAvailability::Disabled("В чате ещё нет ответа модели")
            } else {
                ActionAvailability::Enabled
            }
        }
        ActionId::ClearAttachments => {
            if !ctx.has_attachments {
                ActionAvailability::Disabled("Нет прикреплённых изображений")
            } else {
                ActionAvailability::Enabled
            }
        }
        ActionId::ToggleTasks => {
            if !ctx.has_tasks {
                ActionAvailability::Disabled("Нет активного списка шагов")
            } else {
                ActionAvailability::Enabled
            }
        }
        ActionId::ScrollToBottom => {
            if !ctx.is_scrolled_up {
                ActionAvailability::Disabled("Лента уже внизу")
            } else {
                ActionAvailability::Enabled
            }
        }
        ActionId::CancelOrStop => {
            if ctx.is_busy || ctx.bash_mode || ctx.has_queued {
                ActionAvailability::Enabled
            } else {
                ActionAvailability::Disabled("Сейчас нет активной генерации")
            }
        }
        _ => ActionAvailability::Enabled,
    }
}

const CTX_GLOBAL: &[ActionContext] = &[ActionContext::Global];
const CTX_MAIN: &[ActionContext] = &[ActionContext::NormalInput, ActionContext::Streaming];
const CTX_IDLE: &[ActionContext] = &[ActionContext::NormalInput];
const CTX_ORCH: &[ActionContext] = &[ActionContext::NormalInput, ActionContext::Streaming];
const CTX_CANCEL: &[ActionContext] = &[
    ActionContext::Streaming,
    ActionContext::Bash,
    ActionContext::QueueActive,
    ActionContext::Search,
];

pub const ACTIONS: &[ActionSpec] = &[
    ActionSpec {
        id: ActionId::CommandPalette,
        config_key: "palette",
        title: "Палитра команд",
        title_en: "Command Palette",
        description: "Быстрый поиск всех действий и команд",
        keywords: "palette commands палитра поиск команд действий cmd",
        category: ActionCategory::Navigation,
        slash_command: Some("/palette"),
        contexts: CTX_MAIN,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::OpenChats,
        config_key: "chats",
        title: "История чатов",
        title_en: "Chat History",
        description: "Открыть список всех чатов AGY / GPT / MIX",
        keywords: "chats history list чаты история диалоги список",
        category: ActionCategory::Navigation,
        slash_command: Some("/chats"),
        contexts: CTX_MAIN,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::OpenSearch,
        config_key: "search",
        title: "Поиск по чату",
        title_en: "Find in Chat",
        description: "Найти текст в текущем диалоге",
        keywords: "find search grep поиск найти текст",
        category: ActionCategory::Navigation,
        slash_command: Some("/find"),
        contexts: &[ActionContext::NormalInput, ActionContext::Search],
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::ScrollToBottom,
        config_key: "scroll_bottom",
        title: "Вниз к последнему сообщению",
        title_en: "Scroll to Bottom",
        description: "Вернуться к концу ленты сообщений",
        keywords: "scroll bottom end вниз конец прокрутка",
        category: ActionCategory::Navigation,
        slash_command: None,
        contexts: CTX_MAIN,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::NewChat,
        config_key: "new_chat",
        title: "Новый чат",
        title_en: "New Chat",
        description: "Начать новый диалог",
        keywords: "new chat create новый чат создать диалог",
        category: ActionCategory::Chat,
        slash_command: Some("/new"),
        contexts: CTX_MAIN,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::ClearChat,
        config_key: "clear_chat",
        title: "Очистить чат",
        title_en: "Clear Chat",
        description: "Удалить сообщения текущего окна",
        keywords: "clear reset очистить сбросить чат",
        category: ActionCategory::Chat,
        slash_command: Some("/clear"),
        contexts: CTX_IDLE,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::ForkChat,
        config_key: "fork_chat",
        title: "Ответвить диалог",
        title_en: "Fork Chat",
        description: "Создать независимую ветку от текущего чата",
        keywords: "fork branch ветка копия ответвить",
        category: ActionCategory::Chat,
        slash_command: Some("/fork"),
        contexts: CTX_IDLE,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::ExportChat,
        config_key: "export_chat",
        title: "Экспортировать диалог",
        title_en: "Export Chat",
        description: "Сохранить переписку в Markdown-файл",
        keywords: "export markdown save экспорт сохранить",
        category: ActionCategory::Chat,
        slash_command: Some("/export"),
        contexts: CTX_MAIN,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::PasteClipboard,
        config_key: "paste",
        title: "Вставить из буфера обмена",
        title_en: "Paste from Clipboard",
        description: "Вставить текст или изображение из буфера",
        keywords: "paste clipboard image вставить буфер картинка",
        category: ActionCategory::Chat,
        slash_command: Some("/img"),
        contexts: CTX_MAIN,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::CopyLastReply,
        config_key: "copy_reply",
        title: "Копировать последний ответ",
        title_en: "Copy Last Reply",
        description: "Скопировать последний ответ модели в буфер",
        keywords: "copy reply yank копировать ответ буфер",
        category: ActionCategory::Chat,
        slash_command: None,
        contexts: CTX_MAIN,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::ClearAttachments,
        config_key: "clear_attachments",
        title: "Очистить вложения",
        title_en: "Clear Attachments",
        description: "Убрать прикреплённые изображения из черновика",
        keywords: "clear attachments images очистить вложения картинки",
        category: ActionCategory::Chat,
        slash_command: Some("/img clear"),
        contexts: CTX_MAIN,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::OpenModels,
        config_key: "models",
        title: "Выбор моделей и effort",
        title_en: "Model Picker",
        description: "Выбрать модели Gemini / GPT и уровень усилий",
        keywords: "model models effort gemini gpt codex agy модели выбор",
        category: ActionCategory::ModelsAndModes,
        slash_command: Some("/model"),
        contexts: CTX_MAIN,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::CycleChatMode,
        config_key: "cycle_mode",
        title: "Переключить режим агента",
        title_en: "Cycle Agent Mode",
        description: "Переключиться между Gemini, GPT и Orch",
        keywords: "mode cycle gemini gpt orch режим агент переключить",
        category: ActionCategory::ModelsAndModes,
        slash_command: None,
        contexts: CTX_IDLE,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::ModeGemini,
        config_key: "mode_gemini",
        title: "Режим Gemini (agy)",
        title_en: "Switch to Gemini",
        description: "Работать напрямую с Gemini",
        keywords: "gemini agy google джемини",
        category: ActionCategory::ModelsAndModes,
        slash_command: Some("/gemini"),
        contexts: CTX_IDLE,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::ModeGpt,
        config_key: "mode_gpt",
        title: "Режим GPT (codex)",
        title_en: "Switch to GPT",
        description: "Работать напрямую с OpenAI Codex",
        keywords: "gpt codex openai кодекс",
        category: ActionCategory::ModelsAndModes,
        slash_command: Some("/gpt"),
        contexts: CTX_IDLE,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::ModeOrch,
        config_key: "mode_orch",
        title: "Режим оркестратора (Orch)",
        title_en: "Switch to Orchestrator",
        description: "Совместная работа планировщика и исполнителя",
        keywords: "orch orchestrator duo оркестратор пара",
        category: ActionCategory::ModelsAndModes,
        slash_command: Some("/orch"),
        contexts: CTX_IDLE,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::ToggleOrchDir,
        config_key: "orch_dir",
        title: "Сменить направление оркестрации",
        title_en: "Toggle Orchestration Direction",
        description: "Поменять местами Gemini → GPT и GPT → Gemini",
        keywords: "direction swap orch направление поменять",
        category: ActionCategory::ModelsAndModes,
        slash_command: None,
        contexts: CTX_ORCH,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::CycleSafety,
        config_key: "safety",
        title: "Сменить уровень защиты (Plan/Safe/Auto)",
        title_en: "Cycle Safety Mode",
        description: "Переключить режим подтверждения действий",
        keywords: "safety plan safe auto permission защита права режим",
        category: ActionCategory::ModelsAndModes,
        slash_command: Some("/mode"),
        contexts: CTX_MAIN,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::ToggleSendMode,
        config_key: "send_mode",
        title: "Режим отправки во время ответа",
        title_en: "Toggle Busy Send Mode",
        description: "Переключить очередь и мгновенную отправку",
        keywords: "queue immediate steer send очередь сразу отправка",
        category: ActionCategory::ModelsAndModes,
        slash_command: Some("/send-mode"),
        contexts: CTX_MAIN,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::OpenDiff,
        config_key: "diff",
        title: "Просмотр diff изменений",
        title_en: "View Diff",
        description: "Показать правки агентов и git diff",
        keywords: "diff git patch changes изменения правки дифф",
        category: ActionCategory::ToolsAndView,
        slash_command: Some("/diff"),
        contexts: CTX_MAIN,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::ToggleBash,
        config_key: "bash",
        title: "Режим Bash (!)",
        title_en: "Toggle Bash Mode",
        description: "Выполнить shell-команду в текущей директории",
        keywords: "bash shell terminal command баш терминал команда",
        category: ActionCategory::ToolsAndView,
        slash_command: Some("/bash"),
        contexts: &[ActionContext::NormalInput, ActionContext::Bash],
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::ToggleTasks,
        config_key: "tasks",
        title: "Свернуть/развернуть шаги задач",
        title_en: "Toggle Tasks Panel",
        description: "Показать или скрыть чеклист оркестрации",
        keywords: "tasks plan steps checklist шаги задачи план",
        category: ActionCategory::ToolsAndView,
        slash_command: Some("/tasks"),
        contexts: CTX_MAIN,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::ToggleTools,
        config_key: "tools",
        title: "Детали вызовов инструментов",
        title_en: "Toggle Tool Details",
        description: "Развернуть или свернуть подробности tool calls",
        keywords: "tools details calls инструменты детали шаги",
        category: ActionCategory::ToolsAndView,
        slash_command: Some("/tools"),
        contexts: CTX_MAIN,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::OpenUsage,
        config_key: "usage",
        title: "Лимиты и использование",
        title_en: "Usage & Limits",
        description: "Показать квоты 5ч/7д и статистику токенов",
        keywords: "usage limits quota tokens лимиты квота токены",
        category: ActionCategory::ToolsAndView,
        slash_command: Some("/usage"),
        contexts: CTX_MAIN,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::OpenTheme,
        config_key: "theme",
        title: "Тема оформления",
        title_en: "Theme Picker",
        description: "Выбрать палитру и стиль элементов интерфейса",
        keywords: "theme colors style midnight codex agy тема цвета стиль",
        category: ActionCategory::Interface,
        slash_command: Some("/theme"),
        contexts: CTX_MAIN,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::ToggleCompactUi,
        config_key: "compact_ui",
        title: "Компактный режим (скрыть панели)",
        title_en: "Toggle Compact Mode",
        description: "Скрыть заголовок и подсказки для максимума места",
        keywords: "compact zen minimal hide panels компактный дзен скрыть",
        category: ActionCategory::Interface,
        slash_command: Some("/compact"),
        contexts: CTX_MAIN,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::OpenSettings,
        config_key: "settings",
        title: "Настройки",
        title_en: "Settings",
        description: "Открыть общие параметры приложения",
        keywords: "settings config preferences настройки конфиг параметры",
        category: ActionCategory::System,
        slash_command: Some("/settings"),
        contexts: CTX_MAIN,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::OpenKeys,
        config_key: "keys",
        title: "Горячие клавиши и справка",
        title_en: "Keybindings & Help",
        description: "Настроить сочетания клавиш и профили",
        keywords: "keys hotkeys shortcuts keybindings help клавиши хоткеи справка",
        category: ActionCategory::System,
        slash_command: Some("/keys"),
        contexts: CTX_MAIN,
        rebindable: true,
    },
    ActionSpec {
        id: ActionId::CancelOrStop,
        config_key: "cancel",
        title: "Остановить / отменить",
        title_en: "Stop / Cancel",
        description: "Прервать генерацию, закрыть поиск или выйти из Bash",
        keywords: "stop cancel abort esc остановить отменить стоп",
        category: ActionCategory::System,
        slash_command: None,
        contexts: CTX_CANCEL,
        rebindable: false,
    },
    ActionSpec {
        id: ActionId::Quit,
        config_key: "quit",
        title: "Выход из Duo",
        title_en: "Quit Duo",
        description: "Безопасно сохранить историю и выйти",
        keywords: "quit exit выход закрыть",
        category: ActionCategory::System,
        slash_command: Some("/quit"),
        contexts: CTX_GLOBAL,
        rebindable: false,
    },
];

impl ActionId {
    pub fn spec(self) -> &'static ActionSpec {
        ACTIONS
            .iter()
            .find(|a| a.id == self)
            .expect("all ActionId variants must exist in ACTIONS")
    }

    pub fn config_key(self) -> &'static str {
        self.spec().config_key
    }

    pub fn from_config_key(key: &str) -> Option<Self> {
        ACTIONS.iter().find(|a| a.config_key == key).map(|a| a.id)
    }
}

/// Default keybinding strings for each action under a profile.
/// Primary binding is index 0; terminal-safe alternatives follow.
pub fn default_bindings(id: ActionId, profile: KeymapProfile) -> &'static [&'static str] {
    match id {
        ActionId::CommandPalette => &["Ctrl+P", "Alt+P"],
        ActionId::OpenModels => &["Alt+M", "F2"],
        ActionId::OpenChats => &["Ctrl+R", "Alt+H"],
        ActionId::NewChat => &["Ctrl+N", "Alt+N"],
        ActionId::CycleChatMode => &["Shift+Tab", "F5"],
        ActionId::ToggleOrchDir => &["Ctrl+O", "Alt+O"],
        ActionId::CycleSafety => &["Alt+S", "Ctrl+S"],
        ActionId::ToggleSendMode => &["Alt+I"],
        ActionId::OpenSearch => match profile {
            KeymapProfile::Readline => &["Ctrl+/", "Alt+/"],
            KeymapProfile::Standard | KeymapProfile::VimLite => &["Ctrl+F", "Ctrl+/", "Alt+/"],
        },
        ActionId::OpenDiff => match profile {
            KeymapProfile::Readline => &["Alt+V"],
            KeymapProfile::Standard | KeymapProfile::VimLite => &["Ctrl+D", "Alt+V"],
        },
        ActionId::ToggleTasks => &["Ctrl+G"],
        ActionId::ToggleTools => &["Ctrl+T"],
        ActionId::PasteClipboard => &["Ctrl+V"],
        ActionId::CopyLastReply => &["Ctrl+Y", "Ctrl+Shift+C"],
        ActionId::ClearAttachments => &["Ctrl+X"],
        ActionId::OpenUsage => &["Alt+U"],
        ActionId::OpenTheme => &["Alt+T"],
        ActionId::OpenSettings => &["F4", "Alt+,"],
        ActionId::OpenKeys => &["F1"],
        ActionId::ToggleCompactUi => &["Alt+Z", "F8"],
        ActionId::ScrollToBottom => &["Ctrl+End"],
        ActionId::CancelOrStop => &["Esc"],
        ActionId::Quit => &["F10", "Ctrl+Q"],
        ActionId::ClearChat
        | ActionId::ForkChat
        | ActionId::ExportChat
        | ActionId::ModeGemini
        | ActionId::ModeGpt
        | ActionId::ModeOrch
        | ActionId::ToggleBash => &[],
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyStroke {
    pub code: KeyCode,
    pub modifiers: KeyModifiers,
}

impl KeyStroke {
    pub fn from_event(ev: KeyEvent) -> Self {
        let mut mods =
            ev.modifiers & (KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SHIFT);
        let code = match ev.code {
            KeyCode::BackTab => {
                mods.insert(KeyModifiers::SHIFT);
                KeyCode::Tab
            }
            KeyCode::Char('_') if mods.contains(KeyModifiers::CONTROL) => KeyCode::Char('/'),
            KeyCode::Char(c) => {
                let lc = c.to_lowercase().next().unwrap_or(c);
                let en = ru_to_latin(lc);
                if c.is_uppercase()
                    && (mods.contains(KeyModifiers::CONTROL) || mods.contains(KeyModifiers::ALT))
                {
                    mods.insert(KeyModifiers::SHIFT);
                }
                KeyCode::Char(en)
            }
            other => other,
        };
        Self {
            code,
            modifiers: mods,
        }
    }
}

pub fn format_key_stroke(stroke: KeyStroke) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(4);
    if stroke.modifiers.contains(KeyModifiers::CONTROL) {
        parts.push("Ctrl".to_string());
    }
    if stroke.modifiers.contains(KeyModifiers::ALT) {
        parts.push("Alt".to_string());
    }
    if stroke.modifiers.contains(KeyModifiers::SHIFT) {
        parts.push("Shift".to_string());
    }
    let key = match stroke.code {
        KeyCode::F(n) => format!("F{n}"),
        KeyCode::Tab => "Tab".to_string(),
        KeyCode::BackTab => {
            if !parts.iter().any(|p| p == "Shift") {
                parts.push("Shift".to_string());
            }
            "Tab".to_string()
        }
        KeyCode::End => "End".to_string(),
        KeyCode::Home => "Home".to_string(),
        KeyCode::PageUp => "PgUp".to_string(),
        KeyCode::PageDown => "PgDn".to_string(),
        KeyCode::Esc => "Esc".to_string(),
        KeyCode::Enter => "Enter".to_string(),
        KeyCode::Backspace => "Backspace".to_string(),
        KeyCode::Delete => "Del".to_string(),
        KeyCode::Left => "Left".to_string(),
        KeyCode::Right => "Right".to_string(),
        KeyCode::Up => "Up".to_string(),
        KeyCode::Down => "Down".to_string(),
        KeyCode::Char(' ') => "Space".to_string(),
        KeyCode::Char(c) => {
            let en = ru_to_latin(c.to_lowercase().next().unwrap_or(c));
            en.to_ascii_uppercase().to_string()
        }
        _ => "?".to_string(),
    };
    parts.push(key);
    parts.join("+")
}

pub fn parse_key_combo(spec: &str) -> Option<KeyStroke> {
    let raw = spec.trim();
    if raw.is_empty() || raw.eq_ignore_ascii_case("По умолчанию") {
        return None;
    }
    let mut mods = KeyModifiers::NONE;
    let mut key_part: Option<&str> = None;
    for token in raw.split('+') {
        let t = token.trim();
        if t.is_empty() {
            continue;
        }
        if t.eq_ignore_ascii_case("ctrl") || t.eq_ignore_ascii_case("control") {
            mods.insert(KeyModifiers::CONTROL);
        } else if t.eq_ignore_ascii_case("alt") || t.eq_ignore_ascii_case("meta") {
            mods.insert(KeyModifiers::ALT);
        } else if t.eq_ignore_ascii_case("shift") {
            mods.insert(KeyModifiers::SHIFT);
        } else {
            if key_part.is_some() {
                return None;
            }
            key_part = Some(t);
        }
    }
    let key = key_part?;
    let code = if let Some(rest) = key.strip_prefix('F').or_else(|| key.strip_prefix('f')) {
        if rest.is_empty() {
            KeyCode::Char('f')
        } else {
            let n: u8 = rest.parse().ok()?;
            if (1..=12).contains(&n) {
                KeyCode::F(n)
            } else {
                return None;
            }
        }
    } else if key.eq_ignore_ascii_case("tab") {
        KeyCode::Tab
    } else if key.eq_ignore_ascii_case("end") {
        KeyCode::End
    } else if key.eq_ignore_ascii_case("home") {
        KeyCode::Home
    } else if key.eq_ignore_ascii_case("pgup") || key.eq_ignore_ascii_case("pageup") {
        KeyCode::PageUp
    } else if key.eq_ignore_ascii_case("pgdn") || key.eq_ignore_ascii_case("pagedown") {
        KeyCode::PageDown
    } else if key.eq_ignore_ascii_case("esc") || key.eq_ignore_ascii_case("escape") {
        KeyCode::Esc
    } else if key.eq_ignore_ascii_case("space") {
        KeyCode::Char(' ')
    } else if key.eq_ignore_ascii_case("enter") {
        KeyCode::Enter
    } else if key.eq_ignore_ascii_case("del") || key.eq_ignore_ascii_case("delete") {
        KeyCode::Delete
    } else if key.eq_ignore_ascii_case("left") {
        KeyCode::Left
    } else if key.eq_ignore_ascii_case("right") {
        KeyCode::Right
    } else if key.eq_ignore_ascii_case("up") {
        KeyCode::Up
    } else if key.eq_ignore_ascii_case("down") {
        KeyCode::Down
    } else if key.chars().count() == 1 {
        let c = key.chars().next()?;
        let lc = c.to_lowercase().next().unwrap_or(c);
        KeyCode::Char(ru_to_latin(lc))
    } else {
        return None;
    };
    Some(KeyStroke {
        code,
        modifiers: mods,
    })
}

#[allow(dead_code)]
pub fn matches_key_event(stroke: KeyStroke, ev: KeyEvent) -> bool {
    KeyStroke::from_event(ev) == stroke
}

/// Validate a captured key event before allowing it as a custom binding.
pub fn validate_custom_binding(ev: KeyEvent) -> Result<KeyStroke, &'static str> {
    let stroke = KeyStroke::from_event(ev);
    let mods = stroke.modifiers;
    match stroke.code {
        KeyCode::Enter => Err("Enter зарезервирован для отправки и подтверждения"),
        KeyCode::Backspace => Err("Backspace зарезервирован для редактирования текста"),
        KeyCode::Esc => Err("Esc зарезервирован для отмены и закрытия окон"),
        KeyCode::Tab
            if !mods.contains(KeyModifiers::SHIFT) && !mods.contains(KeyModifiers::ALT) =>
        {
            Err("Tab зарезервирован для автодополнения и переключения вкладок")
        }
        KeyCode::Char('m') if mods == KeyModifiers::CONTROL => {
            Err("Ctrl+M совпадает с Enter во многих терминалах — выберите Alt+M или F-клавишу")
        }
        KeyCode::Char('h') if mods == KeyModifiers::CONTROL => {
            Err("Ctrl+H совпадает с Backspace во многих терминалах — выберите Alt+H")
        }
        KeyCode::Char('i') if mods == KeyModifiers::CONTROL => {
            Err("Ctrl+I совпадает с Tab во многих терминалах — выберите Alt+I")
        }
        KeyCode::Char('c') if mods == KeyModifiers::CONTROL => {
            Err("Ctrl+C зарезервирован для копирования, отмены и выхода")
        }
        KeyCode::Char('q') if mods == KeyModifiers::CONTROL => {
            Err("Ctrl+Q зарезервирован для быстрого выхода")
        }
        KeyCode::F(10) if mods.is_empty() => Err("F10 зарезервирован для выхода"),
        KeyCode::F(n) if (1..=12).contains(&n) => Ok(stroke),
        KeyCode::Tab if mods.contains(KeyModifiers::SHIFT) || mods.contains(KeyModifiers::ALT) => {
            Ok(stroke)
        }
        KeyCode::End | KeyCode::Home | KeyCode::PageUp | KeyCode::PageDown
            if mods.contains(KeyModifiers::CONTROL) || mods.contains(KeyModifiers::ALT) =>
        {
            Ok(stroke)
        }
        KeyCode::Char(_)
            if mods.contains(KeyModifiers::CONTROL) || mods.contains(KeyModifiers::ALT) =>
        {
            Ok(stroke)
        }
        KeyCode::Char(_) => {
            Err("Используйте Ctrl/Alt-сочетание или клавишу F1–F12 (обычные буквы заняты вводом)")
        }
        _ => Err("Это сочетание нельзя назначить на действие"),
    }
}

pub fn effective_primary_key(
    id: ActionId,
    profile: KeymapProfile,
    custom: &HashMap<String, String>,
) -> Option<String> {
    let key = id.config_key();
    if let Some(val) = custom.get(key) {
        if let Some(stroke) = parse_key_combo(val) {
            return Some(format_key_stroke(stroke));
        }
    }
    default_bindings(id, profile)
        .first()
        .map(|s| (*s).to_string())
}

pub fn effective_all_keys(
    id: ActionId,
    profile: KeymapProfile,
    custom: &HashMap<String, String>,
) -> Vec<String> {
    let key = id.config_key();
    if let Some(val) = custom.get(key) {
        if let Some(stroke) = parse_key_combo(val) {
            return vec![format_key_stroke(stroke)];
        }
    }
    default_bindings(id, profile)
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

pub fn is_customized(id: ActionId, custom: &HashMap<String, String>) -> bool {
    custom
        .get(id.config_key())
        .and_then(|v| parse_key_combo(v))
        .is_some()
}

/// Resolve a key event against custom bindings first, then profile defaults.
/// Non-rebindable global keys (`CancelOrStop`, `Quit`) are handled directly by `keyboard.rs`.
pub fn match_action(
    ev: KeyEvent,
    profile: KeymapProfile,
    custom: &HashMap<String, String>,
) -> Option<ActionId> {
    let stroke = KeyStroke::from_event(ev);

    // 1. Custom bindings take priority.
    for spec in ACTIONS {
        if !spec.rebindable {
            continue;
        }
        if let Some(raw) = custom.get(spec.config_key) {
            if let Some(bound) = parse_key_combo(raw) {
                if bound == stroke {
                    return Some(spec.id);
                }
            }
        }
    }

    // 2. Profile defaults for actions without an active custom override.
    for spec in ACTIONS {
        if !spec.rebindable {
            continue;
        }
        if is_customized(spec.id, custom) {
            continue;
        }
        for raw in default_bindings(spec.id, profile) {
            if let Some(bound) = parse_key_combo(raw) {
                if bound == stroke {
                    return Some(spec.id);
                }
            }
        }
    }

    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindingConflict {
    Action(ActionId, String),
    Reserved(&'static str),
}

impl BindingConflict {
    pub fn label(&self) -> String {
        match self {
            Self::Action(id, key) => format!("«{}» ({key})", id.spec().title),
            Self::Reserved(desc) => format!("системное редактирование: {desc}"),
        }
    }
}

fn reserved_editor_binding(stroke: KeyStroke, profile: KeymapProfile) -> Option<&'static str> {
    if stroke.modifiers == KeyModifiers::CONTROL {
        return match stroke.code {
            KeyCode::Char('a') => Some("начало строки"),
            KeyCode::Char('e') => Some("конец строки"),
            KeyCode::Char('b') => Some("символ влево"),
            KeyCode::Char('w') => Some("удалить слово слева"),
            KeyCode::Char('u') => Some("удалить до начала строки"),
            KeyCode::Char('k') => Some("удалить до конца строки"),
            KeyCode::Char('j') => Some("перевод строки"),
            KeyCode::Char('f') if profile == KeymapProfile::Readline => {
                Some("символ вправо (Readline)")
            }
            KeyCode::Char('d') if profile == KeymapProfile::Readline => {
                Some("удалить символ (Readline)")
            }
            _ => None,
        };
    }
    if stroke.modifiers == KeyModifiers::ALT {
        return match stroke.code {
            KeyCode::Char('a') => Some("выделить всё поле ввода"),
            KeyCode::Char('b') => Some("слово влево"),
            KeyCode::Char('f') => Some("слово вправо"),
            KeyCode::Char('d') => Some("удалить слово справа"),
            KeyCode::Char('j') if profile == KeymapProfile::VimLite => {
                Some("прокрутка вниз (VimLite)")
            }
            KeyCode::Char('k') if profile == KeymapProfile::VimLite => {
                Some("прокрутка вверх (VimLite)")
            }
            KeyCode::Char('g') if profile == KeymapProfile::VimLite => {
                Some("в начало ленты (VimLite)")
            }
            _ => None,
        };
    }
    if stroke.modifiers == (KeyModifiers::ALT | KeyModifiers::SHIFT)
        && stroke.code == KeyCode::Char('g')
        && profile == KeymapProfile::VimLite
    {
        return Some("в конец ленты (VimLite)");
    }
    None
}

pub fn detect_binding_conflict(
    target: ActionId,
    stroke: KeyStroke,
    profile: KeymapProfile,
    custom: &HashMap<String, String>,
) -> Option<BindingConflict> {
    let formatted = format_key_stroke(stroke);
    for spec in ACTIONS {
        if spec.id == target {
            continue;
        }
        let keys = effective_all_keys(spec.id, profile, custom);
        if keys.iter().any(|k| parse_key_combo(k) == Some(stroke)) {
            return Some(BindingConflict::Action(spec.id, formatted));
        }
    }
    reserved_editor_binding(stroke, profile).map(BindingConflict::Reserved)
}

#[cfg(test)]
pub fn find_profile_default_conflicts(profile: KeymapProfile) -> Vec<(ActionId, ActionId, String)> {
    let mut seen: HashMap<KeyStroke, ActionId> = HashMap::new();
    let mut conflicts = Vec::new();
    for spec in ACTIONS {
        for raw in default_bindings(spec.id, profile) {
            if let Some(stroke) = parse_key_combo(raw) {
                if let Some(&prev) = seen.get(&stroke) {
                    conflicts.push((prev, spec.id, format_key_stroke(stroke)));
                } else {
                    seen.insert(stroke, spec.id);
                }
            }
        }
    }
    conflicts
}

/// Fuzzy score for EN + RU + wrong-layout command palette & keybinding search.
/// Higher score = better match; `None` = no match.
pub fn fuzzy_score_action(
    spec: &ActionSpec,
    query: &str,
    effective_key: Option<&str>,
) -> Option<i32> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some(1);
    }
    let q_en: String = q.chars().map(ru_to_latin).collect();
    let q_ru: String = q.chars().map(latin_to_ru).collect();

    let mut best: Option<i32> = None;
    for candidate_q in [q.as_str(), q_en.as_str(), q_ru.as_str()] {
        let mut fields: Vec<(&str, i32)> = vec![
            (spec.title, 120),
            (spec.title_en, 110),
            (spec.slash_command.unwrap_or(""), 105),
            (spec.keywords, 85),
            (spec.description, 60),
            (spec.category.label(), 55),
        ];
        if let Some(k) = effective_key {
            fields.push((k, 90));
        }
        for (text, weight) in fields {
            if text.is_empty() {
                continue;
            }
            if let Some(s) = fuzzy_score_text(text, candidate_q, weight) {
                best = Some(best.map_or(s, |b| b.max(s)));
            }
        }
    }
    best
}

fn fuzzy_score_text(text: &str, query: &str, weight: i32) -> Option<i32> {
    let hay = text.to_lowercase();
    if hay == query {
        return Some(weight + 200);
    }
    if hay.starts_with(query) {
        return Some(weight + 130);
    }
    if let Some(idx) = hay.find(query) {
        let boundary = idx == 0
            || hay[..idx]
                .chars()
                .next_back()
                .is_some_and(|c| !c.is_alphanumeric());
        return Some(weight + if boundary { 100 } else { 70 } - (idx as i32).min(40));
    }

    // Subsequence match
    let mut qi = query.chars().peekable();
    let mut score = 0i32;
    let mut prev_matched = false;
    let mut prev_boundary = true;
    for ch in hay.chars() {
        if let Some(&qch) = qi.peek() {
            if ch == qch {
                score += if prev_matched {
                    18
                } else if prev_boundary {
                    14
                } else {
                    8
                };
                qi.next();
                prev_matched = true;
                prev_boundary = false;
                continue;
            }
        }
        prev_matched = false;
        prev_boundary = !ch.is_alphanumeric();
    }
    if qi.peek().is_none() {
        Some(weight / 2 + score)
    } else {
        None
    }
}

pub fn ru_to_latin(c: char) -> char {
    match c {
        'й' => 'q',
        'ц' => 'w',
        'у' => 'e',
        'к' => 'r',
        'е' => 't',
        'н' => 'y',
        'г' => 'u',
        'ш' => 'i',
        'щ' => 'o',
        'з' => 'p',
        'х' => '[',
        'ъ' => ']',
        'ф' => 'a',
        'ы' => 's',
        'в' => 'd',
        'а' => 'f',
        'п' => 'g',
        'р' => 'h',
        'о' => 'j',
        'л' => 'k',
        'д' => 'l',
        'ж' => ';',
        'э' => '\'',
        'я' => 'z',
        'ч' => 'x',
        'с' => 'c',
        'м' => 'v',
        'и' => 'b',
        'т' => 'n',
        'ь' => 'm',
        'б' => ',',
        'ю' => '.',
        'ё' => '`',
        other => other,
    }
}

pub fn latin_to_ru(c: char) -> char {
    match c {
        'q' => 'й',
        'w' => 'ц',
        'e' => 'у',
        'r' => 'к',
        't' => 'е',
        'y' => 'н',
        'u' => 'г',
        'i' => 'ш',
        'o' => 'щ',
        'p' => 'з',
        '[' => 'х',
        ']' => 'ъ',
        'a' => 'ф',
        's' => 'ы',
        'd' => 'в',
        'f' => 'а',
        'g' => 'п',
        'h' => 'р',
        'j' => 'о',
        'k' => 'л',
        'l' => 'д',
        ';' => 'ж',
        '\'' => 'э',
        'z' => 'я',
        'x' => 'ч',
        'c' => 'с',
        'v' => 'м',
        'b' => 'и',
        'n' => 'т',
        'm' => 'ь',
        ',' => 'б',
        '.' => 'ю',
        '`' => 'ё',
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_bindings_have_zero_conflicts_in_all_profiles() {
        for profile in [
            KeymapProfile::Standard,
            KeymapProfile::Readline,
            KeymapProfile::VimLite,
        ] {
            let conflicts = find_profile_default_conflicts(profile);
            assert!(
                conflicts.is_empty(),
                "profile {profile:?} has default conflicts: {conflicts:?}"
            );
            for spec in ACTIONS {
                for raw in default_bindings(spec.id, profile) {
                    let stroke = parse_key_combo(raw).unwrap_or_else(|| {
                        panic!("failed to parse default binding {raw} for {:?}", spec.id)
                    });
                    if spec.rebindable {
                        assert!(
                            reserved_editor_binding(stroke, profile).is_none(),
                            "default {raw} for {:?} collides with reserved editor binding in {profile:?}",
                            spec.id
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn ru_layout_and_custom_override_resolution() {
        let mut custom = HashMap::new();
        custom.insert("diff".to_string(), "F7".to_string());
        assert_eq!(
            match_action(
                KeyEvent::new(KeyCode::F(7), KeyModifiers::NONE),
                KeymapProfile::Standard,
                &custom
            ),
            Some(ActionId::OpenDiff)
        );
        // Old default Ctrl+D no longer triggers OpenDiff once customized.
        assert_eq!(
            match_action(
                KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
                KeymapProfile::Standard,
                &custom
            ),
            None
        );
        // Russian layout Ctrl+'з' maps to Ctrl+P -> CommandPalette.
        assert_eq!(
            match_action(
                KeyEvent::new(KeyCode::Char('з'), KeyModifiers::CONTROL),
                KeymapProfile::Standard,
                &custom
            ),
            Some(ActionId::CommandPalette)
        );
    }

    #[test]
    fn fuzzy_search_supports_en_ru_and_swapped_layout() {
        let models = ActionId::OpenModels.spec();
        assert!(fuzzy_score_action(models, "модел", Some("Alt+M")).is_some());
        assert!(fuzzy_score_action(models, "model", Some("Alt+M")).is_some());
        assert!(fuzzy_score_action(models, "vjltkb", Some("Alt+M")).is_some());
        let palette = ActionId::CommandPalette.spec();
        assert!(fuzzy_score_action(palette, "зфдуееу", Some("Ctrl+P")).is_some());
    }
}
