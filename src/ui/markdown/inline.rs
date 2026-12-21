use crate::ui::markdown::links::{try_parse_bare_url, try_parse_link};
use crate::ui::markdown::types::{InlineSeg, InlineStyles};
use ratatui::style::{Modifier, Style};

fn find_matching_backticks(chars: &[char], start: usize) -> Option<(usize, usize, String)> {
    let tick_n = chars[start..].iter().take_while(|&&c| c == '`').count();
    if tick_n == 0 {
        return None;
    }
    let mut k = start + tick_n;
    while k < chars.len() {
        if chars[k] == '`' {
            let run = chars[k..].iter().take_while(|&&c| c == '`').count();
            if run == tick_n {
                let mut inner: String = chars[start + tick_n..k].iter().collect();
                if inner.len() >= 2
                    && inner.starts_with(' ')
                    && inner.ends_with(' ')
                    && inner.chars().any(|c| !c.is_whitespace())
                {
                    inner = inner[1..inner.len() - 1].to_string();
                }
                return Some((k + run, tick_n, inner));
            }
            k += run;
        } else {
            k += 1;
        }
    }
    None
}

fn find_closing_delim(
    chars: &[char],
    start: usize,
    dchars: &[char],
    forbid_right_alnum: bool,
) -> Option<usize> {
    let dlen = dchars.len();
    let mut k = start;
    while k + dlen <= chars.len() {
        if chars[k] == '\\' && k + 1 < chars.len() && chars[k + 1].is_ascii_punctuation() {
            k += 2;
            continue;
        }
        if chars[k] == '`' {
            if let Some((after_code, _, _)) = find_matching_backticks(chars, k) {
                k = after_code;
                continue;
            }
        }
        if chars[k..k + dlen] == dchars[..] {
            if k == start {
                k += 1;
                continue;
            }
            let prev_space = chars[k - 1].is_whitespace();
            let after_alnum = chars.get(k + dlen).is_some_and(|c| c.is_alphanumeric());
            if forbid_right_alnum && (prev_space || after_alnum) {
                k += 1;
                continue;
            }
            if !forbid_right_alnum && prev_space {
                k += 1;
                continue;
            }
            return Some(k);
        }
        k += 1;
    }
    None
}

pub(super) fn parse_inline_segments(
    line: &str,
    styles: InlineStyles,
    next_link_id: &mut usize,
) -> Vec<InlineSeg> {
    if !line
        .bytes()
        .any(|b| matches!(b, b'\\' | b'`' | b'[' | b'*' | b'~' | b'_'))
        && !line.contains("://")
    {
        return vec![InlineSeg {
            text: line.to_string(),
            style: styles.base,
            link: None,
        }];
    }
    let chars: Vec<char> = line.chars().collect();
    let mut segs = Vec::new();
    parse_inline_segments_inner(&chars, styles, styles.base, next_link_id, 0, &mut segs);
    if segs.is_empty() {
        segs.push(InlineSeg {
            text: String::new(),
            style: styles.base,
            link: None,
        });
    }
    segs
}

