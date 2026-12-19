use crate::types::{QuestionAnswer, QuestionItem, QuestionOption, TaskStatus, TaskStep};
use serde_json::{json, Value};

pub(super) fn parse_codex_plan_steps(params: &Value) -> Vec<TaskStep> {
    let Some(arr) = params.get("plan").and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|it| {
            let title = it
                .get("step")
                .or_else(|| it.get("title"))
                .and_then(Value::as_str)?
                .trim()
                .to_string();
            if title.is_empty() {
                return None;
            }
            let st_str = it
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("pending");
            let status = match st_str.to_ascii_lowercase().as_str() {
                "completed" | "done" => TaskStatus::Done,
                "inprogress" | "in_progress" => TaskStatus::InProgress,
                "failed" | "error" => TaskStatus::Failed,
                "skipped" => TaskStatus::Skipped,
                _ => TaskStatus::Pending,
            };
            Some(TaskStep { title, status })
        })
        .collect()
}

/// Parse `item/tool/requestUserInput` server request parameters into `Vec<QuestionItem>`.
pub(super) fn parse_codex_user_input_questions(params: &Value) -> Vec<QuestionItem> {
    let Some(arr) = params.get("questions").and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .enumerate()
        .filter_map(|(idx, q)| {
            let id = q
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| format!("q_{idx}"));
            let header = q
                .get("header")
                .and_then(Value::as_str)
                .unwrap_or("Вопрос")
                .to_string();
            let prompt = q
                .get("question")
                .and_then(Value::as_str)?
                .trim()
                .to_string();
            if prompt.is_empty() {
                return None;
            }
            let options = q
                .get("options")
                .and_then(Value::as_array)
                .map(|opts| {
                    opts.iter()
                        .filter_map(|o| {
                            let label = o.get("label").and_then(Value::as_str)?.to_string();
                            let description = o
                                .get("description")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            Some(QuestionOption { label, description })
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(QuestionItem {
                id,
                header,
                prompt,
                options,
                multi_select: false,
            })
        })
        .collect()
}

pub(super) fn format_user_input_rpc_response(answers: Option<Vec<QuestionAnswer>>) -> Value {
    let mut map = serde_json::Map::new();
    if let Some(items) = answers {
        for item in items {
            map.insert(item.id, json!({ "answers": item.answers }));
        }
    }
    json!({ "answers": map })
}
