use ratatui::style::Color;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

/// Built-in visual & layout presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum ThemePreset {
    #[default]
    Midnight,
    Daylight,
    Codex,
    Agy,
    Custom,
}

impl ThemePreset {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Midnight => "Midnight Minimal",
            Self::Daylight => "Daylight",
            Self::Codex => "Codex",
            Self::Agy => "AGY",
            Self::Custom => "Custom",
        }
    }
}

/// Prompt input area framing style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum InputBoxStyle {
    #[default]
    Surface,
    Dividers,
    Boxed,
}

impl InputBoxStyle {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Surface => "Полоса (Codex)",
            Self::Dividers => "Линии (AGY)",
            Self::Boxed => "Рамка",
        }
    }

    pub fn cycle(&self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Surface, true) | (Self::Boxed, false) => Self::Dividers,
            (Self::Dividers, true) | (Self::Surface, false) => Self::Boxed,
            (Self::Boxed, true) | (Self::Dividers, false) => Self::Surface,
        }
    }
}

/// User message presentation in the feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum UserMessageStyle {
    #[default]
    Strip,
    Compact,
}

impl UserMessageStyle {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Strip => "Широкая полоса",
            Self::Compact => "Компактная строка",
        }
    }

    pub fn cycle(&self, _forward: bool) -> Self {
        match self {
            Self::Strip => Self::Compact,
            Self::Compact => Self::Strip,
        }
    }
}

/// Inline `code` rendering mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum InlineCodeStyle {
    #[default]
    Pill,
    Plain,
}

impl InlineCodeStyle {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Pill => "Плашка с фоном",
            Self::Plain => "Только цвет (AGY)",
        }
    }

    pub fn cycle(&self, _forward: bool) -> Self {
        match self {
            Self::Pill => Self::Plain,
            Self::Plain => Self::Pill,
        }
    }
}

/// Fenced ```code``` block chrome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum CodeBlockStyle {
    #[default]
    Boxed,
    Minimal,
    Filled,
}

impl CodeBlockStyle {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Boxed => "Рамка ┌─ │ └─",
            Self::Minimal => "Минимальный │",
            Self::Filled => "Фоновый блок",
        }
    }

    pub fn cycle(&self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Boxed, true) | (Self::Filled, false) => Self::Minimal,
            (Self::Minimal, true) | (Self::Boxed, false) => Self::Filled,
            (Self::Filled, true) | (Self::Minimal, false) => Self::Boxed,
        }
    }
}

/// Markdown table framing mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum TableStyle {
    #[default]
    Boxed,
    Minimal,
}

impl TableStyle {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Boxed => "Сетка ┌─┬─┐",
            Self::Minimal => "Без рамки",
        }
    }

    pub fn cycle(&self, _forward: bool) -> Self {
        match self {
            Self::Boxed => Self::Minimal,
            Self::Minimal => Self::Boxed,
        }
    }
}

/// Tool call list style in feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum ToolStyle {
    #[default]
    Agy,
    Tree,
    Detailed,
}

impl ToolStyle {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Agy => "AGY ● / группировка",
            Self::Tree => "Дерево └",
            Self::Detailed => "Подробный список",
        }
    }

    pub fn cycle(&self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Agy, true) | (Self::Detailed, false) => Self::Tree,
            (Self::Tree, true) | (Self::Agy, false) => Self::Detailed,
            (Self::Detailed, true) | (Self::Tree, false) => Self::Agy,
        }
    }
}

/// Bottom status bar alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum StatusBarLayout {
    #[default]
    Split,
    Left,
    Right,
}

impl StatusBarLayout {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Split => "Раздельно",
            Self::Left => "Слева (Codex)",
            Self::Right => "Справа (AGY)",
        }
    }

    pub fn cycle(&self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Split, true) | (Self::Right, false) => Self::Left,
            (Self::Left, true) | (Self::Split, false) => Self::Right,
            (Self::Right, true) | (Self::Left, false) => Self::Split,
        }
    }
}

/// Task checklist bar style above input box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum TasksStyle {
    #[default]
    Expanded,
    Compact,
}

impl TasksStyle {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Expanded => "Развёрнутый чеклист",
            Self::Compact => "Компактная строка",
        }
    }

    pub fn cycle(&self, _forward: bool) -> Self {
        match self {
            Self::Expanded => Self::Compact,
            Self::Compact => Self::Expanded,
        }
    }
}

