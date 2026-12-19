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
    code_fence(line)
        .is_some_and(|(closing, info)| closing.starts_with(marker) && info.is_empty())
}

pub(crate) fn inline_code_end(text: &str) -> Option<usize> {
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
pub(crate) fn link_destination_end(text: &str) -> Option<usize> {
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

fn hidden_xml(text: &str) -> Option<usize> {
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
        return Some(text[open_end..].find(&close).map_or(text.len(), |i| {
            open_end + i + close.len()
        }));
    }
    for tag in ["proposed_plan>", "USER_REQUEST>"] {
        if !name.is_empty()
            && name.len() < tag.len()
            && tag.starts_with(name)
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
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

fn action_directive(text: &str) -> Option<usize> {
    if !text.starts_with("::") {
        return None;
    }
    for directive in ACTIONS {
        if let Some(attrs) = text.strip_prefix(directive).and_then(|s| s.strip_prefix('{')) {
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

fn file_citation(text: &str) -> Option<(usize, String)> {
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
        return Some((text.len() - legacy.len() + citation.len() + '〗'.len_utf8(), file_label(path, &location)));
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
    let name = path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(path);
    let name = name.replace(['`', '\r', '\n'], " ");
    format!("`📄 {name}{location}`")
}

fn web_citation(text: &str) -> Option<usize> {
    let ch = text.chars().next()?;
    match ch {
        '\u{E200}' => Some(text.find('\u{E201}').map_or(text.len(), |i| i + '\u{E201}'.len_utf8())),
        '\u{E201}' | '\u{E202}' => Some(ch.len_utf8()),
        '【' => {
            let inner = &text[ch.len_utf8()..];
            let content = inner.split(['】', '\n']).next().unwrap_or("");
            if content.contains('†')
                || (!content.is_empty() && content.len() <= 3 && content.bytes().all(|b| b.is_ascii_digit()))
            {
                let end = ch.len_utf8() + content.len();
                Some(end + if text[end..].starts_with('】') { '】'.len_utf8() } else { 0 })
            } else {
                None
            }
        }
        _ => None,
    }
}

fn math_span(text: &str) -> Option<(usize, String)> {
    let (open, close, display) = match text.as_bytes().first()? {
        b'\\' if text.starts_with("\\[") => ("\\[", "\\]", true),
        b'\\' if text.starts_with("\\(") => ("\\(", "\\)", false),
        b'$' if text.starts_with("$$") => ("$$", "$$", true),
        b'$' => ("$", "$", false),
        _ => return None,
    };
    let after = &text[open.len()..];
    let body = if display { after } else { after.split('\n').next().unwrap_or("") };
    let end = find_unescaped(body, close);
    if open == "$"
        && (after.starts_with(char::is_whitespace)
            || end.is_some_and(|i| {
                i == 0
                    || body[..i].ends_with(char::is_whitespace)
                    || body[i + 1..]
                        .starts_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '$'))
            }))
    {
        return None;
    }
    let (formula, consumed) = match end {
        Some(i) => (&body[..i], i + close.len()),
        None if open.starts_with('\\') => {
            if body.contains("\n\n") || body.len() > 256 {
                return None;
            }
            (body, body.len())
        }
        None => return None,
    };
    let mut chars = formula.trim().chars().peekable();
    Some((open.len() + consumed, format_math(&mut chars, 0).trim().to_owned()))
}

fn find_unescaped(text: &str, target: &str) -> Option<usize> {
    let mut escaped = false;
    for (i, ch) in text.char_indices() {
        if !escaped && text[i..].starts_with(target) {
            return Some(i);
        }
        escaped = !escaped && ch == '\\';
    }
    None
}

type MathChars<'a> = std::iter::Peekable<std::str::Chars<'a>>;

fn to_typographic_script(value: &str, super_mode: bool) -> Option<String> {
    let (plain, typographic) = if super_mode {
        ("0123456789+-=()in", "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼⁽⁾ⁱⁿ")
    } else {
        (
            "0123456789+-=()aeoxhklmnpstiruvj",
            "₀₁₂₃₄₅₆₇₈₉₊₋₌₍₎ₐₑₒₓₕₖₗₘₙₚₛₜᵢᵣᵤᵥⱼ",
        )
    };
    value
        .chars()
        .map(|c| {
            let i = plain.find(c)?;
            typographic.chars().nth(i)
        })
        .collect()
}

fn format_math(chars: &mut MathChars<'_>, depth: usize) -> String {
    let mut out = String::new();
    while let Some(ch) = chars.next() {
        match ch {
            '}' if depth > 0 => break,
            '{' if depth < 32 => out.push_str(&format_math(chars, depth + 1)),
            '{' | '}' => {}
            '\\' => math_command(chars, depth, &mut out),
            '^' | '_' if depth < 32 => {
                let value = math_argument(chars, depth);
                match to_typographic_script(&value, ch == '^') {
                    Some(script) => out.push_str(&script),
                    None => {
                        out.push(ch);
                        out.push_str(&math_operand(&value));
                    }
                }
            }
            '&' => out.push(' '),
            _ => out.push(ch),
        }
    }
    out
}

fn math_literal_argument(chars: &mut MathChars<'_>) -> String {
    while chars.next_if(|c| c.is_whitespace()).is_some() {}
    match chars.next() {
        Some('{') => {
            let mut out = String::new();
            let mut brace_depth = 1usize;
            while let Some(ch) = chars.next() {
                match ch {
                    '{' => {
                        brace_depth += 1;
                        out.push(ch);
                    }
                    '}' => {
                        brace_depth -= 1;
                        if brace_depth == 0 {
                            break;
                        }
                        out.push(ch);
                    }
                    '\\' => match chars.next() {
                        Some(esc @ ('_' | '%' | '$' | '{' | '}')) => out.push(esc),
                        Some('\\') => out.push('\\'),
                        Some(other) => {
                            out.push('\\');
                            out.push(other);
                        }
                        None => out.push('\\'),
                    },
                    other => out.push(other),
                }
            }
            out
        }
        Some(ch) => ch.to_string(),
        None => String::new(),
    }
}

fn math_argument(chars: &mut MathChars<'_>, depth: usize) -> String {
    while chars.next_if(|c| c.is_whitespace()).is_some() {}
    match chars.next() {
        Some('{') => format_math(chars, depth + 1),
        Some('\\') => {
            let mut out = String::new();
            math_command(chars, depth + 1, &mut out);
            out
        }
        Some(ch) => ch.to_string(),
        None => String::new(),
    }
}

fn math_operand(value: &str) -> String {
    if value.chars().all(char::is_alphanumeric) {
        value.to_owned()
    } else {
        format!("({value})")
    }
}

fn math_command(chars: &mut MathChars<'_>, depth: usize, out: &mut String) {
    let mut name = String::new();
    while let Some(ch) = chars.next_if(char::is_ascii_alphabetic) {
        name.push(ch);
    }
    if name.is_empty() {
        match chars.next() {
            Some('\\') => out.push('\n'),
            Some(',' | ';' | ':' | ' ') => out.push(' '),
            Some('!') | None => {}
            Some(ch) => out.push(ch),
        }
        return;
    }
    let symbol = match name.as_str() {
        "frac" | "dfrac" | "tfrac" if depth < 32 => {
            let numerator = math_argument(chars, depth);
            let denominator = math_argument(chars, depth);
            out.push_str(&math_operand(&numerator));
            out.push('/');
            out.push_str(&math_operand(&denominator));
            if chars
                .peek()
                .is_some_and(|c| *c == '\\' || c.is_alphabetic())
            {
                out.push(' ');
            }
            return;
        }
        "sqrt" if depth < 32 => {
            if chars.next_if(|&c| c == '[').is_some() {
                let mut deg = String::new();
                while let Some(c) = chars.next() {
                    if c == ']' {
                        break;
                    }
                    deg.push(c);
                }
                let deg_trim = deg.trim();
                if let Some(sup) = to_typographic_script(deg_trim, true) {
                    out.push_str(&sup);
                } else if !deg_trim.is_empty() {
                    out.push('[');
                    out.push_str(deg_trim);
                    out.push(']');
                }
            }
            out.push('√');
            let argument = math_argument(chars, depth);
            out.push_str(&math_operand(&argument));
            return;
        }
        "text" | "mathrm" | "operatorname" | "texttt" => {
            out.push_str(&math_literal_argument(chars));
            return;
        }
        "mathbb" if depth < 32 => {
            let arg = math_literal_argument(chars);
            for c in arg.chars() {
                out.push(match c {
                    'R' => 'ℝ',
                    'Z' => 'ℤ',
                    'N' => 'ℕ',
                    'Q' => 'ℚ',
                    'C' => 'ℂ',
                    'F' => '𝔽',
                    'E' => '𝔼',
                    'P' => 'ℙ',
                    other => other,
                });
            }
            return;
        }
        "hat" | "bar" | "overline" | "vec" | "tilde" | "dot" if depth < 32 => {
            let comb = match name.as_str() {
                "hat" => '\u{0302}',
                "bar" | "overline" => '\u{0304}',
                "vec" => '\u{20D7}',
                "tilde" => '\u{0303}',
                "dot" => '\u{0307}',
                _ => '\u{0302}',
            };
            let arg = math_argument(chars, depth);
            let trimmed = arg.trim();
            if trimmed.chars().count() == 1 {
                out.push_str(trimmed);
                out.push(comb);
            } else if !trimmed.is_empty() {
                for c in trimmed.chars() {
                    out.push(c);
                    if !c.is_whitespace() {
                        out.push(comb);
                    }
                }
            }
            return;
        }
        "pmod" if depth < 32 => {
            let arg = math_argument(chars, depth);
            out.push_str(" (mod ");
            out.push_str(arg.trim());
            out.push(')');
            return;
        }
        "bmod" => " mod ",
        "begin" | "end" if depth < 32 => {
            math_argument(chars, depth);
            return;
        }
        "left" | "right" | "big" | "Big" | "bigl" | "bigr" | "displaystyle" | "textstyle"
        | "mathbf" | "mathit" | "mathsf" | "mathcal" => "",
        "quad" | "qquad" => " ",
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" | "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" | "vartheta" => "θ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" | "varpi" => "π",
        "rho" | "varrho" => "ρ",
        "sigma" | "varsigma" => "σ",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" | "varphi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Upsilon" => "Υ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        "times" => "×",
        "cdot" => "·",
        "div" => "÷",
        "pm" => "±",
        "mp" => "∓",
        "le" | "leq" => "≤",
        "ge" | "geq" => "≥",
        "ne" | "neq" => "≠",
        "approx" => "≈",
        "sim" => "∼",
        "equiv" => "≡",
        "infty" => "∞",
        "sum" => "∑",
        "prod" => "∏",
        "int" => "∫",
        "partial" => "∂",
        "nabla" => "∇",
        "to" | "rightarrow" => "→",
        "leftarrow" => "←",
        "leftrightarrow" => "↔",
        "Rightarrow" | "implies" => "⇒",
        "Leftrightarrow" | "iff" => "⇔",
        "mapsto" => "↦",
        "in" => "∈",
        "notin" => "∉",
        "subset" => "⊂",
        "subseteq" => "⊆",
        "cup" => "∪",
        "cap" => "∩",
        "emptyset" | "varnothing" => "∅",
        "forall" => "∀",
        "exists" => "∃",
        "land" => "∧",
        "lor" => "∨",
        "neg" => "¬",
        "ldots" | "cdots" | "dots" => "…",
        "vert" | "lvert" | "rvert" => "|",
        "Vert" | "lVert" | "rVert" => "‖",
        "langle" => "⟨",
        "rangle" => "⟩",
        "oplus" => "⊕",
        "otimes" => "⊗",
        "circ" => "∘",
        "bullet" => "•",
        "star" => "⋆",
        "propto" => "∝",
        "cong" => "≅",
        "simeq" => "≃",
        "perp" => "⊥",
        "parallel" => "∥",
        "angle" => "∠",
        "therefore" => "∴",
        "because" => "∵",
        "top" => "⊤",
        "bot" => "⊥",
        "ell" => "ℓ",
        "hbar" => "ℏ",
        "Re" => "ℜ",
        "Im" => "ℑ",
        "aleph" => "ℵ",
        "lceil" => "⌈",
        "rceil" => "⌉",
        "lfloor" => "⌊",
        "rfloor" => "⌋",
        "log" | "ln" | "lg" | "sin" | "cos" | "tan" | "ctg" | "exp" | "lim" | "max" | "min"
        | "arg" | "det" | "gcd" => {
            if let Some(prev) = out.chars().last() {
                if !prev.is_whitespace() && !matches!(prev, '+' | '-' | '=' | '*' | '/' | '(' | '[' | '{' | ',' | '<' | '>') {
                    out.push(' ');
                }
            }
            out.push_str(&name);
            return;
        }
        _ => &name,
    };
    out.push_str(symbol);
}

#[cfg(test)]
mod tests {
    use super::sanitize_agent_output;

    #[test]
    fn test_strips_codex_file_citation_and_oai_mem_citation() {
        let raw = r#"Готово — файл :codex-file-citation{path="/home/user/projects/demo/report_13.docx" purpose="output"} создан.
<oai-mem-citation><citation_entries>
<citation_entry>foo</citation_entry>
</citation_entries><rollout_ids>
abc-123
</rollout_ids></oai-mem-citation>"#;

        let cleaned = sanitize_agent_output(raw);
        assert_eq!(
            cleaned,
            "Готово — файл `📄 report_13.docx` создан."
        );
    }

    #[test]
    fn test_strips_unclosed_streaming_citation_and_think() {
        let raw = "<thought>hidden reasoning</thought>\nПолезный ответ.\n<oai-mem-citation><citation_entries>partial";
        let cleaned = sanitize_agent_output(raw);
        assert_eq!(cleaned, "Полезный ответ.");
    }

    #[test]
    fn test_unwraps_proposed_plan_and_strips_pua_cites() {
        let raw = "Начало\u{E200}cite\u{E202}turn0search1\u{E201}【4:0†source】.\n<proposed_plan>1. Сделать А\n2. Проверить Б</proposed_plan>";
        let cleaned = sanitize_agent_output(raw);
        assert!(cleaned.contains("Начало."));
        assert!(cleaned.contains("### План\n1. Сделать А\n2. Проверить Б"));
        assert!(!cleaned.contains("turn0search1"));
    }

    #[test]
    fn test_renders_latex_entropy_formulas_cleanly() {
        let raw = r#"Формула:
\[
H(X)=-\sum_i p_i\log_2 p_i,
\]
где \(p_i\) — вероятность и \(1/2\), а также:
\[
H=-\tfrac12\log_2\tfrac12-\tfrac12\log_2\tfrac12=1\ \text{бит}.
\]"#;
        let cleaned = sanitize_agent_output(raw);
        assert!(!cleaned.contains("\\["));
        assert!(!cleaned.contains("\\("));
        assert!(!cleaned.contains("\\tfrac"));
        assert!(!cleaned.contains("\\text"));
        assert!(cleaned.contains("∑ᵢ"));
        assert!(cleaned.contains("pᵢ"));
        assert!(cleaned.contains("log₂"));
        assert!(cleaned.contains("1/2"));
        assert!(cleaned.contains("=1 бит."));
    }

    #[test]
    fn test_eof_guards_shell_vars_and_extended_latex() {
        // Incomplete prose `<p` followed by long text must not swallow to EOF.
        let prose = "если a < p и далее идёт довольно длинный текст ответа без закрывающего тега";
        assert_eq!(sanitize_agent_output(prose), prose);

        // Unclosed `\[` separated by a blank line must not swallow the remaining paragraph.
        let stray = "Начало \\[\n\nВторой абзац остаётся видимым.";
        assert_eq!(sanitize_agent_output(stray), stray);

        // Shell variables `$A+$B` and `$HOME/$USER` must stay intact.
        let shell = "Вывод: echo $A+$B и $HOME/$USER стоят $10-$20.";
        assert_eq!(sanitize_agent_output(shell), shell);

        // Extended LaTeX constructs: \text{my_var}, \sqrt[3]{8}, \mathbb{R}, \oplus, \otimes, \hat, \vec
        let math = r#"\(\text{my_var} \in \mathbb{R}, \sqrt[3]{8}=2, x \oplus y \otimes z, \hat{x}, \vec{v}\)"#;
        let out = sanitize_agent_output(math);
        assert!(out.contains("my_var"));
        assert!(out.contains("∈ ℝ"));
        assert!(out.contains("³√8=2"));
        assert!(out.contains("⊕"));
        assert!(out.contains("⊗"));
        assert!(out.contains("x\u{0302}"));
        assert!(out.contains("v\u{20D7}"));
    }
}
