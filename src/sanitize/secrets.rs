/// Redact known secret formats in diagnostic messages without touching user content or files.
pub fn redact_diagnostic(input: &str) -> String {
    if input.is_empty() {
        return String::new();
    }
    let step1 = redact_pem_blocks(input);
    let step2 = redact_auth_headers_and_bearer(&step1);
    let step3 = redact_url_credentials(&step2);
    let step4 = redact_sensitive_kv(&step3);
    redact_known_prefixes(&step4)
}

const REDACTED: &str = "[REDACTED]";
const REDACTED_KEY: &str = "[REDACTED PRIVATE KEY]";

const URL_SCHEMES: &[&str] = &[
    "https://",
    "http://",
    "postgresql://",
    "postgres://",
    "mysql://",
    "redis://",
    "amqp://",
    "ftp://",
    "ssh://",
];

const KNOWN_PREFIXES: &[(&str, usize)] = &[
    ("sk-svcacct-", 20),
    ("github_pat_", 20),
    ("sk-proj-", 20),
    ("sk-ant-", 20),
    ("xoxb-", 16),
    ("xoxp-", 16),
    ("xoxa-", 16),
    ("xoxr-", 16),
    ("xoxs-", 16),
    ("ya29.", 20),
    ("pypi-", 20),
    ("AIza", 25),
    ("ghp_", 20),
    ("gho_", 20),
    ("ghu_", 20),
    ("ghs_", 20),
    ("ghr_", 20),
    ("npm_", 20),
    ("sk-", 20),
    ("hf_", 20),
];

const SENSITIVE_KEYS: &[&str] = &[
    "anthropic_api_key",
    "x-goog-api-key",
    "openai_api_key",
    "gemini_api_key",
    "google_api_key",
    "refresh_token",
    "session_token",
    "client_secret",
    "access_token",
    "private_key",
    "auth_token",
    "secret_key",
    "set-cookie",
    "x-api-key",
    "id_token",
    "password",
    "api_key",
    "api-key",
    "apikey",
    "passwd",
    "cookie",
    "secret",
    "token",
    "pwd",
];

const IGNORED_KEYWORDS: &[&str] = &[
    "true", "false", "null", "none", "missing", "expired", "invalid", "required",
];

fn is_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+' | b'/' | b'=')
}

fn is_b64url_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'=')
}

fn is_boundary_before(s: &str, idx: usize) -> bool {
    idx == 0 || !is_token_byte(s.as_bytes()[idx - 1])
}

