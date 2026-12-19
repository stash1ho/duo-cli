/// Internal blocks that can appear in model output or older saved conversations.
const HIDDEN_TAGS: &[&str] = &[
    "oai-mem-citation",
    "citation_entries",
    "rollout_ids",
    "environment_context",
    "permissions instructions",
    "collaboration_mode",
    "turn_aborted",
    "ADDITIONAL_METADATA",
    "USER_SETTINGS_CHANGE",
    "SYSTEM_MESSAGE",
    "CONTEXT_SUMMARY",
    "system-reminder",
    "think",
    "thought",
    "thinking",
    "antThinking",
    "antml:thinking",
];

const FILE_CITATION: &str = ":codex-file-citation";
const ACTIONS: &[&str] = &[
    "::browser-complete",
    "::git-create-branch",
    "::git-stage",
    "::git-commit",
    "::git-push",
    "::git-create-pr",
    "::git-create-pr-comment",
];

pub(crate) fn code_fence(line: &str) -> Option<(&str, &str)> {
    let text = line.trim_start();
    let marker = *text.as_bytes().first()?;
    if !matches!(marker, b'`' | b'~') {
        return None;
    }
    let count = text.bytes().take_while(|&b| b == marker).count();
    let info = text[count..].trim();
    (count >= 3 && (marker != b'`' || !info.contains('`'))).then_some((&text[..count], info))
}

pub(crate) fn closes_fence(line: &str, marker: &str) -> bool {
    code_fence(line).is_some_and(|(closing, info)| closing.starts_with(marker) && info.is_empty())
}

pub(super) fn inline_code_end(text: &str) -> Option<usize> {
    let count = text.bytes().take_while(|&b| b == b'`').count();
    if count == 0 {
        return None;
    }
    // A code span can cross a soft break, but cannot cross a blank line or a fence.
    let mut offset = count;
    for line in text[count..].split_inclusive('\n') {
        if offset > count && (line.trim().is_empty() || code_fence(line).is_some()) {
            break;
        }
        let mut rest = line;
        while let Some(start) = rest.find('`') {
            let run = rest[start..].bytes().take_while(|&b| b == b'`').count();
            offset += start + run;
            if run == count {
                return Some(offset);
            }
            rest = &rest[start + run..];
        }
        offset += rest.len();
    }
    None
}

/// Return the end of a Markdown link destination starting at `](`.
pub(super) fn link_destination_end(text: &str) -> Option<usize> {
    let rest = text.strip_prefix("](")?;
    let mut depth = 1;
    let mut escaped = false;
    let mut angled = rest.starts_with('<');
    for (i, ch) in rest.char_indices() {
        match ch {
            '\n' => return None,
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '>' if angled => angled = false,
            _ if angled => {}
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 3);
                }
            }
            _ => {}
        }
    }
    None
}

pub(super) fn hidden_xml(text: &str) -> Option<usize> {
    let after_lt = text.strip_prefix('<')?;
    let (closing, name) = after_lt
        .strip_prefix('/')
        .map_or((false, after_lt), |name| (true, name));

    for &tag in HIDDEN_TAGS {
        if !name.is_empty()
            && name.len() < tag.len()
            && tag.starts_with(name)
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':'))
            && text.len() <= tag.len() + 2
        {
            return Some(text.len());
        }
        let Some(after) = name.strip_prefix(tag) else {
            continue;
        };
        if !after.starts_with(|c: char| c.is_whitespace() || matches!(c, '>' | '/')) {
            continue;
        }
        let Some(end) = unquoted_end(after, '>') else {
            return Some(text.len());
        };
        let open_end = text.len() - after.len() + end + 1;
        if closing || after[..end].ends_with('/') {
            return Some(open_end);
        }
        let close = format!("</{tag}>");
        return Some(
            text[open_end..]
                .find(&close)
                .map_or(text.len(), |i| open_end + i + close.len()),
        );
    }
    for tag in ["proposed_plan>", "USER_REQUEST>"] {
        if !name.is_empty()
            && name.len() < tag.len()
            && tag.starts_with(name)
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && text.len() <= tag.len() + 2
        {
            return Some(text.len());
        }
    }
    None
}

fn unquoted_end(text: &str, terminator: char) -> Option<usize> {
    let mut quote = None;
    let mut escaped = false;
    for (i, ch) in text.char_indices() {
        match quote {
            Some(_) if escaped => escaped = false,
            Some(_) if ch == '\\' => escaped = true,
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if matches!(ch, '"' | '\'') => quote = Some(ch),
            None if ch == terminator => return Some(i),
            None => {}
        }
    }
    None
}

