use super::ActionId;
use crate::config::KeymapProfile;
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
        ActionId::PrevToolGroup => &["Alt+["],
        ActionId::NextToolGroup => &["Alt+]"],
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
        ActionId::DisplayStandard
        | ActionId::DisplayMinimal
        | ActionId::DisplayFocus
        | ActionId::ClearChat
        | ActionId::ForkChat
        | ActionId::ExportChat
        | ActionId::ModeGemini
        | ActionId::ModeGpt
        | ActionId::ModeOrch
        | ActionId::ToggleBash => &[],
    }
}
