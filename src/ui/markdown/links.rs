/// Format a concise user-facing label for a hovered or clicked link.
pub fn short_link_label(url: &str) -> String {
    let trimmed = url.trim();
    let short = if let Some(rest) = trimmed.strip_prefix("file://") {
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        let decoded = crate::store::percent_decode(rest);
        let (path_part, frag) = match decoded.split_once('#') {
            Some((p, f)) => (p, Some(f)),
            None => (decoded.as_str(), None),
        };
        let clean_path = path_part.trim_end_matches('/');
        let base = clean_path
            .rsplit('/')
            .find(|s| !s.is_empty())
            .unwrap_or(clean_path);
        match (base.is_empty(), frag) {
            (false, Some(f)) if !f.is_empty() => format!("{base}#{f}"),
            (false, _) => base.to_string(),
            (true, _) => decoded,
        }
    } else if let Some(rest) = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
    {
        rest.trim_end_matches('/').to_string()
    } else {
        trimmed.to_string()
    };
    crate::types::truncate_chars(&short, 28)
}

fn chars_match_prefix(chars: &[char], idx: usize, prefix: &str) -> bool {
    let mut k = idx;
    for expected in prefix.chars() {
        if chars.get(k) != Some(&expected) {
            return false;
        }
        k += 1;
    }
    true
}

pub(super) fn try_parse_bare_url(chars: &[char], idx: usize) -> Option<(String, usize)> {
    let at_boundary =
        idx == 0 || matches!(chars[idx - 1], ' ' | '\t' | '(' | '[' | '<' | '"' | '\'');
    if !at_boundary {
        return None;
    }
    let scheme_len = if chars_match_prefix(chars, idx, "https://") {
        8
    } else if chars_match_prefix(chars, idx, "http://") || chars_match_prefix(chars, idx, "file://")
    {
        7
    } else {
        return None;
    };

    let mut end = idx + scheme_len;
    while end < chars.len() {
        let ch = chars[end];
        if ch.is_whitespace() || matches!(ch, '>' | '"' | '\'') {
            break;
        }
        end += 1;
    }

    while end > idx + scheme_len {
        let last = chars[end - 1];
        if matches!(last, '.' | ',' | ';' | ':' | '!' | '?') {
            end -= 1;
            continue;
        }
        if last == ')' {
            let open_n = chars[idx..end].iter().filter(|&&c| c == '(').count();
            let close_n = chars[idx..end].iter().filter(|&&c| c == ')').count();
            if close_n > open_n {
                end -= 1;
                continue;
            }
        }
        if last == ']' {
            let open_n = chars[idx..end].iter().filter(|&&c| c == '[').count();
            let close_n = chars[idx..end].iter().filter(|&&c| c == ']').count();
            if close_n > open_n {
                end -= 1;
                continue;
            }
        }
        break;
    }

    if end <= idx + scheme_len {
        return None;
    }
    let url: String = chars[idx..end].iter().collect();
    Some((url, end))
}

pub(super) fn try_parse_link(
    chars: &[char],
    open_bracket: usize,
) -> Option<(String, String, usize)> {
    let close_bracket = (open_bracket + 1..chars.len()).find(|&k| chars[k] == ']')?;
    if close_bracket + 1 >= chars.len() || chars[close_bracket + 1] != '(' {
        return None;
    }
    let mut depth = 1usize;
    let mut close_paren = None;
    for k in close_bracket + 2..chars.len() {
        match chars[k] {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    close_paren = Some(k);
                    break;
                }
            }
            _ => {}
        }
    }
    let close_paren = close_paren?;
    let label: String = chars[open_bracket + 1..close_bracket].iter().collect();
    let url: String = chars[close_bracket + 2..close_paren].iter().collect();
    let trimmed_url = url.trim();
    if label.trim().is_empty()
        || trimmed_url.is_empty()
        || trimmed_url.chars().any(char::is_whitespace)
    {
        return None;
    }
    let clean_label = label.trim_matches('`').to_string();
    Some((clean_label, trimmed_url.to_string(), close_paren + 1))
}
