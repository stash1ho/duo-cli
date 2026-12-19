pub(super) fn math_span(text: &str) -> Option<(usize, String)> {
    let (open, close, display) = match text.as_bytes().first()? {
        b'\\' if text.starts_with("\\[") => ("\\[", "\\]", true),
        b'\\' if text.starts_with("\\(") => ("\\(", "\\)", false),
        b'$' if text.starts_with("$$") => ("$$", "$$", true),
        b'$' => ("$", "$", false),
        _ => return None,
    };
    let after = &text[open.len()..];
    let body = if display {
        after
    } else {
        after.split('\n').next().unwrap_or("")
    };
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
    Some((
        open.len() + consumed,
        format_math(&mut chars, 0).trim().to_owned(),
    ))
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
                if !prev.is_whitespace()
                    && !matches!(
                        prev,
                        '+' | '-' | '=' | '*' | '/' | '(' | '[' | '{' | ',' | '<' | '>'
                    )
                {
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
