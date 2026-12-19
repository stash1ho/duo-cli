use crate::store::{compose_agy_model_id, split_agy_model_effort};
use crate::types::{ChatMode, OrchDirection, SafetyMode};
use crate::ui::chat_list::{ChatKindFilter, ChatScope};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Preset hotkey layout profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum KeymapProfile {
    #[default]
    Standard,
    Readline,
    VimLite,
}

impl KeymapProfile {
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

/// Persistent application settings stored in `~/.config/duo/config.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub agy_bin: String,
    pub codex_bin: String,
    pub agy_model: String,
    pub agy_effort: String,
    pub agy_orch_planner_model: String,
    pub agy_orch_planner_effort: String,
    pub agy_orch_executor_model: String,
    pub agy_orch_executor_effort: String,
    pub codex_model: String,
    pub codex_effort: String,
    pub default_mode: ChatMode,
    pub default_orch_direction: OrchDirection,
    pub default_safety_mode: SafetyMode,
    pub max_orch_iterations: usize,
    pub confirm_orch_plan: bool,

    // Stage 9: Startup & chat defaults
    pub startup_action: StartupAction,
    pub remember_last_mode: bool,
    pub last_used_mode: ChatMode,
    pub new_chat_mode: NewChatModePolicy,
    pub reset_safety_on_new_chat: bool,
    pub default_chat_scope: ChatScope,
    pub default_chat_filter: ChatKindFilter,
    pub persist_input_history: bool,
    pub busy_send_mode: BusySendMode,

    // Stage 9: Orchestrator & handoff
    pub handoff_enabled: bool,
    pub handoff_max_messages: usize,

    // Stage 9: Interface & controls
    pub default_show_tool_details: bool,
    pub tasks_behavior: TasksPanelBehavior,
    pub scroll_lines_per_tick: usize,
    pub show_response_stats: bool,
    pub link_click_mode: LinkClickMode,
    pub auto_copy_selection: bool,

    // Stage 9: System & notifications
    pub notify_on_long_turn_secs: u64,
    pub notify_on_prompt_overlay: bool,
    pub bash_max_output_kb: usize,
    pub bash_shell: String,

    // Stage 12: Smooth scroll & keymaps
    pub smooth_scroll: bool,
    pub keymap_profile: KeymapProfile,
    pub custom_keybinds: HashMap<String, String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let local_agy = home.join(".local/bin/agy");
        let agy_bin = if local_agy.exists() {
            local_agy.to_string_lossy().to_string()
        } else {
            "agy".to_string()
        };
        let codex_bin = if PathBuf::from("/usr/bin/codex").exists() {
            "/usr/bin/codex".to_string()
        } else {
            "codex".to_string()
        };

        let (
            agy_model,
            agy_effort,
            agy_orch_planner_model,
            agy_orch_planner_effort,
            agy_orch_executor_model,
            agy_orch_executor_effort,
        ) = seed_agy_defaults(&home);
        let (codex_model, codex_effort) = seed_codex_defaults(&home);

        Self {
            agy_bin,
            codex_bin,
            agy_model,
            agy_effort,
            agy_orch_planner_model,
            agy_orch_planner_effort,
            agy_orch_executor_model,
            agy_orch_executor_effort,
            codex_model,
            codex_effort,
            default_mode: ChatMode::Orch,
            default_orch_direction: OrchDirection::GeminiToGpt,
            default_safety_mode: SafetyMode::Safe,
            max_orch_iterations: 3,
            confirm_orch_plan: true,
            startup_action: StartupAction::NewChat,
            remember_last_mode: false,
            last_used_mode: ChatMode::Orch,
            new_chat_mode: NewChatModePolicy::UseDefault,
            reset_safety_on_new_chat: true,
            default_chat_scope: ChatScope::CurrentDir,
            default_chat_filter: ChatKindFilter::All,
            persist_input_history: true,
            busy_send_mode: BusySendMode::Queue,
            handoff_enabled: true,
            handoff_max_messages: 12,
            default_show_tool_details: false,
            tasks_behavior: TasksPanelBehavior::Expanded,
            scroll_lines_per_tick: 3,
            show_response_stats: true,
            link_click_mode: LinkClickMode::CtrlClick,
            auto_copy_selection: false,
            notify_on_long_turn_secs: 0,
            notify_on_prompt_overlay: true,
            bash_max_output_kb: 64,
            bash_shell: "bash".to_string(),
            smooth_scroll: true,
            keymap_profile: KeymapProfile::Standard,
            custom_keybinds: HashMap::new(),
        }
    }
}

