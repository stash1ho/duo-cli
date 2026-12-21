use super::filters::{
    action_directive, closes_fence, code_fence, file_citation, hidden_xml, inline_code_end,
    link_destination_end, web_citation,
};
use super::math::math_span;
use std::borrow::Cow;

#[inline]
fn is_sanitize_trigger(b: u8) -> bool {
    matches!(
        b,
        b'<' | b':' | b'`' | b']' | b'$' | b'\\' | b'\n' | 0xE3 | 0xEE
    )
}

/// Clean the assembled Markdown, so markers split across updates are recognized.
pub fn sanitize_agent_output(raw: &str) -> String {
    let normalized: Cow<'_, str> = if raw.contains("\r\n") {
        Cow::Owned(raw.replace("\r\n", "\n"))
    } else {
        Cow::Borrowed(raw)
    };
    let norm_bytes = normalized.as_bytes();
    let mut rest = normalized.as_ref();
    let mut out = String::with_capacity(rest.len());

    while !rest.is_empty() {
        let offset = normalized.len() - rest.len();
        if offset == 0 || norm_bytes[offset - 1] == b'\n' {
            let first_non_ws = rest
                .as_bytes()
                .iter()
                .find(|&&b| b != b' ' && b != b'\t')
                .copied();
            if matches!(first_non_ws, Some(b'`' | b'~')) {
                let line = rest.lines().next().unwrap_or("");
                if let Some((marker, info)) = code_fence(line) {
                    let mut lines = rest.split_inclusive('\n');
                    let first = lines.next().unwrap();
                    let mut end = first.len();
                    for line in lines {
                        end += line.len();
                        if closes_fence(line, marker) {
                            break;
                        }
                    }
                    let _ = info;
                    out.push_str(&rest[..end]);
                    rest = &rest[end..];
                    continue;
                }
            }
        }

        let first = rest.as_bytes()[0];
        if !is_sanitize_trigger(first) {
            let plain_len = rest.as_bytes()[1..]
                .iter()
                .position(|&b| is_sanitize_trigger(b))
                .map_or(rest.len(), |p| p + 1);
            out.push_str(&rest[..plain_len]);
            rest = &rest[plain_len..];
            continue;
        }

        match first {
            b'<' => {
                if let Some(end) = hidden_xml(rest) {
                    rest = &rest[end..];
                    continue;
                } else if let Some(after) = rest.strip_prefix("<proposed_plan>") {
                    out.push_str("\n### План\n");
                    rest = after.trim_start_matches('\n');
                    continue;
                } else if let Some(after) = rest
                    .strip_prefix("</proposed_plan>")
                    .or_else(|| rest.strip_prefix("</USER_REQUEST>"))
                {
                    if !out.ends_with('\n') && !after.starts_with('\n') {
                        out.push('\n');
                    }
                    rest = after;
                    continue;
                } else if let Some(after) = rest.strip_prefix("<USER_REQUEST>") {
                    rest = after.trim_start_matches('\n');
                    continue;
                }
            }
            b':' => {
                if let Some((end, label)) = file_citation(rest) {
                    out.push_str(&label);
                    rest = &rest[end..];
                    continue;
                } else if let Some(end) = action_directive(rest) {
                    rest = &rest[end..];
                    continue;
                }
            }
            0xE3 => {
                if let Some((end, label)) = file_citation(rest) {
                    out.push_str(&label);
                    rest = &rest[end..];
                    continue;
                } else if let Some(end) = web_citation(rest) {
                    rest = &rest[end..];
                    continue;
                }
            }
            0xEE => {
                if let Some(end) = web_citation(rest) {
                    rest = &rest[end..];
                    continue;
                }
            }
            b'`' => {
                if let Some(end) = inline_code_end(rest) {
                    out.push_str(&rest[..end]);
                    rest = &rest[end..];
                    continue;
                }
            }
            b']' => {
                if let Some(end) = link_destination_end(rest) {
                    out.push_str(&rest[..end]);
                    rest = &rest[end..];
                    continue;
                }
            }
            b'$' | b'\\' => {
                if let Some((end, formula)) = math_span(rest) {
                    out.push_str(&formula);
                    rest = &rest[end..];
                    continue;
                }
            }
            _ => {}
        }

        let ch = rest.chars().next().unwrap();
        if ch != '\n' || !out.ends_with("\n\n") {
            out.push(ch);
        }
        rest = &rest[ch.len_utf8()..];
        // Keep escaped Markdown syntax literal, including a doubled backslash.
        if ch == '\\' && rest.starts_with(|c: char| c.is_ascii_punctuation()) {
            out.push(rest.as_bytes()[0] as char);
            rest = &rest[1..];
        }
    }

    out.trim_matches('\n').to_owned()
}
