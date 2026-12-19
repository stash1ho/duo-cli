use crate::types::truncate_chars;

/// Extract the content inside standalone `<<<DELEGATE>>>` ... `<<<END_DELEGATE>>>` lines.
pub(super) fn extract_delegate_block(text: &str) -> Option<String> {
    let mut in_block = false;
    let mut body_lines: Vec<&str> = Vec::new();

    for raw_line in text.lines() {
        let t = raw_line.trim();
        if !in_block {
            if t == "<<<DELEGATE>>>" {
                in_block = true;
            }
        } else if t == "<<<END_DELEGATE>>>" {
            let body = body_lines.join("\n").trim().to_string();
            return (!body.is_empty()).then_some(body);
        } else {
            body_lines.push(raw_line);
        }
    }
    None
}

pub(super) fn planned_task(plan_out: &str, current_task: &str) -> String {
    extract_delegate_block(plan_out).unwrap_or_else(|| {
        format!(
            "Выполни задачу пользователя согласно плану оркестратора:\n{}\n\nПлан:\n{}",
            current_task,
            truncate_chars(plan_out, 2500)
        )
    })
}
