use super::filters::{
    action_directive, closes_fence, code_fence, file_citation, hidden_xml, inline_code_end,
    link_destination_end, web_citation,
};
use super::math::math_span;

/// Clean the assembled Markdown, so markers split across updates are recognized.
pub fn sanitize_agent_output(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n");
    let mut rest = normalized.as_str();
    let mut out = String::with_capacity(rest.len());

    while !rest.is_empty() {
        let offset = normalized.len() - rest.len();
        if offset == 0 || normalized.as_bytes()[offset - 1] == b'\n' {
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

        if let Some(end) = hidden_xml(rest) {
            rest = &rest[end..];
        } else if let Some(after) = rest.strip_prefix("<proposed_plan>") {
            out.push_str("\n### План\n");
            rest = after.trim_start_matches('\n');
        } else if let Some(after) = rest
            .strip_prefix("</proposed_plan>")
            .or_else(|| rest.strip_prefix("</USER_REQUEST>"))
        {
            if !out.ends_with('\n') && !after.starts_with('\n') {
                out.push('\n');
            }
            rest = after;
        } else if let Some(after) = rest.strip_prefix("<USER_REQUEST>") {
            rest = after.trim_start_matches('\n');
        } else if let Some((end, label)) = file_citation(rest) {
            out.push_str(&label);
            rest = &rest[end..];
        } else if let Some(end) = action_directive(rest).or_else(|| web_citation(rest)) {
            rest = &rest[end..];
        } else if let Some(end) = inline_code_end(rest).or_else(|| link_destination_end(rest)) {
            out.push_str(&rest[..end]);
            rest = &rest[end..];
        } else if let Some((end, formula)) = math_span(rest) {
            out.push_str(&formula);
            rest = &rest[end..];
        } else {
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
    }

    out.trim_matches('\n').to_owned()
}
