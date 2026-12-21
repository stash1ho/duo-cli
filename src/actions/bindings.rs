use super::{default_bindings, ru_to_latin, ActionId, ACTIONS};
use crate::config::KeymapProfile;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::HashMap;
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

fn custom_stroke(id: ActionId, custom: &HashMap<String, String>) -> Option<KeyStroke> {
    if custom.is_empty() || !id.spec().rebindable {
        return None;
    }
    let stroke = parse_key_combo(custom.get(id.config_key())?)?;
    validate_custom_binding(KeyEvent::new(stroke.code, stroke.modifiers)).ok()
}
pub(crate) fn custom_owner(
    stroke: KeyStroke,
    custom: &HashMap<String, String>,
) -> Option<ActionId> {
    if custom.is_empty() {
        return None;
    }
    ACTIONS
        .iter()
        .find(|s| custom_stroke(s.id, custom) == Some(stroke))
        .map(|s| s.id)
}

pub fn effective_primary_key(
    id: ActionId,
    profile: KeymapProfile,
    custom: &HashMap<String, String>,
) -> Option<String> {
    if custom.is_empty() {
        return default_bindings(id, profile).first().map(|s| s.to_string());
    }
    effective_all_keys(id, profile, custom).into_iter().next()
}
pub fn effective_all_keys(
    id: ActionId,
    profile: KeymapProfile,
    custom: &HashMap<String, String>,
) -> Vec<String> {
    if let Some(stroke) = custom_stroke(id, custom) {
        return (custom_owner(stroke, custom) == Some(id))
            .then(|| format_key_stroke(stroke))
            .into_iter()
            .collect();
    }
    default_bindings(id, profile)
        .iter()
        .filter(|s| {
            custom.is_empty()
                || parse_key_combo(s).is_some_and(|k| custom_owner(k, custom).is_none())
        })
        .map(|s| s.to_string())
        .collect()
}
pub fn is_customized(id: ActionId, custom: &HashMap<String, String>) -> bool {
    custom_stroke(id, custom).is_some()
}
pub fn match_action(
    ev: KeyEvent,
    profile: KeymapProfile,
    custom: &HashMap<String, String>,
) -> Option<ActionId> {
    let stroke = KeyStroke::from_event(ev);
    custom_owner(stroke, custom).or_else(|| {
        ACTIONS
            .iter()
            .find(|s| {
                s.rebindable
                    && custom_stroke(s.id, custom).is_none()
                    && default_bindings(s.id, profile)
                        .iter()
                        .any(|k| parse_key_combo(k) == Some(stroke))
            })
            .map(|s| s.id)
    })
}