fn starts_with_ignore_ascii_case(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

fn redact_pem_blocks(input: &str) -> String {
    const BEGIN: &str = "-----BEGIN ";
    const END: &str = "-----END ";
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find(BEGIN) {
        out.push_str(&rest[..pos]);
        let after_begin = &rest[pos + BEGIN.len()..];
        let Some(hdr_end) = after_begin.find("-----") else {
            out.push_str(&rest[pos..pos + BEGIN.len()]);
            rest = after_begin;
            continue;
        };
        let label = &after_begin[..hdr_end];
        if !label.contains("PRIVATE KEY") {
            let keep = pos + BEGIN.len() + hdr_end + 5;
            out.push_str(&rest[..keep]);
            rest = &rest[keep..];
            continue;
        }
        out.push_str(REDACTED_KEY);
        let body = &after_begin[hdr_end + 5..];
        if let Some(end_pos) = body.find(END) {
            let after_end = &body[end_pos + END.len()..];
            if let Some(end_hdr) = after_end.find("-----") {
                rest = &after_end[end_hdr + 5..];
                continue;
            }
        }
        return out;
    }
    out.push_str(rest);
    out
}

fn redact_auth_headers_and_bearer(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        let rest = &input[i..];
        let prev_ok = i == 0
            || matches!(
                bytes[i - 1],
                b' ' | b'\t' | b'\n' | b'\r' | b'"' | b'\'' | b'{' | b',' | b'('
            );

        if prev_ok {
            let matched_hdr = if starts_with_ignore_ascii_case(rest, "proxy-authorization") {
                Some("proxy-authorization".len())
            } else if starts_with_ignore_ascii_case(rest, "authorization") {
                Some("authorization".len())
            } else {
                None
            };
            if let Some(hlen) = matched_hdr {
                let mut cursor = i + hlen;
                let quote_close =
                    if bytes.get(cursor) == Some(&b'"') && i > 0 && bytes[i - 1] == b'"' {
                        cursor += 1;
                        true
                    } else {
                        false
                    };
                while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\t') {
                    cursor += 1;
                }
                if bytes.get(cursor) == Some(&b':') {
                    cursor += 1;
                    while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\t') {
                        cursor += 1;
                    }
                    out.push_str(&input[i..cursor]);
                    let val_start = cursor;
                    if quote_close && bytes.get(cursor) == Some(&b'"') {
                        out.push('"');
                        let mut v_end = cursor + 1;
                        while v_end < bytes.len() && !matches!(bytes[v_end], b'"' | b'\n' | b'\r') {
                            v_end += 1;
                        }
                        out.push_str(REDACTED);
                        i = v_end;
                        continue;
                    }
                    let mut v_end = val_start;
                    while v_end < bytes.len()
                        && !matches!(bytes[v_end], b'\n' | b'\r' | b',' | b'"')
                    {
                        v_end += 1;
                    }
                    if v_end > val_start {
                        out.push_str(REDACTED);
                        i = v_end;
                        continue;
                    }
                }
            }

            if starts_with_ignore_ascii_case(rest, "bearer") {
                let after = i + "bearer".len();
                if matches!(bytes.get(after), Some(b' ' | b'\t')) {
                    let mut tok_start = after;
                    while tok_start < bytes.len() && matches!(bytes[tok_start], b' ' | b'\t') {
                        tok_start += 1;
                    }
                    let mut tok_end = tok_start;
                    while tok_end < bytes.len() && is_token_byte(bytes[tok_end]) {
                        tok_end += 1;
                    }
                    if tok_end - tok_start >= 8 && &input[tok_start..tok_end] != "[REDACTED]" {
                        out.push_str(&input[i..tok_start]);
                        out.push_str(REDACTED);
                        i = tok_end;
                        continue;
                    }
                }
            }
        }

        let ch = rest.chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_url_credentials(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let bytes = input.as_bytes();
    while i < bytes.len() {
        let rest = &input[i..];
        let mut matched_len = None;
        for scheme in URL_SCHEMES {
            if starts_with_ignore_ascii_case(rest, scheme) {
                matched_len = Some(scheme.len());
                break;
            }
        }
        if let Some(slen) = matched_len {
            let auth_start = i + slen;
            let mut end = auth_start;
            let mut colon = None;
            let mut at = None;
            while end < bytes.len() {
                let b = bytes[end];
                if b.is_ascii_whitespace() || matches!(b, b'/' | b'?' | b'#' | b'"' | b'\'' | b'>')
                {
                    break;
                }
                if b == b':' && colon.is_none() && at.is_none() {
                    colon = Some(end);
                } else if b == b'@' && at.is_none() {
                    at = Some(end);
                    break;
                }
                end += 1;
            }
            if let (Some(c_pos), Some(a_pos)) = (colon, at) {
                if c_pos > auth_start && a_pos > c_pos + 1 {
                    out.push_str(&input[i..auth_start]);
                    out.push_str(REDACTED);
                    out.push('@');
                    i = a_pos + 1;
                    continue;
                }
            }
            out.push_str(&input[i..auth_start]);
            i = auth_start;
            continue;
        }
        let ch = rest.chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_sensitive_kv(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        let prev = if i == 0 { None } else { Some(bytes[i - 1]) };
        let key_boundary = match prev {
            None => true,
            Some(b) => {
                b.is_ascii_whitespace()
                    || matches!(b, b'?' | b'&' | b'"' | b'\'' | b',' | b'{' | b'(')
            }
        };
        if key_boundary {
            let rest = &input[i..];
            let matched = SENSITIVE_KEYS
                .iter()
                .find(|k| starts_with_ignore_ascii_case(rest, k))
                .copied()
                .or_else(|| {
                    if matches!(prev, Some(b'?' | b'&'))
                        && starts_with_ignore_ascii_case(rest, "key")
                    {
                        Some("key")
                    } else {
                        None
                    }
                });
            if let Some(key) = matched {
                let mut cursor = i + key.len();
                let key_quoted = prev.filter(|&q| q == b'"' || q == b'\'');
                if let Some(q) = key_quoted {
                    if bytes.get(cursor) == Some(&q) {
                        cursor += 1;
                    }
                }
                while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\t') {
                    cursor += 1;
                }
                if matches!(bytes.get(cursor), Some(b'=' | b':')) {
                    cursor += 1;
                    while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\t') {
                        cursor += 1;
                    }
                    let val_quote = bytes
                        .get(cursor)
                        .copied()
                        .filter(|&q| q == b'"' || q == b'\'');
                    let val_start = if val_quote.is_some() {
                        cursor + 1
                    } else {
                        cursor
                    };
                    let mut val_end = val_start;
                    if let Some(q) = val_quote {
                        while val_end < bytes.len()
                            && bytes[val_end] != q
                            && !matches!(bytes[val_end], b'\n' | b'\r')
                        {
                            val_end += 1;
                        }
                    } else {
                        while val_end < bytes.len()
                            && !bytes[val_end].is_ascii_whitespace()
                            && !matches!(
                                bytes[val_end],
                                b'&' | b',' | b';' | b')' | b'}' | b'"' | b'\'' | b'>'
                            )
                        {
                            val_end += 1;
                        }
                    }
                    let val = &input[val_start..val_end];
                    let val_lower = val.to_ascii_lowercase();
                    if val.len() >= 6
                        && val != REDACTED
                        && !IGNORED_KEYWORDS.contains(&val_lower.as_str())
                    {
                        out.push_str(&input[i..val_start]);
                        out.push_str(REDACTED);
                        i = val_end;
                        continue;
                    }
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn match_aws_key(s: &str) -> Option<usize> {
    if !(s.starts_with("AKIA") || s.starts_with("ASIA")) || s.len() < 20 {
        return None;
    }
    let bytes = s.as_bytes();
    if bytes[..20]
        .iter()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && bytes.get(20).is_none_or(|b| !is_token_byte(*b))
    {
        Some(20)
    } else {
        None
    }
}

fn match_jwt(s: &str) -> Option<usize> {
    if !s.starts_with("eyJ") {
        return None;
    }
    let bytes = s.as_bytes();
    let mut end = 0usize;
    while end < bytes.len() && (is_b64url_byte(bytes[end]) || bytes[end] == b'.') {
        end += 1;
    }
    if end < 30 {
        return None;
    }
    let cand = &s[..end];
    let mut parts = cand.split('.');
    let p1 = parts.next()?;
    let p2 = parts.next()?;
    let p3 = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    if p1.starts_with("eyJ")
        && p2.starts_with("eyJ")
        && p1.len() >= 8
        && p2.len() >= 8
        && p3.len() >= 8
    {
        Some(end)
    } else {
        None
    }
}

fn redact_known_prefixes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        if is_boundary_before(input, i) {
            let rest = &input[i..];
            if let Some(len) = match_aws_key(rest).or_else(|| match_jwt(rest)) {
                out.push_str(REDACTED);
                i += len;
                continue;
            }
            let mut replaced = false;
            for &(prefix, min_len) in KNOWN_PREFIXES {
                if rest.starts_with(prefix) {
                    let mut end = prefix.len();
                    while end < rest.len() && is_token_byte(rest.as_bytes()[end]) {
                        end += 1;
                    }
                    if end >= min_len {
                        out.push_str(REDACTED);
                        i += end;
                        replaced = true;
                        break;
                    }
                }
            }
            if replaced {
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}