fn default_hover_bg() -> String {
    "#2e3446".to_string()
}

fn default_selection_bg() -> String {
    "#2d4261".to_string()
}

/// Customizable visual theme stored in `~/.config/duo/theme.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    pub name: String,
    pub preset: ThemePreset,
    pub rounded_borders: bool,
    pub bg: String,
    pub surface: String,
    pub border: String,
    pub border_active: String,
    pub text: String,
    pub muted: String,
    pub accent: String,
    #[serde(default = "default_hover_bg")]
    pub hover_bg: String,
    #[serde(default = "default_selection_bg")]
    pub selection_bg: String,
    pub gemini_color: String,
    pub gpt_color: String,
    pub orch_color: String,
    pub user_color: String,
    pub tool_color: String,
    pub code_bg: String,
    pub code_fg: String,
    pub code_border: String,
    pub ok_color: String,
    pub warn_color: String,
    pub err_color: String,
    pub gemini_icon: String,
    pub gpt_icon: String,
    pub orch_icon: String,
    pub user_icon: String,
    pub tool_icon: String,
    pub input_style: InputBoxStyle,
    pub user_msg_style: UserMessageStyle,
    pub inline_code_style: InlineCodeStyle,
    pub code_block_style: CodeBlockStyle,
    pub table_style: TableStyle,
    pub tool_style: ToolStyle,
    pub status_layout: StatusBarLayout,
    pub tasks_style: TasksStyle,
    #[serde(skip)]
    color_cache: HashMap<String, Color>,
}

impl Default for Theme {
    fn default() -> Self {
        Self::from_preset(ThemePreset::Midnight)
    }
}

