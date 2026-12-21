use super::ActionId;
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