impl AppConfig {
    pub fn with_project_overrides(&self, proj: &ProjectConfig) -> Self {
        let mut out = self.clone();
        if let Some(m) = proj.default_mode {
            out.default_mode = m;
        }
        if let Some(s) = proj.default_safety_mode {
            out.default_safety_mode = s;
        }
        if let Some(d) = proj.default_orch_direction {
            out.default_orch_direction = d;
        }
        if let Some(ref m) = proj.agy_model {
            out.agy_model = m.clone();
        }
        if let Some(ref e) = proj.agy_effort {
            out.agy_effort = e.clone();
        }
        if let Some(ref m) = proj.agy_orch_planner_model {
            out.agy_orch_planner_model = m.clone();
        }
        if let Some(ref e) = proj.agy_orch_planner_effort {
            out.agy_orch_planner_effort = e.clone();
        }
        if let Some(ref m) = proj.agy_orch_executor_model {
            out.agy_orch_executor_model = m.clone();
        }
        if let Some(ref e) = proj.agy_orch_executor_effort {
            out.agy_orch_executor_effort = e.clone();
        }
        if let Some(ref m) = proj.codex_model {
            out.codex_model = m.clone();
        }
        if let Some(ref e) = proj.codex_effort {
            out.codex_effort = e.clone();
        }
        if let Some(it) = proj.max_orch_iterations {
            out.max_orch_iterations = it.clamp(1, 10);
        }
        if let Some(c) = proj.confirm_orch_plan {
            out.confirm_orch_plan = c;
        }
        if let Some(h) = proj.handoff_enabled {
            out.handoff_enabled = h;
        }
        if let Some(hm) = proj.handoff_max_messages {
            out.handoff_max_messages = hm.clamp(1, 50);
        }
        if let Some(ref sh) = proj.bash_shell {
            out.bash_shell = sh.clone();
        }
        if let Some(kb) = proj.bash_max_output_kb {
            out.bash_max_output_kb = kb.max(4);
        }
        if let Some(sm) = proj.smooth_scroll {
            out.smooth_scroll = sm;
        }
        if let Some(bsm) = proj.busy_send_mode {
            out.busy_send_mode = bsm;
        }
        out
    }

    pub fn resolved_startup_mode(&self) -> ChatMode {
        if self.remember_last_mode {
            self.last_used_mode
        } else {
            self.default_mode
        }
    }

    pub fn agy_orchestrator_role_ids(&self) -> (String, String) {
        let planner = compose_agy_model_id(
            &self.agy_orch_planner_model,
            &self.agy_orch_planner_effort,
            !self.agy_orch_planner_effort.trim().is_empty(),
        );
        let executor = compose_agy_model_id(
            &self.agy_orch_executor_model,
            &self.agy_orch_executor_effort,
            !self.agy_orch_executor_effort.trim().is_empty(),
        );
        (planner, executor)
    }