impl Theme {
    pub fn from_preset(preset: ThemePreset) -> Self {
        let mut t = match preset {
            ThemePreset::Midnight | ThemePreset::Custom => Self {
                name: preset.label().to_string(),
                preset,
                rounded_borders: true,
                bg: "#10131b".to_string(),
                surface: "#191f2c".to_string(),
                border: "#2e3446".to_string(),
                border_active: "#617da5".to_string(),
                text: "#e2e8f0".to_string(),
                muted: "#a3aec2".to_string(),
                accent: "#94bafc".to_string(),
                hover_bg: "#2e3446".to_string(),
                selection_bg: "#2d4261".to_string(),
                gemini_color: "#60a5fa".to_string(),
                gpt_color: "#65d8ba".to_string(),
                orch_color: "#c4a4fa".to_string(),
                user_color: "#fbbf24".to_string(),
                tool_color: "#94a3b8".to_string(),
                code_bg: "#1b2030".to_string(),
                code_fg: "#cbd5e1".to_string(),
                code_border: "#3b4261".to_string(),
                ok_color: "#65d8ba".to_string(),
                warn_color: "#fbbf24".to_string(),
                err_color: "#f87171".to_string(),
                gemini_icon: "✦".to_string(),
                gpt_icon: "◈".to_string(),
                orch_icon: "⇄".to_string(),
                user_icon: "❯".to_string(),
                tool_icon: "⚙".to_string(),
                input_style: InputBoxStyle::Surface,
                user_msg_style: UserMessageStyle::Strip,
                inline_code_style: InlineCodeStyle::Pill,
                code_block_style: CodeBlockStyle::Boxed,
                table_style: TableStyle::Boxed,
                tool_style: ToolStyle::Agy,
                status_layout: StatusBarLayout::Split,
                tasks_style: TasksStyle::Expanded,
                color_cache: HashMap::new(),
            },
            ThemePreset::Daylight => Self {
                name: preset.label().into(),
                preset,
                bg: "#f6f7fb".into(),
                surface: "#ffffff".into(),
                border: "#c8d1df".into(),
                border_active: "#7792b6".into(),
                text: "#243044".into(),
                muted: "#52647c".into(),
                accent: "#285dbc".into(),
                hover_bg: "#ebf1fa".into(),
                selection_bg: "#d9e8fc".into(),
                gemini_color: "#2b57b5".into(),
                gpt_color: "#006d59".into(),
                orch_color: "#7941b4".into(),
                user_color: "#895007".into(),
                tool_color: "#50627b".into(),
                code_bg: "#e7edf5".into(),
                code_fg: "#193452".into(),
                code_border: "#b7c7da".into(),
                ok_color: "#006d59".into(),
                warn_color: "#895007".into(),
                err_color: "#b32841".into(),
                ..Self::from_preset(ThemePreset::Midnight)
            },
            ThemePreset::Codex => Self {
                name: "Codex".to_string(),
                preset: ThemePreset::Codex,
                rounded_borders: true,
                bg: "#1c1d1c".to_string(),
                surface: "#323433".to_string(),
                border: "#444644".to_string(),
                border_active: "#6ca6f5".to_string(),
                text: "#d8d2be".to_string(),
                muted: "#8b8779".to_string(),
                accent: "#6ca6f5".to_string(),
                hover_bg: "#3f4240".to_string(),
                selection_bg: "#384654".to_string(),
                gemini_color: "#64c2d1".to_string(),
                gpt_color: "#7fc8a9".to_string(),
                orch_color: "#c5a3f5".to_string(),
                user_color: "#d8d2be".to_string(),
                tool_color: "#8b8779".to_string(),
                code_bg: "#262827".to_string(),
                code_fg: "#d8d2be".to_string(),
                code_border: "#444644".to_string(),
                ok_color: "#7fc8a9".to_string(),
                warn_color: "#e5c07b".to_string(),
                err_color: "#e06c75".to_string(),
                gemini_icon: "✦".to_string(),
                gpt_icon: "◈".to_string(),
                orch_icon: "⇄".to_string(),
                user_icon: "›".to_string(),
                tool_icon: "●".to_string(),
                input_style: InputBoxStyle::Surface,
                user_msg_style: UserMessageStyle::Strip,
                inline_code_style: InlineCodeStyle::Pill,
                code_block_style: CodeBlockStyle::Minimal,
                table_style: TableStyle::Boxed,
                tool_style: ToolStyle::Agy,
                status_layout: StatusBarLayout::Left,
                tasks_style: TasksStyle::Expanded,
                color_cache: HashMap::new(),
            },
            ThemePreset::Agy => Self {
                name: "AGY".to_string(),
                preset: ThemePreset::Agy,
                rounded_borders: false,
                bg: "#1d1e1d".to_string(),
                surface: "#262826".to_string(),
                border: "#3b3e3b".to_string(),
                border_active: "#5ea1f5".to_string(),
                text: "#ddd6c6".to_string(),
                muted: "#8d8a80".to_string(),
                accent: "#5ea1f5".to_string(),
                hover_bg: "#323532".to_string(),
                selection_bg: "#2c3d52".to_string(),
                gemini_color: "#5ea1f5".to_string(),
                gpt_color: "#6bc46d".to_string(),
                orch_color: "#b8956a".to_string(),
                user_color: "#5ea1f5".to_string(),
                tool_color: "#8d8a80".to_string(),
                code_bg: "#1d1e1d".to_string(),
                code_fg: "#5ea1f5".to_string(),
                code_border: "#3b3e3b".to_string(),
                ok_color: "#6bc46d".to_string(),
                warn_color: "#b8956a".to_string(),
                err_color: "#e06c75".to_string(),
                gemini_icon: "●".to_string(),
                gpt_icon: "◈".to_string(),
                orch_icon: "⇄".to_string(),
                user_icon: ">".to_string(),
                tool_icon: "●".to_string(),
                input_style: InputBoxStyle::Dividers,
                user_msg_style: UserMessageStyle::Compact,
                inline_code_style: InlineCodeStyle::Plain,
                code_block_style: CodeBlockStyle::Minimal,
                table_style: TableStyle::Minimal,
                tool_style: ToolStyle::Agy,
                status_layout: StatusBarLayout::Right,
                tasks_style: TasksStyle::Expanded,
                color_cache: HashMap::new(),
            },
        };
        t.rebuild_cache();
        t
    }

