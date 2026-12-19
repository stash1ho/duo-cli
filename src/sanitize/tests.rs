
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
    assert_eq!(cleaned, "Готово — файл `📄 report_13.docx` создан.");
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
#[test]
fn assembled_chunks_resume_visible_unicode_after_hidden_block() {
    let mut raw = String::from("Ответ🙂<think>скрыто");
    assert_eq!(sanitize_agent_output(&raw), "Ответ🙂");
    raw.push_str("</think>界");
    assert_eq!(sanitize_agent_output(&raw), "Ответ🙂界");
}
