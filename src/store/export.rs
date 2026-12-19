use crate::types::{DuoThread, MessageRole};
use chrono::Local;
use std::fs;
use std::path::{Path, PathBuf};

pub(super) fn export_thread_to_markdown(thread: &DuoThread) -> String {
    let mut out = String::new();
    let created = thread
        .created_at
        .with_timezone(&Local)
        .format("%Y-%m-%d %H:%M");
    out.push_str(&format!("# {}\n\n", thread.title));
    out.push_str(&format!(
        "- Папка: `{}`\n- Создан: {}\n\n---\n\n",
        thread.workspace, created
    ));

    for msg in &thread.messages {
        let ts = msg.timestamp.with_timezone(&Local).format("%H:%M:%S");
        match &msg.role {
            MessageRole::User => {
                out.push_str(&format!("## Вы ({ts})\n\n{}\n\n", msg.content.trim_end()));
            }
            MessageRole::Assistant(agent) => {
                let model_part = msg
                    .model
                    .as_deref()
                    .map(|m| format!(" · {m}"))
                    .unwrap_or_default();
                out.push_str(&format!(
                    "## {}{} ({ts})\n\n{}\n\n",
                    agent.label(),
                    model_part,
                    msg.content.trim_end()
                ));
            }
            MessageRole::Bash { command, exit_code } => {
                let code_str = exit_code
                    .map(|c| format!(" (exit {c})"))
                    .unwrap_or_default();
                out.push_str(&format!("### `$ {command}`{code_str}\n\n"));
                if !msg.content.trim().is_empty() {
                    out.push_str(&format!("```text\n{}\n```\n\n", msg.content.trim_end()));
                }
            }
            MessageRole::Tool(_) => {
                out.push_str(&format!("- `{}`\n", msg.content.trim()));
                if let Some(ref diff) = msg.tool_diff {
                    if !diff.trim().is_empty() {
                        out.push_str(&format!("\n```diff\n{}\n```\n\n", diff.trim_end()));
                    }
                }
            }
            MessageRole::OrchStep { from, to, phase } => {
                out.push_str(&format!(
                    "> **Оркестратор**: {} → {} · {}\n\n",
                    from.label(),
                    to.label(),
                    phase
                ));
            }
            MessageRole::System => {
                out.push_str(&format!("_Система: {}_\n\n", msg.content.trim()));
            }
        }
    }
    out
}

pub(crate) fn save_thread_export(
    thread: &DuoThread,
    target_arg: Option<&str>,
) -> std::io::Result<PathBuf> {
    let dest = match target_arg.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            if let Some(rest) = raw.strip_prefix("~/") {
                dirs::home_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join(rest)
            } else {
                let p = PathBuf::from(raw);
                if p.is_absolute() {
                    p
                } else {
                    Path::new(&thread.workspace).join(p)
                }
            }
        }
        None => {
            let slug: String = thread
                .title
                .chars()
                .map(|c| if c.is_alphanumeric() { c } else { '-' })
                .take(32)
                .collect();
            let clean_slug = slug.trim_matches('-');
            let base_slug = if clean_slug.is_empty() {
                "chat"
            } else {
                clean_slug
            };
            let stamp = Local::now().format("%Y%m%d-%H%M%S");
            Path::new(&thread.workspace).join(format!("duo-export-{base_slug}-{stamp}.md"))
        }
    };
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = export_thread_to_markdown(thread);
    let tmp = dest.with_extension("md.tmp");
    fs::write(&tmp, body)?;
    fs::rename(&tmp, &dest)?;
    Ok(dest)
}
