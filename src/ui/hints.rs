use crate::actions::{effective_primary_key, ActionId};
use crate::types::ChatMode;
use crate::ui::chrome::fit_key_hints;
use crate::ui::view::UiView;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::widgets::Paragraph;
use ratatui::Frame;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiContext {
    CommandPalette,
    ChatList,
    ModelPicker,
    UsageModal,
    ThemePicker,
    SettingsModal,
    DiffModal,
    KeysModal,
    PermissionOverlay,
    QuestionOverlay,
    PlanConfirmOverlay,
    SearchTyping,
    SearchNav,
    Completion,
    Selection,
    Bash,
    Streaming,
    Queued,
    Orchestration,
    Normal,
}

pub fn resolve_ui_context(view: &UiView<'_>) -> UiContext {
    if view.command_palette.open {
        UiContext::CommandPalette
    } else if view.chat_list.open {
        UiContext::ChatList
    } else if view.model_picker.open {
        UiContext::ModelPicker
    } else if view.usage_modal.open {
        UiContext::UsageModal
    } else if view.theme_picker.open {
        UiContext::ThemePicker
    } else if view.settings_modal.open {
        UiContext::SettingsModal
    } else if view.diff_modal.open {
        UiContext::DiffModal
    } else if view.keys_modal.open {
        UiContext::KeysModal
    } else if view.active_permission.is_some() {
        UiContext::PermissionOverlay
    } else if view.active_question.is_some() {
        UiContext::QuestionOverlay
    } else if view.active_plan_confirm.is_some() {
        UiContext::PlanConfirmOverlay
    } else if view.search.as_ref().is_some_and(|s| s.typing) {
        UiContext::SearchTyping
    } else if view.search.is_some() {
        UiContext::SearchNav
    } else if view.completion.active {
        UiContext::Completion
    } else if view.feed_selection.is_some()
        || view.input_mouse_selection.is_some()
        || view.input_key_selection.is_some()
    {
        UiContext::Selection
    } else if view.bash_mode {
        UiContext::Bash
    } else if view.busy_label.is_some() {
        UiContext::Streaming
    } else if view.queued_preview.is_some() {
        UiContext::Queued
    } else if view.mode == ChatMode::Orch {
        UiContext::Orchestration
    } else {
        UiContext::Normal
    }
}