pub(super) fn action_directive(text: &str) -> Option<usize> {
    if !text.starts_with("::") {
        return None;
    }
    for directive in ACTIONS {
        if let Some(attrs) = text
            .strip_prefix(directive)
            .and_then(|s| s.strip_prefix('{'))
        {
            return Some(attrs_end(text, attrs).unwrap_or(text.len()));
        }
        if directive.starts_with(text) {
            return Some(text.len());
        }
    }
    None
}

fn attrs_end(text: &str, attrs: &str) -> Option<usize> {
    Some(text.len() - attrs.len() + unquoted_end(attrs, '}')? + 1)
}

pub(super) fn file_citation(text: &str) -> Option<(usize, String)> {
    if let Some(legacy) = text.strip_prefix("〖F:") {
        let Some((citation, _)) = legacy.split_once('〗') else {
            return Some((text.len(), String::new()));
        };
        let (path, lines) = citation.rsplit_once('†').unwrap_or((citation, ""));
        let location = if lines.starts_with('L') && !path.is_empty() {
            format!(":{}", lines.replace('L', ""))
        } else {
            String::new()
        };
        return Some((
            text.len() - legacy.len() + citation.len() + '〗'.len_utf8(),
            file_label(path, &location),
        ));
    }
    if !text.starts_with(":codex-") {
        return None;
    }
    if FILE_CITATION.starts_with(text) {
        return Some((text.len(), String::new()));
    }
    let mut after = text.strip_prefix(FILE_CITATION)?;
    if let Some(label) = after.strip_prefix('[') {
        let Some((_, rest)) = label.split_once(']') else {
            return Some((text.len(), String::new()));
        };
        after = rest;
    }
    let attrs = after.strip_prefix('{')?;
    let Some(end) = attrs_end(text, attrs) else {
        return Some((text.len(), String::new()));
    };
    let attributes = &attrs[..end - 1 - (text.len() - attrs.len())];
    let path = attribute(attributes, "path").unwrap_or("");
    let start = attribute(attributes, "line_range_start");
    let stop = attribute(attributes, "line_range_end");
    let location = match (start, stop, attribute(attributes, "page_number")) {
        (Some(first), Some(last), _) if first != last => format!(":{first}-{last}"),
        (Some(first), _, _) => format!(":{first}"),
        (_, _, Some(page)) => format!(", стр. {page}"),
        _ => String::new(),
    };
    Some((end, file_label(path, &location)))
}

fn attribute<'a>(mut text: &'a str, key: &str) -> Option<&'a str> {
    loop {
        text = text.trim_start();
        let equals = text.find('=')?;
        let name = text[..equals].trim_end();
        text = text[equals + 1..].trim_start();
        let (value, rest) = if text.starts_with(['"', '\'']) {
            let quote = text.as_bytes()[0];
            let mut escaped = false;
            let end = text.as_bytes()[1..].iter().position(|&b| {
                let closes = !escaped && b == quote;
                escaped = !escaped && b == b'\\';
                closes
            })? + 1;
            (&text[1..end], &text[end + 1..])
        } else {
            let end = text.find(char::is_whitespace).unwrap_or(text.len());
            text.split_at(end)
        };
        if name == key {
            return Some(value);
        }
        text = rest;
    }
}

fn file_label(path: &str, location: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let name = path
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path);
    let name = name.replace(['`', '\r', '\n'], " ");
    format!("`📄 {name}{location}`")
}

pub(super) fn web_citation(text: &str) -> Option<usize> {
    let ch = text.chars().next()?;
    match ch {
        '\u{E200}' => Some(
            text.find('\u{E201}')
                .map_or(text.len(), |i| i + '\u{E201}'.len_utf8()),
        ),
        '\u{E201}' | '\u{E202}' => Some(ch.len_utf8()),
        '【' => {
            let inner = &text[ch.len_utf8()..];
            let content = inner.split(['】', '\n']).next().unwrap_or("");
            if content.contains('†')
                || (!content.is_empty()
                    && content.len() <= 3
                    && content.bytes().all(|b| b.is_ascii_digit()))
            {
                let end = ch.len_utf8() + content.len();
                Some(
                    end + if text[end..].starts_with('】') {
                        '】'.len_utf8()
                    } else {
                        0
                    },
                )
            } else {
                None
            }
        }
        _ => None,
    }
}
