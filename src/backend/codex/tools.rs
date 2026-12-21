use crate::types::{truncate_chars, BackendEvent, ToolCallUpdate, ToolCategory, ToolStatus};
use serde_json::Value;
use std::path::Path;

pub(super) fn codex_tool_descriptor(
    item: &Value,
) -> Option<(ToolCategory, String, Option<String>)> {
    let itype = item.get("type").and_then(Value::as_str).unwrap_or("");
    match itype {
        "commandExecution" => {
            let cmd = item
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("command");
            let trimmed = truncate_chars(cmd.trim(), 70);
            Some((
                ToolCategory::Command,
                format!("codex $ {trimmed}"),
                Some(trimmed),
            ))
        }
        "mcpToolCall" => {
            let server = item.get("server").and_then(Value::as_str).unwrap_or("");
            let tool = item.get("tool").and_then(Value::as_str).unwrap_or("mcp");
            let summary = if server.is_empty() {
                format!("codex mcp: {}", truncate_chars(tool, 55))
            } else {
                format!("codex mcp: {server}.{}", truncate_chars(tool, 45))
            };
            Some((ToolCategory::Other, summary, Some(tool.to_string())))
        }
        "webSearch" => {
            let q = item
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("search");
            let clean = truncate_chars(q, 55);
            Some((
                ToolCategory::Explore,
                format!("codex search: {clean}"),
                Some(clean),
            ))
        }
        "fileChange" => {
            let names = item
                .get("changes")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|c| c.get("path").and_then(Value::as_str))
                        .map(|p| {
                            Path::new(p)
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or(p)
                                .to_string()
                        })
                        .take(3)
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            let summary = if names.is_empty() {
                "codex: изменены файлы".to_string()
            } else {
                format!("codex: edit {names}")
            };
            let target = (!names.is_empty()).then_some(names);
            Some((ToolCategory::Edit, summary, target))
        }
        _ => None,
    }
}

pub(super) fn extract_codex_file_diff(item: &Value) -> Option<String> {
    let arr = item.get("changes").and_then(Value::as_array)?;
    let mut out = String::new();
    for ch in arr.iter().take(6) {
        let path = ch.get("path").and_then(Value::as_str).unwrap_or("file");
        let short = Path::new(path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(path);
        if let Some(d) = ch
            .get("diff")
            .or_else(|| ch.get("unifiedDiff"))
            .or_else(|| ch.get("patch"))
            .and_then(Value::as_str)
        {
            if !d.trim().is_empty() {
                out.push_str(&format!("--- a/{short}\n+++ b/{short}\n"));
                for line in d.lines().take(60) {
                    out.push_str(line);
                    out.push('\n');
                }
                continue;
            }
        }
        let old_t = ch.get("oldText").and_then(Value::as_str);
        let new_t = ch.get("newText").and_then(Value::as_str);
        if old_t.is_some() || new_t.is_some() {
            out.push_str(&format!("--- a/{short}\n+++ b/{short}\n@@ change @@\n"));
            if let Some(o) = old_t {
                for l in o.lines().take(30) {
                    out.push_str(&format!("- {l}\n"));
                }
            }
            if let Some(n) = new_t {
                for l in n.lines().take(30) {
                    out.push_str(&format!("+ {l}\n"));
                }
            }
        }
    }
    (!out.trim().is_empty()).then_some(out)
}

pub(super) struct ExtractedToolDetails {
    pub(super) tool_name: Option<String>,
    pub(super) command: Option<String>,
    pub(super) files: Vec<String>,
    pub(super) output: Option<String>,
    pub(super) error: Option<String>,
}

pub(super) fn extract_codex_tool_details(item: &Value, failed: bool) -> ExtractedToolDetails {
    let itype = item.get("type").and_then(Value::as_str).unwrap_or("");
    let tool_name = match itype {
        "commandExecution" => Some("command".to_string()),
        "fileChange" => Some("edit".to_string()),
        "webSearch" => Some("web_search".to_string()),
        "mcpToolCall" => {
            let server = item.get("server").and_then(Value::as_str).unwrap_or("");
            let tool = item.get("tool").and_then(Value::as_str).unwrap_or("mcp");
            Some(if server.is_empty() {
                tool.to_string()
            } else {
                format!("{server}.{tool}")
            })
        }
        _ => None,
    };
    let command = if itype == "commandExecution" {
        item.get("command")
            .and_then(Value::as_str)
            .map(|s| truncate_chars(s.trim(), 240))
            .filter(|s| !s.is_empty())
    } else {
        None
    };
    let files = if itype == "fileChange" {
        item.get("changes")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|c| c.get("path").and_then(Value::as_str))
                    .map(|p| {
                        Path::new(p)
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or(p)
                            .to_string()
                    })
                    .take(12)
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let output = item
        .get("aggregatedOutput")
        .or_else(|| item.get("output"))
        .or_else(|| item.get("stdout"))
        .or_else(|| item.get("result"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| truncate_chars(s, 1500));
    let error = if failed {
        item.pointer("/error/message")
            .or_else(|| item.get("error"))
            .or_else(|| item.get("stderr"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| truncate_chars(s, 400))
            .or_else(|| {
                item.get("exitCode")
                    .and_then(Value::as_i64)
                    .filter(|&c| c != 0)
                    .map(|c| format!("exit code {c}"))
            })
    } else {
        None
    };
    ExtractedToolDetails {
        tool_name,
        command,
        files,
        output,
        error,
    }
}

pub(super) fn thought_update(id: &str, text: &str) -> BackendEvent {
    let snippet = truncate_chars(text.trim(), 64);
    BackendEvent::ToolUpdate(ToolCallUpdate {
        call_id: if id.is_empty() { "codex-thought" } else { id }.into(),
        category: ToolCategory::Thought,
        status: ToolStatus::Thought,
        summary: if snippet.is_empty() {
            "Thought".into()
        } else {
            format!("Thought ({snippet})")
        },
        target: None,
        diff: None,
        tool_name: None,
        command: None,
        files: Vec::new(),
        output: None,
        error: None,
    })
}
