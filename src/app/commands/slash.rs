use crate::app::state::App;
use crate::config::{write_project_config_template, BusySendMode};
use crate::store::{fork_thread, save_thread_export};
use crate::theme::{Theme, ThemePreset};
use crate::types::{ChatMode, OrchDirection, SafetyMode};

impl App {
    pub(in crate::app) fn handle_slash_command(&mut self, cmd: &str) {
        let mut parts = cmd.split_whitespace();
        let name = parts.next().unwrap_or("");
        let arg = parts.next().unwrap_or("");

        match name {
            "/help" => {
                self.push_system_message(
                    "Команды: /palette (^P / Alt+P), /chats (^R / Alt+H), /find (^F / ^/), /diff (^D / Alt+V), /model (Alt+M / F2), /keys (F1 / ?), /settings (F4), /theme (Alt+T), /usage (Alt+U), /compact (Alt+Z / F8), /tools (^T), /tasks (^G), /mode [plan|safe|auto] (Alt+S), /orch [gemini|gpt] (^O), /gemini, /gpt, /send-mode (Alt+I), /bash (!), /img (^V), /fork, /export, /new (^N), /clear, /project-config, /help, /quit (F10 / ^Q)"
                        .into(),
                );
            }
            "/palette" | "/cmd" | "/commands" => self.open_command_palette(),
            "/tools" => {
                self.show_tool_details = !self.show_tool_details;
                self.set_notice(if self.show_tool_details {
                    "Показаны все шаги инструментов"
                } else {
                    "Шаги инструментов свёрнуты"
                });
            }
            "/compact" | "/zen" => self.toggle_compact_ui(),
            "/immediate" | "/steer" => {
                self.set_busy_send_mode(BusySendMode::SendImmediately);
            }
            "/queue" => {
                self.set_busy_send_mode(BusySendMode::Queue);
            }
            "/send-mode" => match arg.to_ascii_lowercase().as_str() {
                "immediate" | "imm" | "now" | "steer" | "сразу" => {
                    self.set_busy_send_mode(BusySendMode::SendImmediately);
                }
                "queue" | "q" | "очередь" => {
                    self.set_busy_send_mode(BusySendMode::Queue);
                }
                "" => self.toggle_busy_send_mode(),
                _ => self.set_notice("Использование: /send-mode [queue|immediate] (или Alt+I)"),
            },
            "/gemini" | "/agy" => {
                self.set_mode(ChatMode::Gemini);
                self.set_notice("Режим: Gemini (agy)");
            }
            "/gpt" | "/codex" => {
                self.set_mode(ChatMode::Gpt);
                self.set_notice("Режим: GPT (codex)");
            }
            "/chats" => self.open_chat_list(),
            "/find" | "/search" => {
                let raw = cmd.strip_prefix(name).map(str::trim).unwrap_or("");
                self.open_search((!raw.is_empty()).then_some(raw));
            }
            "/export" => {
                let raw = cmd.strip_prefix(name).map(str::trim).unwrap_or("");
                match save_thread_export(&self.thread, (!raw.is_empty()).then_some(raw)) {
                    Ok(path) => {
                        let msg = format!("Диалог экспортирован в {}", path.display());
                        self.push_system_message(msg.clone());
                        self.set_notice(msg);
                    }
                    Err(e) => {
                        self.push_system_message(format!("Ошибка экспорта: {e}"));
                    }
                }
            }
            "/fork" => {
                if self.agent.busy_label.is_some() {
                    self.set_notice("Дождитесь завершения или нажмите Esc перед /fork");
                    return;
                }
                self.spawn_save_thread();
                let raw = cmd.strip_prefix(name).map(str::trim).unwrap_or("");
                let forked = fork_thread(&self.thread, (!raw.is_empty()).then_some(raw));
                let title = forked.title.clone();
                self.thread.replace(forked);
                self.tasks.clear();
                self.agent.queued_prompts.clear();
                self.clear_pending_images();
                self.selection.mouse = None;
                self.viewport.clear_cache();
                self.close_search();
                self.scroll_to_bottom();
                self.sync_history_from_thread();
                self.spawn_save_thread();
                self.push_system_message(format!("Создана ветка диалога: {title}"));
                self.set_notice(format!("Ветка создана: {title}"));
            }
            "/diff" => self.open_diff_modal(),
            "/project-config" | "/project" => match arg.to_ascii_lowercase().as_str() {
                "init" => match write_project_config_template(&self.thread.workspace) {
                    Ok(path) => {
                        self.reload_project_config(false);
                        let msg = format!("Конфиг проекта: {}", path.display());
                        self.push_system_message(msg.clone());
                        self.set_notice(msg);
                    }
                    Err(e) => {
                        self.push_system_message(format!("Ошибка создания .duo.toml: {e}"));
                    }
                },
                "reload" => {
                    self.reload_project_config(true);
                    let msg = match &self.active_project_config {
                        Some(p) => format!("Загружен .duo.toml: {}", p.display()),
                        None => {
                            "Локальный .duo.toml не найден (используются общие настройки)".into()
                        }
                    };
                    self.push_system_message(msg.clone());
                    self.set_notice(msg);
                }
                "" | "status" => {
                    let msg = match &self.active_project_config {
                        Some(p) => format!(
                            "Активен проектный конфиг: {} (/project-config reload чтобы перечитать)",
                            p.display()
                        ),
                        None => {
                            "Проектный .duo.toml не найден. Введите /project-config init для создания шаблона.".into()
                        }
                    };
                    self.push_system_message(msg);
                }
                _ => {
                    self.set_notice("Использование: /project-config [status|init|reload]");
                }
            },
            "/keys" | "/shortcuts" => self.open_keys_modal(),
            "/settings" | "/config" => self.modals.settings_modal.open_with(&self.base_config),
            "/model" | "/models" => self.open_model_picker(),
            "/new" => self.new_chat(),
            "/clear" => {
                self.thread.messages.clear();
                self.thread.last_synced_agy_idx = 0;
                self.thread.last_synced_codex_idx = 0;
                self.thread.agy_session_id = None;
                self.thread.codex_session_id = None;
                self.tasks.clear();
                self.agent.queued_prompts.clear();
                self.clear_pending_images();
                self.selection.mouse = None;
                self.close_search();
                self.scroll_to_bottom();
                self.viewport.clear_cache();
                self.sync_history_from_thread();
                self.save_or_clear_current_thread();
            }
            "/tasks" => {
                self.tasks_expanded = !self.tasks_expanded;
                if self.tasks.is_empty() {
                    self.set_notice("Активных шагов пока нет");
                } else {
                    self.set_notice(if self.tasks_expanded {
                        "Панель шагов развёрнута"
                    } else {
                        "Панель шагов свёрнута"
                    });
                }
            }
            "/theme" => match arg.to_ascii_lowercase().as_str() {
                "" => {
                    self.modals.theme_picker.open_with(&self.theme);
                }
                "reload" => {
                    self.theme = Theme::load_or_create();
                    self.set_notice(format!("Тема загружена: {}", self.theme.name));
                }
                "codex" => {
                    self.theme = Theme::from_preset(ThemePreset::Codex);
                    match self.theme.save() {
                        Ok(()) => self.set_notice("Применена тема Codex (сохранена)"),
                        Err(e) => {
                            self.set_notice(format!("Тема Codex применена, но не сохранена: {e}"))
                        }
                    }
                }
                "agy" => {
                    self.theme = Theme::from_preset(ThemePreset::Agy);
                    match self.theme.save() {
                        Ok(()) => self.set_notice("Применена тема AGY (сохранена)"),
                        Err(e) => {
                            self.set_notice(format!("Тема AGY применена, но не сохранена: {e}"))
                        }
                    }
                }
                "midnight" => {
                    self.theme = Theme::from_preset(ThemePreset::Midnight);
                    match self.theme.save() {
                        Ok(()) => self.set_notice("Применена тема Midnight (сохранена)"),
                        Err(e) => self
                            .set_notice(format!("Тема Midnight применена, но не сохранена: {e}")),
                    }
                }
                _ => {
                    self.set_notice("Использование: /theme [codex|agy|midnight|reload]");
                }
            },
            "/plan-confirm" => {
                self.base_config.confirm_orch_plan = !self.base_config.confirm_orch_plan;
                if let Err(e) = self.base_config.save() {
                    self.set_notice(format!("Ошибка сохранения настройки: {e}"));
                }
                self.config.confirm_orch_plan = self.base_config.confirm_orch_plan;
                self.push_system_message(format!(
                    "Подтверждение плана оркестратора: {}",
                    if self.config.confirm_orch_plan {
                        "ВКЛ"
                    } else {
                        "ВЫКЛ"
                    }
                ));
            }
            "/orch" => {
                self.set_mode(ChatMode::Orch);
                match arg.to_ascii_lowercase().as_str() {
                    "gpt" | "codex" => self.orch_dir = OrchDirection::GptToGemini,
                    "gemini" | "agy" => self.orch_dir = OrchDirection::GeminiToGpt,
                    _ => {}
                }
                self.set_notice(format!("Режим: Orch ({})", self.orch_dir.label()));
            }
            "/mode" => match arg.to_ascii_lowercase().as_str() {
                "plan" => self.safety = SafetyMode::Plan,
                "safe" => self.safety = SafetyMode::Safe,
                "auto" => self.safety = SafetyMode::Auto,
                _ => self.safety = self.safety.next(),
            },
            "/usage" | "/limits" => {
                self.spawn_quota_refresh();
                self.spawn_agy_usage_fetch();
                self.modals.usage_modal.scroll = 0;
                self.modals.usage_modal.open = true;
            }
            "/bash" | "/sh" => {
                let raw_arg = cmd.strip_prefix(name).map(str::trim).unwrap_or("");
                if raw_arg.is_empty() {
                    let next = !self.input.bash_mode;
                    self.set_bash_mode(next);
                    self.set_notice(if self.input.bash_mode {
                        "Режим BASH (!) — Enter выполнить, Esc / Backspace выйти"
                    } else {
                        "Выход из режима BASH"
                    });
                } else {
                    self.start_bash_command(raw_arg.to_string());
                }
            }
            "/img" | "/image" => {
                let raw_arg = cmd.strip_prefix(name).map(str::trim).unwrap_or("");
                if raw_arg.eq_ignore_ascii_case("clear") {
                    self.clear_pending_images();
                    self.set_notice("Вложения очищены");
                } else if raw_arg.is_empty() {
                    self.paste_from_clipboard();
                } else {
                    self.attach_image_path(raw_arg);
                }
            }
            "/quit" | "/exit" => self.should_quit = true,
            _ => {
                self.push_system_message(format!("Неизвестная команда: {name}. Введите /help"));
            }
        }
    }
}
