use crate::types::{QuestionItem, QuestionOption, TaskStatus, TaskStep};
use serde_json::Value;

fn parse_task_status_str(raw: &str) -> TaskStatus {
    match raw.trim().to_ascii_lowercase().as_str() {
        "done" | "completed" | "finished" | "success" => TaskStatus::Done,
        "in_progress" | "running" | "active" => TaskStatus::InProgress,
        "failed" | "error" => TaskStatus::Failed,
        "skipped" | "cancelled" | "canceled" => TaskStatus::Skipped,
        _ => TaskStatus::Pending,
    }
}

pub(super) fn parse_acp_plan_steps(items: &[Value]) -> Vec<TaskStep> {
    items
        .iter()
        .filter_map(|it| {
            let title = it
                .get("title")
                .or_else(|| it.get("content"))
                .or_else(|| it.get("step"))
                .and_then(Value::as_str)?
                .trim()
                .to_string();
            if title.is_empty() {
                return None;
            }
            let st_raw = it
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("pending");
            Some(TaskStep {
                title,
                status: parse_task_status_str(st_raw),
            })
        })
        .collect()
}

/// Extract structured `ask_question` items from an ACP `tool_call` update.
pub(super) fn parse_acp_ask_question(update: &Value) -> Option<Vec<QuestionItem>> {
    let args = update.get("args").or_else(|| update.get("rawInput"))?;
    let arr = args.get("questions")?.as_array()?;
    let mut items = Vec::with_capacity(arr.len());

    for (idx, q) in arr.iter().enumerate() {
        let prompt = q
            .get("question")
            .and_then(Value::as_str)?
            .trim()
            .to_string();
        if prompt.is_empty() {
            continue;
        }
        let multi = q
            .get("is_multi_select")
            .or_else(|| q.get("isMultiSelect"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let options = q
            .get("options")
            .and_then(Value::as_array)
            .map(|opts| {
                opts.iter()
                    .filter_map(|o| {
                        if let Some(s) = o.as_str() {
                            Some(QuestionOption {
                                label: s.to_string(),
                                description: String::new(),
                            })
                        } else {
                            let label = o
                                .get("label")
                                .or_else(|| o.get("name"))
                                .and_then(Value::as_str)?;
                            let desc = o.get("description").and_then(Value::as_str).unwrap_or("");
                            Some(QuestionOption {
                                label: label.to_string(),
                                description: desc.to_string(),
                            })
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();

        items.push(QuestionItem {
            id: format!("q_{idx}"),
            header: format!("Вопрос {}", idx + 1),
            prompt,
            options,
            multi_select: multi,
        });
    }

    if items.is_empty() {
        None
    } else {
        Some(items)
    }
}