fn parse_inline_segments_inner(
    chars: &[char],
    styles: InlineStyles,
    base_style: Style,
    next_link_id: &mut usize,
    depth: usize,
    segs: &mut Vec<InlineSeg>,
) {
    let mut i = 0;
    let mut buf = String::new();

    let push_buf = |b: &mut String, out: &mut Vec<InlineSeg>, style: Style| {
        if !b.is_empty() {
            out.push(InlineSeg {
                text: std::mem::take(b),
                style,
                link: None,
            });
        }
    };

    while i < chars.len() {
        // Escaped Markdown ASCII punctuation
        if chars[i] == '\\' && i + 1 < chars.len() && chars[i + 1].is_ascii_punctuation() {
            buf.push(chars[i + 1]);
            i += 2;
            continue;
        }
        // Inline multi-backtick `code`
        if chars[i] == '`' {
            if let Some((after_idx, _, inner)) = find_matching_backticks(chars, i) {
                push_buf(&mut buf, segs, base_style);
                let text = if styles.pad_code {
                    format!(" {inner} ")
                } else {
                    inner
                };
                segs.push(InlineSeg {
                    text,
                    style: styles.code,
                    link: None,
                });
                i = after_idx;
                continue;
            }
        }
        // Markdown links [label](url)
        if chars[i] == '[' {
            if let Some((label, url, after_idx)) = try_parse_link(chars, i) {
                push_buf(&mut buf, segs, base_style);
                let id = *next_link_id;
                *next_link_id += 1;
                let link_st = if base_style.add_modifier.contains(Modifier::BOLD) {
                    styles.link.add_modifier(Modifier::BOLD)
                } else {
                    styles.link
                };
                segs.push(InlineSeg {
                    text: label,
                    style: link_st,
                    link: Some((url, id)),
                });
                i = after_idx;
                continue;
            }
        }
        // Bare URLs (https://, http://, file://)
        if matches!(chars[i], 'h' | 'f') {
            if let Some((url, after_idx)) = try_parse_bare_url(chars, i) {
                push_buf(&mut buf, segs, base_style);
                let id = *next_link_id;
                *next_link_id += 1;
                segs.push(InlineSeg {
                    text: url.clone(),
                    style: styles.link,
                    link: Some((url, id)),
                });
                i = after_idx;
                continue;
            }
        }

        if depth < 6 {
            // Bold+Italic ***text***
            if i + 3 < chars.len()
                && chars[i] == '*'
                && chars[i + 1] == '*'
                && chars[i + 2] == '*'
                && !chars[i + 3].is_whitespace()
            {
                if let Some(end) = find_closing_delim(chars, i + 3, &['*', '*', '*'], false) {
                    push_buf(&mut buf, segs, base_style);
                    let mut child_style = if let Some(fg) = styles.bold.fg {
                        base_style.fg(fg)
                    } else {
                        base_style
                    };
                    child_style = child_style.add_modifier(Modifier::BOLD | Modifier::ITALIC);
                    parse_inline_segments_inner(
                        &chars[i + 3..end],
                        styles,
                        child_style,
                        next_link_id,
                        depth + 1,
                        segs,
                    );
                    i = end + 3;
                    continue;
                }
            }
            // Strikethrough ~~text~~
            if i + 2 < chars.len()
                && chars[i] == '~'
                && chars[i + 1] == '~'
                && !chars[i + 2].is_whitespace()
            {
                if let Some(end) = find_closing_delim(chars, i + 2, &['~', '~'], false) {
                    push_buf(&mut buf, segs, base_style);
                    let child_style = styles.strike;
                    parse_inline_segments_inner(
                        &chars[i + 2..end],
                        styles,
                        child_style,
                        next_link_id,
                        depth + 1,
                        segs,
                    );
                    i = end + 2;
                    continue;
                }
            }
            // Bold **text**
            if i + 2 < chars.len()
                && chars[i] == '*'
                && chars[i + 1] == '*'
                && chars[i + 2] != '*'
                && !chars[i + 2].is_whitespace()
            {
                if let Some(end) = find_closing_delim(chars, i + 2, &['*', '*'], false) {
                    push_buf(&mut buf, segs, base_style);
                    let mut child_style = if base_style == styles.base {
                        styles.bold
                    } else {
                        base_style.add_modifier(Modifier::BOLD)
                    };
                    if let Some(fg) = styles.bold.fg {
                        if base_style == styles.base {
                            child_style = child_style.fg(fg);
                        }
                    }
                    parse_inline_segments_inner(
                        &chars[i + 2..end],
                        styles,
                        child_style,
                        next_link_id,
                        depth + 1,
                        segs,
                    );
                    i = end + 2;
                    continue;
                }
            }
            // Italic *text* or _text_ (with flanking word-boundary guard for 2*3*4 and foo_bar_baz)
            if (chars[i] == '*' || chars[i] == '_')
                && i + 1 < chars.len()
                && !chars[i + 1].is_whitespace()
                && chars[i + 1] != chars[i]
                && (i == 0 || !chars[i - 1].is_alphanumeric())
            {
                let delim: &[char] = if chars[i] == '*' { &['*'] } else { &['_'] };
                if let Some(end) = find_closing_delim(chars, i + 1, delim, true) {
                    push_buf(&mut buf, segs, base_style);
                    let child_style = base_style.add_modifier(Modifier::ITALIC);
                    parse_inline_segments_inner(
                        &chars[i + 1..end],
                        styles,
                        child_style,
                        next_link_id,
                        depth + 1,
                        segs,
                    );
                    i = end + 1;
                    continue;
                }
            }
        }

        buf.push(chars[i]);
        i += 1;
    }

    push_buf(&mut buf, segs, base_style);
}