    pub fn binary_exists(bin: &str) -> bool {
        let trimmed = bin.trim();
        if trimmed.is_empty() {
            return false;
        }
        let expanded = if let Some(rest) = trimmed.strip_prefix("~/") {
            dirs::home_dir().map(|h| h.join(rest))
        } else {
            None
        };
        let p = expanded.as_deref().unwrap_or_else(|| Path::new(trimmed));
        if trimmed.contains('/') {
            return p.is_file();
        }
        if let Ok(path_env) = std::env::var("PATH") {
            return std::env::split_paths(&path_env).any(|dir| dir.join(trimmed).is_file());
        }
        false
    }
    pub fn config_path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("duo")
            .join("config.toml")
    }

    pub fn load_or_create() -> Self {
        let path = Self::config_path();
        if path.exists() {
            if let Ok(raw) = fs::read_to_string(&path) {
                if let Ok(parsed) = toml::from_str::<AppConfig>(&raw) {
                    return parsed;
                }
            }
            // Preserve malformed user config without overwriting it.
            return Self::default();
        }
        let cfg = Self::default();
        let _ = cfg.save();
        cfg
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let body = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        let header = "# Конфигурация duo (~/.config/duo/config.toml)\n\n";
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, format!("{header}{body}"))?;
        fs::rename(&tmp, &path)
    }
}

/// Walk upward from `workspace` looking for `.duo.toml`.
pub fn find_project_config(workspace: &str) -> Option<(PathBuf, ProjectConfig)> {
    let start = PathBuf::from(workspace);
    let home = dirs::home_dir();
    let mut cur = Some(start.as_path());
    for _ in 0..8 {
        let dir = cur?;
        let candidate = dir.join(".duo.toml");
        if candidate.is_file() {
            if let Ok(raw) = fs::read_to_string(&candidate) {
                if let Ok(parsed) = toml::from_str::<ProjectConfig>(&raw) {
                    return Some((candidate, parsed));
                }
            }
        }
        if home.as_deref() == Some(dir) {
            break;
        }
        cur = dir.parent();
    }
    None
}

/// Create a starter `.duo.toml` template inside `workspace` if missing.
pub fn write_project_config_template(workspace: &str) -> std::io::Result<PathBuf> {
    let path = Path::new(workspace).join(".duo.toml");
    if path.exists() {
        return Ok(path);
    }
    let body = "\
# Локальные переопределения настроек duo для этого проекта
# default_mode = \"Gpt\"           # Gemini | Gpt | Orch
# default_safety_mode = \"Plan\"   # Plan | Safe | Auto
# default_orch_direction = \"GeminiToGpt\"
# agy_model = \"gemini-4-neon-high\"
# codex_model = \"gpt-6.2-sol\"
# max_orch_iterations = 3
# confirm_orch_plan = true
# smooth_scroll = true
";
    let tmp = path.with_extension("toml.tmp");
    fs::write(&tmp, body)?;
    fs::rename(&tmp, &path)?;
    Ok(path)
}

fn seed_agy_defaults(home: &PathBuf) -> (String, String, String, String, String, String) {
    let mut agy_model = "gemini-4-neon-high".to_string();
    let mut agy_effort = "high".to_string();
    let mut planner_model = "gemini-4-neon".to_string();
    let mut planner_effort = "high".to_string();
    let mut executor_model = "gemini-4-hydrogen".to_string();
    let mut executor_effort = "high".to_string();

    let path = home.join(".gemini/antigravity-cli/settings.json");
    if let Ok(raw) = fs::read_to_string(path) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(m) = val.get("model").and_then(|v| v.as_str()) {
                let norm = normalize_agy_model(m);
                let (_, eff) = split_agy_model_effort(&norm);
                agy_effort = eff.unwrap_or_else(|| "high".to_string());
                agy_model = norm;
            }
            let explicit_planner = val
                .pointer("/orchestrator/planner")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(p) = explicit_planner {
                let (base, eff) = split_agy_model_effort(&normalize_agy_model(p));
                planner_model = base;
                planner_effort = eff.unwrap_or_else(|| "high".to_string());
            } else if agy_model == "gemini-pro-orchestrator" {
                planner_model = "gemini-4-carbon".to_string();
            }

            let explicit_executor = val
                .pointer("/orchestrator/executor")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(e) = explicit_executor {
                let (base, eff) = split_agy_model_effort(&normalize_agy_model(e));
                executor_model = base;
                executor_effort = eff.unwrap_or_else(|| "high".to_string());
            }
        }
    }
    (
        agy_model,
        agy_effort,
        planner_model,
        planner_effort,
        executor_model,
        executor_effort,
    )
}

