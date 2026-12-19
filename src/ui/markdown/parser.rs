use crate::theme::Theme;
use ratatui::style::Color;

pub(super) fn parse_heading(trimmed: &str) -> Option<&str> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) && trimmed.as_bytes().get(hashes) == Some(&b' ') {
        Some(trimmed[hashes + 1..].trim())
    } else {
        None
    }
}

pub(super) fn parse_list_prefix(raw_line: &str) -> Option<(usize, String, &str)> {
    let leading = raw_line.chars().take_while(|&c| c == ' ').count();
    let t = &raw_line[leading..];
    if t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ") {
        return Some((leading, "• ".to_string(), &t[2..]));
    }
    let digits = t.bytes().take_while(|b| b.is_ascii_digit()).count();
    if (1..=4).contains(&digits) {
        let rest = &t[digits..];
        if let Some(after) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            let delim = rest.as_bytes()[0] as char;
            return Some((leading, format!("{}{} ", &t[..digits], delim), after));
        }
    }
    None
}

pub(super) fn parse_alert_header<'a>(
    line: &'a str,
    theme: &Theme,
) -> Option<(&'static str, Color, &'a str)> {
    let t = line.trim();
    let specs: [(&str, &str, &str); 5] = [
        ("[!NOTE]", "ℹ NOTE", &theme.accent),
        ("[!TIP]", "💡 TIP", &theme.ok_color),
        ("[!IMPORTANT]", "❗ IMPORTANT", &theme.orch_color),
        ("[!WARNING]", "⚠ WARNING", &theme.warn_color),
        ("[!CAUTION]", "⛔ CAUTION", &theme.err_color),
    ];
    for (tag, label, hex) in specs {
        if let Some(rest) = t.strip_prefix(tag) {
            return Some((label, theme.c(hex), rest.trim()));
        }
    }
    None
}

pub(super) fn is_horizontal_rule(trimmed: &str) -> bool {
    let non_space: Vec<char> = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if non_space.len() < 3 {
        return false;
    }
    let first = non_space[0];
    matches!(first, '-' | '*' | '_') && non_space.iter().all(|&c| c == first)
}
