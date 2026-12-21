use crate::app::state::App;
use std::fs;
use std::path::{Path, PathBuf};

use crate::types::percent_decode;

impl App {
    pub(in crate::app) fn attach_image_path(&mut self, raw_path: &str) {
        let cleaned = raw_path.trim_matches('"').trim_matches('\'');
        if let Some(resolved) = resolve_image_path(cleaned, &self.thread.workspace) {
            let name = Path::new(&resolved)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&resolved)
                .to_string();
            if !self.input.pending_images.contains(&resolved) {
                self.input.pending_images.push(resolved);
            }
            self.set_notice(format!("Прикреплено фото: {name}"));
        } else {
            self.set_notice(format!("Файл не найден или не изображение: {cleaned}"));
        }
    }

    pub(in crate::app) fn handle_paste(&mut self, raw: &str) {
        let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
        let sanitize_single_line = |s: &str| -> String {
            s.chars()
                .map(|c| if c == '\n' { ' ' } else { c })
                .filter(|&c| !c.is_control() || c == ' ')
                .collect()
        };

        if self.modals.any_modal_open() {
            self.viewport.hits.clear();
            let clean = sanitize_single_line(&normalized);
            let m = &mut self.modals;
            if m.confirmation.is_some() {
                return;
            }
            if m.command_palette.open {
                m.command_palette.query.push_str(&clean);
                m.command_palette.selected = 0;
            } else if m.chat_list.open {
                if m.chat_list.renaming {
                    m.chat_list.rename_buf.push_str(&clean);
                } else if !m.chat_list.confirm_delete && m.chat_list.menu.is_none() {
                    m.chat_list.query.push_str(&clean);
                    m.chat_list.selected = 0;
                    m.chat_list.reindex();
                }
            } else if m.model_picker.open {
                m.model_picker.query.push_str(&clean);
                m.model_picker.refilter();
            } else if m.keys_modal.open && m.keys_modal.searching {
                m.keys_modal.search_query.push_str(&clean);
                m.keys_modal.selected = 0;
            } else if m.settings_modal.open && m.settings_modal.editing_text {
                m.settings_modal.text_buf.push_str(&clean);
            }
            return;
        }
        if self.modals.active_permission.is_some() {
            return;
        }
        if let Some(ref mut qv) = self.modals.active_question {
            if qv.typing_custom {
                qv.custom_buf.push_str(&sanitize_single_line(&normalized));
            }
            return;
        }
        if let Some(ref mut pv) = self.modals.active_plan_confirm {
            if pv.typing_revision {
                pv.revision_buf.push_str(&sanitize_single_line(&normalized));
            }
            return;
        }

        if !normalized.contains('\n') {
            let trimmed = normalized.trim().trim_matches('"').trim_matches('\'');
            let candidate = if let Some(rest) = trimmed.strip_prefix("file://") {
                let rest = rest.strip_prefix("localhost").unwrap_or(rest);
                percent_decode(rest)
            } else {
                trimmed.to_string()
            };
            if resolve_image_path(&candidate, &self.thread.workspace).is_some() {
                self.attach_image_path(&candidate);
                return;
            }
        }
        self.insert_str(&normalized);
    }
}
fn is_image_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"
            )
        })
        .unwrap_or(false)
}

fn resolve_image_path(raw: &str, workspace: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let expanded = if let Some(rest) = trimmed.strip_prefix("~/") {
        dirs::home_dir()?.join(rest)
    } else {
        let p = PathBuf::from(trimmed);
        if p.is_absolute() {
            p
        } else {
            Path::new(workspace).join(p)
        }
    };
    if expanded.is_file() && is_image_extension(&expanded) {
        let canonical = fs::canonicalize(&expanded).unwrap_or(expanded);
        Some(canonical.to_string_lossy().to_string())
    } else {
        None
    }
}

pub(in crate::app) fn extract_at_images(text: &str, workspace: &str) -> Vec<String> {
    let mut found = Vec::new();
    for token in text.split_whitespace() {
        let Some(after_at) = token.strip_prefix('@') else {
            continue;
        };
        let clean = after_at.trim_end_matches([',', ';', ')', ']', '"', '\'']);
        if let Some(resolved) = resolve_image_path(clean, workspace) {
            if !found.contains(&resolved) {
                found.push(resolved);
            }
        }
    }
    found
}