pub fn build_context_hints(view: &UiView<'_>) -> Vec<(String, &'static str)> {
    let key = |id: ActionId, fallback: &str| -> String {
        effective_primary_key(id, view.config.keymap_profile, &view.config.custom_keybinds)
            .unwrap_or_else(|| fallback.to_string())
    };
    let s = |k: &str, label: &'static str| (k.to_string(), label);

    match resolve_ui_context(view) {
        UiContext::CommandPalette => vec![
            s("↑/↓", "выбор"),
            s("Enter", "выполнить"),
            s("Esc", "закрыть"),
        ],
        UiContext::ChatList => vec![
            s("Enter", "открыть"),
            s("F2", "переименовать"),
            s("Ctrl+P", "закрепить"),
            s("Del", "удалить"),
            s("Tab", "область"),
            s("Esc", "закрыть"),
        ],
        UiContext::ModelPicker => vec![
            s("↑/↓", "модель"),
            s("←/→", "effort"),
            s("Tab", "вкладка"),
            s("Enter", "применить"),
            s("Esc", "отмена"),
        ],
        UiContext::UsageModal => vec![
            s("↑/↓", "прокрутка"),
            s("r", "обновить"),
            s("q/Esc", "закрыть"),
        ],
        UiContext::ThemePicker => vec![
            s("↑/↓", "пункт"),
            s("←/→", "изменить"),
            s("Tab", "раздел"),
            s("Enter", "сохранить"),
            s("Esc", "отмена"),
        ],
        UiContext::SettingsModal => vec![
            s("↑/↓", "параметр"),
            s("←/→", "значение"),
            s("1-4/Tab", "раздел"),
            s("Enter", "сохранить"),
            s("Esc", "отмена"),
        ],
        UiContext::DiffModal => vec![
            s("←/→", "файл"),
            s("↑/↓", "прокрутка"),
            s("c", "копировать"),
            s("q/Esc", "закрыть"),
        ],
        UiContext::KeysModal => vec![
            s("Enter", "назначить"),
            s("Del", "сброс"),
            s("p", "профиль"),
            s("/", "поиск"),
            s("Tab", "вкладки"),
            s("Esc", "закрыть"),
        ],
        UiContext::PermissionOverlay => vec![
            s("↑/↓", "вариант"),
            s("y/д", "разрешить"),
            s("n/н", "отклонить"),
            s("Enter", "подтвердить"),
            s("Esc", "отмена"),
        ],
        UiContext::QuestionOverlay => vec![
            s("↑/↓", "вариант"),
            s("Space", "отметить"),
            s("1-9", "быстрый выбор"),
            s("Enter", "ответить"),
            s("Esc", "отмена"),
        ],
        UiContext::PlanConfirmOverlay => vec![
            s("1/y/д", "выполнить"),
            s("2", "правки"),
            s("3/n/н", "отмена"),
            s("Enter", "подтвердить"),
        ],
        UiContext::SearchTyping => vec![
            s("Enter", "найти"),
            s("↑/↓", "совпадение"),
            s("Esc", "закрыть"),
        ],
        UiContext::SearchNav => vec![
            s("n/N", "след./пред."),
            s("F3", "далее"),
            s("/", "новый запрос"),
            s("Esc", "закрыть"),
        ],
        UiContext::Completion => vec![
            s("↑/↓", "выбор"),
            s("Tab/Enter", "подставить"),
            s("Esc", "скрыть"),
        ],
        UiContext::Selection => vec![
            s("Ctrl+C", "копировать"),
            s("Ctrl+X", "вырезать"),
            s("Esc", "снять выделение"),
        ],
        UiContext::Bash => vec![
            s("Enter", "выполнить"),
            s("↑/↓", "история"),
            s("Esc", "выход из Bash"),
        ],
        UiContext::Streaming => vec![
            s("Esc", "стоп"),
            (key(ActionId::ToggleSendMode, "Alt+I"), "очередь/сразу"),
            (key(ActionId::ToggleTasks, "Ctrl+G"), "шаги"),
            (key(ActionId::CommandPalette, "Ctrl+P"), "команды"),
        ],
        UiContext::Queued => vec![
            s("Alt+↑", "вернуть в ввод"),
            s("Enter", "добавить"),
            (key(ActionId::CommandPalette, "Ctrl+P"), "команды"),
            (key(ActionId::OpenChats, "Ctrl+R"), "чаты"),
        ],
        UiContext::Orchestration => vec![
            (key(ActionId::CommandPalette, "Ctrl+P"), "команды"),
            (key(ActionId::ToggleOrchDir, "Ctrl+O"), "направление"),
            (key(ActionId::CycleSafety, "Alt+S"), "защита"),
            (key(ActionId::OpenModels, "Alt+M"), "модели"),
            (key(ActionId::OpenDiff, "Ctrl+D"), "diff"),
            (key(ActionId::OpenKeys, "F1"), "клавиши"),
        ],
        UiContext::Normal => vec![
            (key(ActionId::CommandPalette, "Ctrl+P"), "команды"),
            (key(ActionId::OpenChats, "Ctrl+R"), "чаты"),
            (key(ActionId::OpenModels, "Alt+M"), "модели"),
            (key(ActionId::CycleChatMode, "Shift+Tab"), "режим"),
            (key(ActionId::CycleSafety, "Alt+S"), "защита"),
            (key(ActionId::OpenKeys, "F1"), "клавиши"),
            (key(ActionId::ToggleCompactUi, "Alt+Z"), "компакт."),
        ],
    }
}

pub fn render_hint_bar(f: &mut Frame, area: Rect, view: &UiView<'_>) {
    if area.height == 0 || area.width < 16 {
        return;
    }
    let items = build_context_hints(view);
    let line = fit_key_hints(&items, area.width, view.theme);
    f.render_widget(
        Paragraph::new(line).style(Style::default().bg(view.theme.c(&view.theme.bg))),
        area,
    );
}
