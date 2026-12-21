use crate::types::{truncate_chars, ToolCategory};
use serde_json::Value;
use std::path::Path;

pub(super) fn classify_acp_tool(name: &str, args: &Value) -> (ToolCategory, Option<String>) {
    match name {
        "run_command" => {
            let cmd = args
                .get("CommandLine")
                .or_else(|| args.get("command"))
                .and_then(Value::as_str)
                .map(|s| truncate_chars(s.trim(), 56));
            (ToolCategory::Command, cmd)
        }
        "read_file" | "view_file" | "view_file_outline" | "view_code_item" => {
            let path = args
                .get("Path")
                .or_else(|| args.get("AbsolutePath"))
                .or_else(|| args.get("path"))
                .and_then(Value::as_str)
                .map(short_path);
            (ToolCategory::Explore, path)
        }
        "grep_search" | "find_by_name" | "list_dir" => {
            let q = args
                .get("Query")
                .or_else(|| args.get("Pattern"))
                .or_else(|| args.get("SearchPath"))
                .or_else(|| args.get("DirectoryPath"))
                .and_then(Value::as_str)
                .map(|s| truncate_chars(s.trim(), 40));
            (ToolCategory::Explore, q)
        }
        "edit_file"
        | "write_file"
        | "replace_file_content"
        | "multi_replace_file_content"
        | "write_to_file" => {
            let path = args
                .get("Path")
                .or_else(|| args.get("TargetFile"))
                .or_else(|| args.get("path"))
                .and_then(Value::as_str)
                .map(short_path);
            (ToolCategory::Edit, path)
        }
        "read_url_content" => {
            let url = args
                .get("Url")
                .or_else(|| args.get("url"))
                .and_then(Value::as_str)
                .map(|s| truncate_chars(s.trim(), 48));
            (ToolCategory::Explore, url)
        }
        "search_web" | "web_search" => {
            let q = args
                .get("query")
                .or_else(|| args.get("Query"))
                .and_then(Value::as_str)
                .map(|s| truncate_chars(s.trim(), 48));
            (ToolCategory::Other, q)
        }
        _ => (ToolCategory::Other, None),
    }
}

fn append_diff_lines(out: &mut String, prefix: char, text: &str, max_lines: usize) {
    for line in text.lines().take(max_lines) {
        out.push(prefix);
        out.push(' ');
        out.push_str(line);
        out.push('\n');
    }
}

pub(super) fn extract_acp_edit_diff(name: &str, args: &Value, update: &Value) -> Option<String> {
    if let Some(raw) = update
        .pointer("/rawOutput/diff")
        .or_else(|| update.get("diff"))
        .and_then(Value::as_str)
    {
        if !raw.trim().is_empty() {
            return Some(raw.to_string());
        }
    }
    let path = args
        .get("Path")
        .or_else(|| args.get("TargetFile"))
        .or_else(|| args.get("path"))
        .and_then(Value::as_str)
        .map(short_path)
        .unwrap_or_else(|| "file".to_string());

    let mut diff = String::new();
    match name {
        "edit_file" => {
            diff.push_str(&format!("--- a/{path}\n+++ b/{path}\n"));
            if let Some(edits) = args.get("Edits").and_then(Value::as_array) {
                for (i, e) in edits.iter().take(6).enumerate() {
                    diff.push_str(&format!("@@ hunk {} @@\n", i + 1));
                    if let Some(t) = e.get("Target").and_then(Value::as_str) {
                        append_diff_lines(&mut diff, '-', t, 25);
                    }
                    if let Some(r) = e.get("Replacement").and_then(Value::as_str) {
                        append_diff_lines(&mut diff, '+', r, 25);
                    }
                }
            } else {
                diff.push_str("@@ edit @@\n");
                if let Some(t) = args.get("Target").and_then(Value::as_str) {
                    append_diff_lines(&mut diff, '-', t, 40);
                }
                if let Some(r) = args.get("Replacement").and_then(Value::as_str) {
                    append_diff_lines(&mut diff, '+', r, 40);
                }
            }
        }
        "replace_file_content" | "multi_replace_file_content" => {
            diff.push_str(&format!("--- a/{path}\n+++ b/{path}\n"));
            if let Some(chunks) = args.get("ReplacementChunks").and_then(Value::as_array) {
                for (i, ch) in chunks.iter().take(6).enumerate() {
                    diff.push_str(&format!("@@ chunk {} @@\n", i + 1));
                    if let Some(t) = ch.get("TargetContent").and_then(Value::as_str) {
                        append_diff_lines(&mut diff, '-', t, 25);
                    }
                    if let Some(r) = ch.get("ReplacementContent").and_then(Value::as_str) {
                        append_diff_lines(&mut diff, '+', r, 25);
                    }
                }
            } else {
                diff.push_str("@@ replace @@\n");
                if let Some(t) = args.get("TargetContent").and_then(Value::as_str) {
                    append_diff_lines(&mut diff, '-', t, 40);
                }
                if let Some(r) = args.get("ReplacementContent").and_then(Value::as_str) {
                    append_diff_lines(&mut diff, '+', r, 40);
                }
            }
        }
        "write_file" | "write_to_file" => {
            if let Some(c) = args
                .get("Content")
                .or_else(|| args.get("CodeContent"))
                .and_then(Value::as_str)
            {
                diff.push_str(&format!("+++ b/{path}\n@@ new/overwrite @@\n"));
                append_diff_lines(&mut diff, '+', c, 50);
            }
        }
        _ => {}
    }
    if diff.lines().count() > 2 {
        Some(diff)
    } else {
        None
    }
}

