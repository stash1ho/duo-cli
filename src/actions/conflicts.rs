#[cfg(test)]
use super::default_bindings;
use super::{effective_all_keys, format_key_stroke, parse_key_combo, ActionId, KeyStroke, ACTIONS};
use crate::config::KeymapProfile;
use crossterm::event::{KeyCode, KeyModifiers};
use std::collections::HashMap;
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

pub(super) fn reserved_editor_binding(
    stroke: KeyStroke,
    profile: KeymapProfile,
) -> Option<&'static str> {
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