    pub fn config_path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("duo")
            .join("theme.toml")
    }

    pub fn rebuild_cache(&mut self) {
        self.color_cache.clear();
        let keys = [
            &self.bg,
            &self.surface,
            &self.border,
            &self.border_active,
            &self.text,
            &self.muted,
            &self.accent,
            &self.hover_bg,
            &self.selection_bg,
            &self.gemini_color,
            &self.gpt_color,
            &self.orch_color,
            &self.user_color,
            &self.tool_color,
            &self.code_bg,
            &self.code_fg,
            &self.code_border,
            &self.ok_color,
            &self.warn_color,
            &self.err_color,
        ];
        for v in keys {
            self.color_cache
                .entry(v.clone())
                .or_insert_with(|| parse_color(v));
        }
    }

    pub fn load_or_create() -> Self {
        let path = Self::config_path();
        if path.exists() {
            if let Ok(raw) = fs::read_to_string(&path) {
                if let Ok(mut parsed) = toml::from_str::<Theme>(&raw) {
                    parsed.rebuild_cache();
                    return parsed;
                }
            }
            // Do not overwrite user's existing malformed file.
            return Self::default();
        }
        let default = Self::default();
        let _ = default.save();
        default
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        let serialized = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        let header = "# Тема оформления duo (~/.config/duo/theme.toml)\n# Настраивается через /theme в чате или вручную.\n\n";
        crate::platform::write_private_file_atomic(
            &path,
            format!("{header}{serialized}").as_bytes(),
        )
    }

    pub fn c(&self, value: &str) -> Color {
        self.color_cache
            .get(value)
            .copied()
            .unwrap_or_else(|| parse_color(value))
    }
}

/// Parse `#RRGGBB` hex colors or standard terminal color names.
pub fn parse_color(input: &str) -> Color {
    let s = input.trim();
    if let Some(hex) = s.strip_prefix('#') {
        if hex.len() == 6 && hex.is_ascii() {
            if let (Ok(r), Ok(g), Ok(b)) = (
                u8::from_str_radix(&hex[0..2], 16),
                u8::from_str_radix(&hex[2..4], 16),
                u8::from_str_radix(&hex[4..6], 16),
            ) {
                return Color::Rgb(r, g, b);
            }
        }
    }
    if s.eq_ignore_ascii_case("black") {
        Color::Black
    } else if s.eq_ignore_ascii_case("red") {
        Color::Red
    } else if s.eq_ignore_ascii_case("green") {
        Color::Green
    } else if s.eq_ignore_ascii_case("yellow") {
        Color::Yellow
    } else if s.eq_ignore_ascii_case("blue") {
        Color::Blue
    } else if s.eq_ignore_ascii_case("magenta") {
        Color::Magenta
    } else if s.eq_ignore_ascii_case("cyan") {
        Color::Cyan
    } else if s.eq_ignore_ascii_case("gray") || s.eq_ignore_ascii_case("grey") {
        Color::Gray
    } else if s.eq_ignore_ascii_case("darkgray") || s.eq_ignore_ascii_case("darkgrey") {
        Color::DarkGray
    } else if s.eq_ignore_ascii_case("lightred") {
        Color::LightRed
    } else if s.eq_ignore_ascii_case("lightgreen") {
        Color::LightGreen
    } else if s.eq_ignore_ascii_case("lightyellow") {
        Color::LightYellow
    } else if s.eq_ignore_ascii_case("lightblue") {
        Color::LightBlue
    } else if s.eq_ignore_ascii_case("lightmagenta") {
        Color::LightMagenta
    } else if s.eq_ignore_ascii_case("lightcyan") {
        Color::LightCyan
    } else if s.eq_ignore_ascii_case("white") {
        Color::White
    } else {
        Color::Reset
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_color_hex_and_named() {
        assert_eq!(parse_color("#7aa2f7"), Color::Rgb(122, 162, 247));
        assert_eq!(parse_color("Cyan"), Color::Cyan);
        assert_eq!(parse_color("invalid"), Color::Reset);
    }

    #[test]
    fn test_parse_color_multibyte_utf8_no_panic() {
        // 6 bytes of Cyrillic must not panic when slicing hex pairs.
        assert_eq!(parse_color("#абв"), Color::Reset);
        assert_eq!(parse_color("#12аб"), Color::Reset);
    }

    #[test]
    fn test_theme_roundtrip() {
        let t = Theme::from_preset(ThemePreset::Agy);
        assert_eq!(t.input_style, InputBoxStyle::Dividers);
        assert_eq!(t.inline_code_style, InlineCodeStyle::Plain);
        assert_eq!(t.status_layout, StatusBarLayout::Right);

        let codex = Theme::from_preset(ThemePreset::Codex);
        assert_eq!(codex.status_layout, StatusBarLayout::Left);
        assert_eq!(codex.user_msg_style, UserMessageStyle::Strip);

        let raw = toml::to_string_pretty(&t).expect("serialize theme");
        let parsed: Theme = toml::from_str(&raw).expect("parse theme");
        assert_eq!(parsed.name, t.name);
        assert_eq!(parsed.preset, ThemePreset::Agy);
        assert_eq!(parsed.input_style, InputBoxStyle::Dividers);
    }
}
