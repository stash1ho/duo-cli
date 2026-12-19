use chrono::{DateTime, Local};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::io::BufRead;
use std::io::BufReader;
use std::path::Path;

pub(crate) fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(crate) fn normalize_workspace_path(p: &str) -> String {
    let stripped = p.trim().strip_prefix("file://").unwrap_or(p.trim());
    let decoded = percent_decode(stripped);
    if decoded.len() > 1 {
        decoded.trim_end_matches('/').to_string()
    } else {
        decoded
    }
}

pub(super) fn parse_agy_metadata_workspaces(raw: &str) -> HashMap<String, Vec<String>> {
    let mut map = HashMap::new();
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return map;
    };
    let Some(convs) = val.get("conversations").and_then(|v| v.as_object()) else {
        return map;
    };
    for (id, entry) in convs {
        if let Some(uris) = entry
            .pointer("/summary/WorkspaceURIs")
            .and_then(|v| v.as_array())
        {
            let paths: Vec<String> = uris
                .iter()
                .filter_map(|u| u.as_str())
                .map(normalize_workspace_path)
                .filter(|s| !s.is_empty())
                .collect();
            if !paths.is_empty() {
                map.insert(id.clone(), paths);
            }
        }
    }
    map
}

pub(super) fn load_agy_workspaces() -> HashMap<String, Vec<String>> {
    let Some(home) = dirs::home_dir() else {
        return HashMap::new();
    };
    let path = home.join(".gemini/antigravity-cli/cache/conversation_metadata.json");
    let Ok(raw) = fs::read_to_string(path) else {
        return HashMap::new();
    };
    parse_agy_metadata_workspaces(&raw)
}

pub(super) fn parse_codex_session_meta_cwd(first_line: &str) -> Option<(String, String)> {
    let v = serde_json::from_str::<Value>(first_line).ok()?;
    let id = v.pointer("/payload/id")?.as_str()?.to_string();
    let cwd = v.pointer("/payload/cwd")?.as_str()?;
    Some((id, normalize_workspace_path(cwd)))
}

pub(super) fn load_codex_workspaces() -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Some(home) = dirs::home_dir() else {
        return map;
    };
    let root = home.join(".codex/sessions");
    if !root.exists() {
        return map;
    }
    collect_codex_cwds(&root, &mut map);
    map
}

fn collect_codex_cwds(dir: &Path, map: &mut HashMap<String, String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_codex_cwds(&p, map);
        } else if p.extension().and_then(|s| s.to_str()) == Some("jsonl") {
            if let Ok(file) = fs::File::open(&p) {
                let mut reader = BufReader::new(file);
                let mut first_line = String::new();
                if reader.read_line(&mut first_line).is_ok() {
                    if let Some((id, cwd)) = parse_codex_session_meta_cwd(&first_line) {
                        map.insert(id, cwd);
                    }
                }
            }
        }
    }
}

pub(super) fn format_rfc3339_local(raw: &str) -> (i64, String) {
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        let ts = dt.timestamp();
        let fmt = dt
            .with_timezone(&Local)
            .format("%Y-%m-%d %H:%M")
            .to_string();
        (ts, fmt)
    } else {
        (0, raw.chars().take(16).collect())
    }
}
