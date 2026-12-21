use crate::theme::Theme;
use crate::ui::markdown::links::short_link_label;
use crate::ui::markdown::render::{render_markdown, render_markdown_rich};
use crate::ui::markdown::types::{LinkSpan, RowWrapJoin};
use ratatui::style::Modifier;
use ratatui::text::Line;

fn line_text(line: &Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

#[test]
fn test_markdown_headings_and_fenced_blocks() {
    let theme = Theme::default();
    let md = "# Заголовок\nТекст с **жирным** и `кодом`\n```rust\nfn main() {}\n```";
    let rendered = render_markdown(md, 60, &theme);
    assert!(rendered.len() >= 5);

    let full: Vec<String> = rendered.iter().map(line_text).collect();
    let joined = full.join("\n");
    assert!(joined.contains("Заголовок"), "missing heading: {joined}");
    assert!(joined.contains("жирным"), "missing bold word: {joined}");
    assert!(joined.contains("кодом"), "missing inline code: {joined}");
    assert!(
        joined.contains("fn main() {}"),
        "missing code block: {joined}"
    );

    let has_bold_heading = rendered.iter().any(|l| {
        l.spans.iter().any(|s| {
            s.content.contains("Заголовок") && s.style.add_modifier.contains(Modifier::BOLD)
        })
    });
    assert!(has_bold_heading, "heading span must be bold");
    let has_bold_inline = rendered.iter().any(|l| {
        l.spans
            .iter()
            .any(|s| s.content.contains("жирным") && s.style.add_modifier.contains(Modifier::BOLD))
    });
    assert!(has_bold_inline, "bold inline span must be bold");
    let code_fg = theme.c(&theme.code_fg);
    let has_code_style = rendered.iter().any(|l| {
        l.spans
            .iter()
            .any(|s| s.content.contains("fn main() {}") && s.style.fg == Some(code_fg))
    });
    assert!(has_code_style, "fenced code span must use code_fg");
}

#[test]
fn test_markdown_links_alerts_rules_tables_and_sanitizer() {
    let theme = Theme::default();
    let md = "\
> [!WARNING] Важно
> Проверь [report.docx](file:///tmp/report.docx) и ~~старое~~ *новое*.

---

| Имя | Статус |
|---|---|
| AGY | OK |

Готово :codex-file-citation{path=\"/tmp/out.docx\" purpose=\"output\"}
<oai-mem-citation><citation_entries>secret</citation_entries></oai-mem-citation>";

    let rendered = render_markdown(md, 80, &theme);
    let full: Vec<String> = rendered.iter().map(line_text).collect();
    let joined = full.join("\n");

    assert!(joined.contains("⚠ WARNING"));
    assert!(joined.contains("report.docx"));
    assert!(!joined.contains("file:///tmp/report.docx"));
    assert!(joined.contains("────"));
    assert!(joined.contains("├─"));
    assert!(joined.contains("📄 out.docx"));
    assert!(!joined.contains("oai-mem-citation"));
    assert!(!joined.contains("codex-file-citation"));
}

#[test]
fn test_word_wrap_keeps_words_and_trailing_punctuation_intact() {
    let theme = Theme::default();
    let md = "Представь, что ты пытаешься угадать результат броска монеты, **узнав исход**.";
    let rendered = render_markdown(md, 42, &theme);
    let rows: Vec<String> = rendered.iter().map(line_text).collect();

    for row in &rows {
        assert!(!row.starts_with(' '), "unexpected leading space: {:?}", row);
        assert!(
            !row.starts_with('.'),
            "orphan punctuation on line: {:?}",
            row
        );
    }
    let rejoined = rows.join(" ");
    assert!(rejoined.contains("пытаешься"));
    assert!(rejoined.contains("результат"));
    assert!(rejoined.contains("исход."));
}

#[test]
fn test_narrow_table_wraps_cells_without_truncation_and_strips_links() {
    let theme = Theme::default();
    let md = "\
| Шифр | Где применялся |
|---|---|
| **A5/1** | Мобильная связь GSM (2G). [Описание A5/1](https://example.com) |";

    let rendered = render_markdown(md, 44, &theme);
    let full: Vec<String> = rendered.iter().map(line_text).collect();
    let joined = full.join("\n");

    assert!(joined.contains("A5/1"));
    assert!(!joined.contains("**A5/1**"));
    assert!(joined.contains("Описание A5/1"));
    assert!(!joined.contains("https://example.com"));
    assert!(!joined.contains('…'));
    assert!(joined.contains("GSM (2G)"));
}

#[test]
fn test_rich_markdown_preserves_link_hitboxes_and_nested_parens() {
    let theme = Theme::default();
    let md = "- [src/app.rs](file:///tmp/src/app.rs)\nСм. [Rust](https://en.wikipedia.org/wiki/Rust_(programming_language))";
    let rich = render_markdown_rich(md, 80, &theme);
    assert_eq!(rich.links.len(), 2);
    assert_eq!(rich.links[0].url, "file:///tmp/src/app.rs");
    assert_eq!(rich.links[0].line_idx, 0);
    assert_eq!(rich.links[0].start_col, 2);
    assert_eq!(rich.links[0].end_col, 12);
    assert_eq!(
        rich.links[1].url,
        "https://en.wikipedia.org/wiki/Rust_(programming_language)"
    );
    assert_ne!(rich.links[0].link_id, rich.links[1].link_id);
}

#[test]
fn test_bare_urls_link_ids_and_short_label() {
    let theme = Theme::default();
    let md = "Открой (https://example.com/docs/path) и file:///home/user/src/app.rs#L10-L20.";
    let rich = render_markdown_rich(md, 24, &theme);

    assert!(rich.links.len() >= 3);
    let https_segs: Vec<&LinkSpan> = rich
        .links
        .iter()
        .filter(|l| l.url == "https://example.com/docs/path")
        .collect();
    assert!(https_segs.len() >= 2, "expected wrapped bare URL segments");
    assert!(https_segs
        .iter()
        .all(|l| l.link_id == https_segs[0].link_id));

    let file_segs: Vec<&LinkSpan> = rich
        .links
        .iter()
        .filter(|l| l.url == "file:///home/user/src/app.rs#L10-L20")
        .collect();
    assert!(!file_segs.is_empty());
    assert_ne!(https_segs[0].link_id, file_segs[0].link_id);

    assert_eq!(
        short_link_label("file:///home/user/src/app.rs#L10-L20"),
        "app.rs#L10-L20"
    );
    assert_eq!(
        short_link_label("https://example.com/docs/"),
        "example.com/docs"
    );
}

#[test]
fn test_recursive_inline_fences_headings_lists_and_tables() {
    let theme = Theme::default();
    let md = "\
##### Заголовок с `кодом` и **жирным**

- Первый ***жирный курсив***, **смешанный `inline` и [ссылка](https://example.com)**, _курсив_, `foo_bar_baz`, 2*3*4 и ``внутри `backtick` тут``

~~~rust
fn demo() {}
~~~

| Колонка | Формула |
|---|---|
| A \\| B | значение |";

    let rich = render_markdown_rich(md, 44, &theme);
    let rows: Vec<String> = rich.lines.iter().map(line_text).collect();
    let joined = rows.join("\n");

    assert!(joined.contains("Заголовок с  кодом "));
    assert!(joined.contains("жирный курсив"));
    assert!(joined.contains("foo_bar_baz"));
    assert!(joined.contains("2*3*4"));
    assert!(joined.contains("внутри `backtick` тут"));
    assert!(joined.contains("┌─ rust ──"));
    assert!(joined.contains("┌─"));
    assert!(joined.contains("└─"));
    assert!(joined.contains("A | B"));
    assert_eq!(rich.links.len(), 1);
    assert_eq!(rich.links[0].url, "https://example.com");
    assert_eq!(rich.code_blocks.len(), 1);
    assert_eq!(rich.code_blocks[0].code, "fn demo() {}");
    assert!(joined.contains("[Копировать]"));
}

#[test]
fn test_agy_preset_plain_inline_code_and_minimal_table() {
    let theme = Theme::from_preset(crate::theme::ThemePreset::Agy);
    let md = "Файл `src/app.rs` готов.\n\n| A | B |\n|---|---|\n| 1 | 2 |";
    let rich = render_markdown_rich(md, 60, &theme);
    let joined: String = rich
        .lines
        .iter()
        .map(line_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(joined.contains("Файл src/app.rs готов."));
    assert!(!joined.contains("┌"));
    assert!(joined.contains("────"));
}

#[test]
fn test_markdown_wrap_joins_and_agy_bold_style() {
    let theme = Theme::from_preset(crate::theme::ThemePreset::Agy);
    let md = "Первый абзац с длинной фразой для переноса.\nВторой абзац.\n\n- пункт **жирный** и длинный перенос строки\n\n---\n\nhttps://example.com/very_long_unbroken_token_for_split";
    let rich = render_markdown_rich(md, 24, &theme);
    assert_eq!(rich.lines.len(), rich.line_meta.len());

    // First paragraph wrapped across multiple visual lines -> SoftSpace on continuations
    assert_eq!(rich.line_meta[0].join_prev, RowWrapJoin::Newline);
    assert_eq!(rich.line_meta[1].join_prev, RowWrapJoin::SoftSpace);

    // Second paragraph starts after hard \n -> Newline
    let second_idx = rich
        .lines
        .iter()
        .position(|l| line_text(l).starts_with("Второй"))
        .unwrap();
    assert_eq!(rich.line_meta[second_idx].join_prev, RowWrapJoin::Newline);

    // AGY bold is warm white text color (not blue accent) + BOLD modifier
    let bold_line = rich
        .lines
        .iter()
        .find(|l| l.spans.iter().any(|s| s.content.contains("жирный")))
        .unwrap();
    let bold_span = bold_line
        .spans
        .iter()
        .find(|s| s.content.contains("жирный"))
        .unwrap();
    assert_eq!(bold_span.style.fg, Some(theme.c(&theme.text)));
    assert!(bold_span.style.add_modifier.contains(Modifier::BOLD));

    // AGY short horizontal rule (8 chars instead of full 48)
    let rule_line = rich
        .lines
        .iter()
        .find(|l| line_text(l).starts_with('─'))
        .unwrap();
    assert_eq!(line_text(rule_line), "────────");

    // Overlong unbroken URL splits with SoftDirect
    let url_tail_idx = rich
        .lines
        .iter()
        .position(|l| line_text(l).contains("unbroken"))
        .unwrap();
    assert_eq!(
        rich.line_meta[url_tail_idx].join_prev,
        RowWrapJoin::SoftDirect
    );
}

#[test]
fn test_wrap_plain_fast_path_matches_edge_cases() {
    use super::wrapping::wrap_plain_with_joins;

    assert_eq!(
        wrap_plain_with_joins("  fn main() {", 40),
        vec![("  fn main() {".to_string(), RowWrapJoin::Newline)]
    );
    assert_eq!(
        wrap_plain_with_joins("foo   ", 40),
        vec![("foo".to_string(), RowWrapJoin::Newline)]
    );
    assert_eq!(
        wrap_plain_with_joins("   ", 40),
        vec![("   ".to_string(), RowWrapJoin::Newline)]
    );
    let tab_wrapped = wrap_plain_with_joins("\tfoo", 40);
    assert_eq!(tab_wrapped.len(), 1);
    assert!(tab_wrapped[0].0.contains("foo"));
    assert_eq!(
        wrap_plain_with_joins("привет мир", 40),
        vec![("привет мир".to_string(), RowWrapJoin::Newline)]
    );
    let long = "a".repeat(30);
    let long_wrapped = wrap_plain_with_joins(&long, 10);
    assert_eq!(long_wrapped.len(), 3);
    assert_eq!(long_wrapped[1].1, RowWrapJoin::SoftDirect);
}