pub(super) fn extract_tool_error(update: &Value) -> Option<String> {
    update
        .pointer("/error/message")
        .or_else(|| update.pointer("/rawOutput/error/message"))
        .or_else(|| update.pointer("/rawOutput/error"))
        .or_else(|| update.get("error"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Format a human-readable summary line for an ACP `tool_call` update.
pub(super) fn parse_acp_tool_summary(update: &Value) -> String {
    let name = update.get("name").and_then(Value::as_str).unwrap_or("tool");
    let args = update
        .get("args")
        .or_else(|| update.get("rawInput"))
        .unwrap_or(&Value::Null);
    let title = update.get("title").and_then(Value::as_str).unwrap_or("");

    match name {
        "run_command" => {
            if let Some(cmd) = args
                .get("CommandLine")
                .or_else(|| args.get("command"))
                .and_then(Value::as_str)
            {
                return format!("agy $ {}", truncate_chars(cmd.trim(), 70));
            }
        }
        "read_file" | "view_file" | "view_file_outline" | "view_code_item" => {
            if let Some(path) = args
                .get("Path")
                .or_else(|| args.get("AbsolutePath"))
                .or_else(|| args.get("path"))
                .and_then(Value::as_str)
            {
                return format!("agy: read {}", short_path(path));
            }
        }
        "edit_file" | "write_file" | "replace_file_content" | "write_to_file" => {
            if let Some(path) = args
                .get("Path")
                .or_else(|| args.get("TargetFile"))
                .or_else(|| args.get("path"))
                .and_then(Value::as_str)
            {
                return format!("agy: edit {}", short_path(path));
            }
        }
        "grep_search" | "find_by_name" | "list_dir" => {
            if let Some(q) = args
                .get("Query")
                .or_else(|| args.get("Pattern"))
                .or_else(|| args.get("SearchPath"))
                .or_else(|| args.get("DirectoryPath"))
                .and_then(Value::as_str)
            {
                return format!("agy: {name} {}", truncate_chars(q, 55));
            }
        }
        "search_web" | "web_search" => {
            if let Some(q) = args
                .get("query")
                .or_else(|| args.get("Query"))
                .and_then(Value::as_str)
            {
                return format!("agy: search {}", truncate_chars(q.trim(), 58));
            }
        }
        "read_url_content" => {
            if let Some(u) = args
                .get("Url")
                .or_else(|| args.get("url"))
                .and_then(Value::as_str)
            {
                return format!("agy: read {}", truncate_chars(u.trim(), 58));
            }
        }
        _ => {}
    }

    if !title.trim().is_empty() && title != name {
        format!("agy: {}", truncate_chars(title.trim(), 68))
    } else {
        format!("agy: {}", truncate_chars(name, 60))
    }
}

pub(super) fn extract_acp_tool_details(
    name: &str,
    args: &Value,
    update: &Value,
) -> (Option<String>, Vec<String>, Option<String>) {
    let command = if name == "run_command" {
        args.get("CommandLine")
            .or_else(|| args.get("command"))
            .and_then(Value::as_str)
            .map(|s| truncate_chars(s.trim(), 240))
            .filter(|s| !s.is_empty())
    } else {
        None
    };
    let mut files = Vec::new();
    for key in ["Path", "AbsolutePath", "TargetFile", "path"] {
        if let Some(p) = args.get(key).and_then(Value::as_str) {
            let sp = short_path(p);
            if !sp.is_empty() && !files.contains(&sp) {
                files.push(sp);
            }
        }
    }
    let output = update
        .pointer("/rawOutput/output")
        .or_else(|| update.pointer("/rawOutput/stdout"))
        .or_else(|| update.pointer("/content/text"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| truncate_chars(s, 1500));
    (command, files, output)
}

fn short_path(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| truncate_chars(path, 50))
}