/// Update `orchestrator.planner` and `orchestrator.executor` inside `settings.json` atomically,
/// resolving symlinks, preserving permissions, and leaving all unrelated keys intact.
pub fn sync_agy_orchestrator_settings_at(
    path: &Path,
    planner_id: &str,
    executor_id: &str,
) -> std::io::Result<()> {
    let target = if path.exists() {
        fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    };

    let existing_perms = if target.exists() {
        Some(fs::metadata(&target)?.permissions())
    } else {
        None
    };

    let mut root: serde_json::Value = if target.exists() {
        let raw = fs::read_to_string(&target)?;
        match serde_json::from_str::<serde_json::Value>(&raw) {
            Ok(v) if v.is_object() => v,
            _ => return Ok(()),
        }
    } else {
        serde_json::json!({})
    };

    let Some(root_obj) = root.as_object_mut() else {
        return Ok(());
    };
    let orch_val = root_obj
        .entry("orchestrator".to_string())
        .or_insert_with(|| serde_json::json!({}));
    if !orch_val.is_object() {
        *orch_val = serde_json::json!({});
    }
    if let Some(orch_obj) = orch_val.as_object_mut() {
        orch_obj.insert("planner".to_string(), serde_json::json!(planner_id));
        orch_obj.insert("executor".to_string(), serde_json::json!(executor_id));
    }

    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(
        ".{}.duo.tmp",
        target
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("settings.json")
    );
    let tmp = target.with_file_name(tmp_name);
    let body = serde_json::to_string_pretty(&root).map_err(std::io::Error::other)?;
    fs::write(&tmp, format!("{body}\n"))?;
    if let Some(perms) = existing_perms {
        let _ = fs::set_permissions(&tmp, perms);
    }
    fs::rename(&tmp, &target)
}

#[cfg(not(test))]
pub fn sync_agy_orchestrator_settings(planner_id: &str, executor_id: &str) {
    if let Some(home) = dirs::home_dir() {
        let path = home.join(".gemini/antigravity-cli/settings.json");
        let _ = sync_agy_orchestrator_settings_at(&path, planner_id, executor_id);
    }
}

#[cfg(test)]
pub fn sync_agy_orchestrator_settings(_planner_id: &str, _executor_id: &str) {}

fn normalize_agy_model(display_or_id: &str) -> String {
    match display_or_id {
        "Orchestrator (Neon)" => "gemini-pro-orchestrator-neon".to_string(),
        "Orchestrator (Carbon)" => "gemini-pro-orchestrator".to_string(),
        "Orchestrator (Argon)" => "gemini-pro-orchestrator-argon".to_string(),
        "Gemini 4 Neon (High)" => "gemini-4-neon-high".to_string(),
        "Gemini 4 Neon (Medium)" => "gemini-4-neon-medium".to_string(),
        other => other.to_string(),
    }
}

