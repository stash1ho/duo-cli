use crate::store::compose_agy_model_id;
use crate::types::{ChatMode, OrchDirection, SafetyMode};
mod options;
pub use options::*;
mod defaults;
pub use defaults::sync_agy_orchestrator_settings;
use defaults::{seed_agy_defaults, seed_codex_defaults};
#[cfg(test)]
mod tests;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DisplayMode {
    Standard,
    Minimal,
    Focus,
}
impl DisplayMode {
    pub fn next(self) -> Self {
        match self {
            Self::Standard => Self::Minimal,
            Self::Minimal => Self::Focus,
            Self::Focus => Self::Standard,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::Minimal => "Minimal",
            Self::Focus => "Focus",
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
    pub show_tokens_per_second: bool,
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
    pub compact_ui: bool,
    #[serde(default)]
    pub display_mode: Option<DisplayMode>,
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
            show_tokens_per_second: true,
            link_click_mode: LinkClickMode::CtrlClick,
            auto_copy_selection: false,
            notify_on_long_turn_secs: 0,
            notify_on_prompt_overlay: true,
            bash_max_output_kb: 64,
            bash_shell: "bash".to_string(),
            smooth_scroll: true,
            keymap_profile: KeymapProfile::Standard,
            custom_keybinds: HashMap::new(),
            compact_ui: false,
            display_mode: None,
        }
    }
}

impl AppConfig {
    pub fn display_mode(&self) -> DisplayMode {
        self.display_mode.unwrap_or(if self.compact_ui {
            DisplayMode::Focus
        } else {
            DisplayMode::Standard
        })
    }
    pub fn set_display_mode(&mut self, mode: DisplayMode) {
        self.display_mode = Some(mode);
        self.compact_ui = mode == DisplayMode::Focus;
    }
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
        let body = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        let header = "# Конфигурация duo (~/.config/duo/config.toml)\n\n";
        crate::platform::write_private_file_atomic(&path, format!("{header}{body}").as_bytes())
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
    crate::platform::write_public_file_atomic(&path, body.as_bytes())?;
    Ok(path)
}