fn seed_codex_defaults(home: &PathBuf) -> (String, String) {
    let path = home.join(".codex/config.toml");
    if let Ok(raw) = fs::read_to_string(path) {
        if let Ok(val) = toml::from_str::<toml::Value>(&raw) {
            let model = val
                .get("model")
                .and_then(|v| v.as_str())
                .unwrap_or("gpt-6.2-sol")
                .to_string();
            let effort = val
                .get("model_reasoning_effort")
                .and_then(|v| v.as_str())
                .unwrap_or("high")
                .to_string();
            return (model, effort);
        }
    }
    ("gpt-6.2-sol".to_string(), "high".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_config_roundtrip() {
        let mut cfg = AppConfig::default();
        cfg.startup_action = StartupAction::ContinueLast;
        cfg.new_chat_mode = NewChatModePolicy::Gpt;
        cfg.scroll_lines_per_tick = 5;
        cfg.link_click_mode = LinkClickMode::PlainClick;
        cfg.persist_input_history = false;
        cfg.agy_orch_planner_model = "gemini-4-carbon".to_string();
        cfg.agy_orch_planner_effort = "medium".to_string();
        cfg.agy_orch_executor_model = "claude-sonnet-5-5".to_string();
        cfg.agy_orch_executor_effort = "low".to_string();

        let raw = toml::to_string_pretty(&cfg).expect("serialize config");
        let parsed: AppConfig = toml::from_str(&raw).expect("parse config");
        assert_eq!(parsed.max_orch_iterations, cfg.max_orch_iterations);
        assert_eq!(parsed.codex_model, cfg.codex_model);
        assert_eq!(parsed.startup_action, StartupAction::ContinueLast);
        assert_eq!(parsed.new_chat_mode, NewChatModePolicy::Gpt);
        assert_eq!(parsed.scroll_lines_per_tick, 5);
        assert_eq!(parsed.link_click_mode, LinkClickMode::PlainClick);
        assert!(!parsed.persist_input_history);
        assert_eq!(parsed.agy_orch_planner_model, "gemini-4-carbon");
        assert_eq!(parsed.agy_orch_planner_effort, "medium");
        assert_eq!(parsed.agy_orch_executor_model, "claude-sonnet-5-5");
        assert_eq!(parsed.agy_orch_executor_effort, "low");
        assert_eq!(
            parsed.agy_orchestrator_role_ids(),
            (
                "gemini-4-carbon-medium".to_string(),
                "claude-sonnet-5-5-low".to_string()
            )
        );

        // Old minimal config still deserializes with sane Stage 9/13 defaults.
        let legacy = "max_orch_iterations = 4\nconfirm_orch_plan = false\n";
        let legacy_parsed: AppConfig = toml::from_str(legacy).expect("parse legacy config");
        assert_eq!(legacy_parsed.max_orch_iterations, 4);
        assert!(!legacy_parsed.confirm_orch_plan);
        assert_eq!(legacy_parsed.startup_action, StartupAction::NewChat);
        assert!(legacy_parsed.persist_input_history);
        assert_eq!(legacy_parsed.scroll_lines_per_tick, 3);
        assert!(legacy_parsed.smooth_scroll);
        assert_eq!(legacy_parsed.keymap_profile, KeymapProfile::Standard);
        assert!(!legacy_parsed.agy_orch_planner_model.is_empty());
        assert!(!legacy_parsed.agy_orch_executor_model.is_empty());
    }

    #[test]
    fn test_sync_agy_orchestrator_settings_preserves_other_keys() {
        let dir = std::env::temp_dir().join("duo_agy_settings_sync_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        fs::write(
            &path,
            r#"{"theme":"tokyo","orchestrator":{"extra":true,"planner":"old"}}"#,
        )
        .unwrap();

        sync_agy_orchestrator_settings_at(&path, "gemini-4-neon-xhigh", "gemini-4-hydrogen-medium")
            .unwrap();
        let updated: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(updated["theme"], "tokyo");
        assert_eq!(updated["orchestrator"]["extra"], true);
        assert_eq!(updated["orchestrator"]["planner"], "gemini-4-neon-xhigh");
        assert_eq!(updated["orchestrator"]["executor"], "gemini-4-hydrogen-medium");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_project_config_discovery_and_override() {
        let base = std::env::temp_dir().join("duo_proj_cfg_test");
        let sub = base.join("nested").join("dir");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&sub).unwrap();
        fs::write(
            base.join(".duo.toml"),
            "default_mode = \"Gpt\"\ndefault_safety_mode = \"Plan\"\nsmooth_scroll = false\n",
        )
        .unwrap();

        let (found_path, proj) =
            find_project_config(&sub.to_string_lossy()).expect("find .duo.toml in parent");
        assert_eq!(found_path, base.join(".duo.toml"));

        let global = AppConfig::default();
        let effective = global.with_project_overrides(&proj);
        assert_eq!(effective.default_mode, ChatMode::Gpt);
        assert_eq!(effective.default_safety_mode, SafetyMode::Plan);
        assert!(!effective.smooth_scroll);

        let _ = fs::remove_dir_all(&base);
    }
}
