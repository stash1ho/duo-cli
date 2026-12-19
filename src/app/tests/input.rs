use crate::app::input::attachments::extract_at_images;
use crate::app::input::selection::extract_selected_text;
use crate::app::state::{App, SelectionTarget, TextSelection};
use crate::ui::{RowWrapJoin, SelectableRow};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use std::fs;

use super::fixtures::make_test_app;

#[test]
fn test_extract_at_images_filters_existing_image_files() {
    let tmp = std::env::temp_dir().join(format!("duo_img_test_{}", uuid::Uuid::new_v4()));
    let _ = fs::create_dir_all(&tmp);
    let img = tmp.join("screen.PNG");
    let txt = tmp.join("notes.txt");
    fs::write(&img, b"fake").unwrap();
    fs::write(&txt, b"hello").unwrap();

    let prompt = "Глянь @screen.PNG, и не трогай @notes.txt и @missing.png";
    let res = extract_at_images(prompt, &tmp.to_string_lossy());
    assert_eq!(res.len(), 1);
    assert!(res[0].ends_with("screen.PNG"));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_backslash_enter_continuation_and_escape() {
    let mut app = make_test_app();
    app.insert_str("первая\\");
    app.handle_enter_key(KeyModifiers::NONE, true);
    assert_eq!(app.input.lines, vec!["первая", ""]);
    assert_eq!((app.input.cursor_row, app.input.cursor_col), (1, 0));

    // Even number of backslashes (`\\`) unescapes to `\` and submits.
    let mut app2 = make_test_app();
    app2.insert_str("/clear\\\\");
    app2.handle_enter_key(KeyModifiers::NONE, true);
    assert_eq!(app2.input.prompt_history, vec!["/clear\\"]);
    assert_eq!(app2.input.lines, vec![""]);
}

#[test]
fn test_readline_editing_utf8_words_and_lines() {
    let mut app = make_test_app();
    app.insert_str("Привет мир foo_bar тест");
    app.move_word_left();
    assert_eq!(app.input.cursor_col, 19); // before "тест"
    app.delete_word_backward();
    assert_eq!(app.input.lines[0], "Привет мир тест");
    app.delete_to_line_start();
    assert_eq!(app.input.lines[0], "тест");
    app.input.cursor_col = 2;
    app.delete_to_line_end();
    assert_eq!(app.input.lines[0], "те");

    app.insert_str(" abc def");
    app.input.cursor_col = 2;
    app.delete_word_forward();
    assert_eq!(app.input.lines[0], "те def");
}

#[test]
fn test_history_navigation_preserves_draft_and_separates_bash() {
    let mut app = make_test_app();
    App::push_history_entry(&mut app.input.prompt_history, "первый");
    App::push_history_entry(&mut app.input.prompt_history, "второй\nмногострочный");
    App::push_history_entry(&mut app.input.bash_history, "ls -la");

    app.insert_str("черновик");
    app.history_up();
    assert_eq!(app.input.lines, vec!["второй", "многострочный"]);
    assert_eq!((app.input.cursor_row, app.input.cursor_col), (0, 6));
    app.history_up();
    assert_eq!(app.input.lines, vec!["первый"]);
    app.history_down();
    assert_eq!(app.input.lines, vec!["второй", "многострочный"]);
    assert_eq!((app.input.cursor_row, app.input.cursor_col), (1, 13));
    app.history_down();
    assert_eq!(app.input.lines, vec!["черновик"]);
    assert!(app.input.history_idx.is_none());

    app.set_bash_mode(true);
    app.history_up();
    assert_eq!(app.input.lines, vec!["ls -la"]);
}

#[test]
fn test_insert_str_normalizes_crlf_and_cr() {
    let mut app = make_test_app();
    app.insert_str("aaX");
    app.input.cursor_col = 2;
    app.insert_str("11\r\n22\r33");
    assert_eq!(app.input.lines, vec!["aa11", "22", "33X"]);
    assert_eq!((app.input.cursor_row, app.input.cursor_col), (2, 2));
}

#[test]
fn test_extract_selected_text_single_and_multiline() {
    let rows = vec![
        SelectableRow {
            text: "Привет мир".to_string(),
            ..Default::default()
        },
        SelectableRow {
            text: "cargo test --offline".to_string(),
            ..Default::default()
        },
        SelectableRow {
            text: "Третья строка".to_string(),
            ..Default::default()
        },
    ];
    let rect = Rect::new(2, 5, 40, 3);

    // Forward single-line slice
    assert_eq!(extract_selected_text(&rows, rect, (2, 5), (7, 5)), "Привет");
    // Reverse multiline slice
    assert_eq!(
        extract_selected_text(&rows, rect, (7, 7), (9, 5)),
        "мир\ncargo test --offline\nТретья"
    );
    // Out of bounds returns empty
    assert_eq!(extract_selected_text(&rows, rect, (2, 0), (5, 2)), "");
}

#[test]
fn test_ctrl_c_copies_selection_without_quitting() {
    let mut app = make_test_app();
    app.viewport.feed_rect = Rect::new(1, 2, 30, 2);
    app.viewport.feed_rows = vec![
        SelectableRow {
            text: "hello duo".to_string(),
            ..Default::default()
        },
        SelectableRow {
            text: "second line".to_string(),
            ..Default::default()
        },
    ];
    app.selection.mouse = Some(TextSelection {
        target: SelectionTarget::Feed,
        start: (1, 2),
        end: (5, 2),
        active: false,
    });
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(!app.should_quit);
    assert!(app.selection.mouse.is_none());
    assert_eq!(app.notice.as_deref(), Some("Выделенный текст скопирован"));

    // Plain Ctrl+C with no active selection still quits
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(app.should_quit);
}

#[test]
fn test_extract_selected_text_unwraps_soft_wraps_and_preserves_hard_breaks() {
    let rows = vec![
        SelectableRow {
            text: "> Первый длинный абзац".to_string(),
            join_prev: RowWrapJoin::Newline,
            cont_prefix_cols: 0,
            lead_skip_cols: 2,
        },
        SelectableRow {
            text: "  перенесённый по ширине".to_string(),
            join_prev: RowWrapJoin::SoftSpace,
            cont_prefix_cols: 2,
            lead_skip_cols: 2,
        },
        SelectableRow {
            text: "  и https://example.com/path/to/".to_string(),
            join_prev: RowWrapJoin::SoftSpace,
            cont_prefix_cols: 2,
            lead_skip_cols: 2,
        },
        SelectableRow {
            text: "  resource.txt".to_string(),
            join_prev: RowWrapJoin::SoftDirect,
            cont_prefix_cols: 2,
            lead_skip_cols: 2,
        },
        SelectableRow {
            text: String::new(),
            join_prev: RowWrapJoin::Newline,
            cont_prefix_cols: 0,
            lead_skip_cols: 0,
        },
        SelectableRow {
            text: "Второй абзац.".to_string(),
            join_prev: RowWrapJoin::Newline,
            cont_prefix_cols: 0,
            lead_skip_cols: 0,
        },
    ];
    let rect = Rect::new(0, 0, 40, 6);
    let copied = extract_selected_text(&rows, rect, (0, 0), (20, 5));
    assert_eq!(
            copied,
            "Первый длинный абзац перенесённый по ширине и https://example.com/path/to/resource.txt\n\nВторой абзац."
        );
}

#[test]
fn test_input_mouse_and_keyboard_selection_copy() {
    let mut app = make_test_app();
    app.insert_str("нужно реализовать\nотправление");
    // Cursor is at (1, 11). Shift+Home selects "отправление" on row 1.
    app.handle_key(KeyEvent::new(KeyCode::Home, KeyModifiers::SHIFT));
    assert_eq!(
        app.extract_input_selection().as_deref(),
        Some("отправление")
    );

    // Ctrl+C copies input selection without quitting!
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(!app.should_quit);
    assert!(app.selection.input_anchor.is_none());
    assert_eq!(app.notice.as_deref(), Some("Выделенный текст скопирован"));

    // Alt+A selects all lines, typing replaces selection cleanly.
    app.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::ALT));
    assert_eq!(
        app.extract_input_selection().as_deref(),
        Some("нужно реализовать\nотправление")
    );
    app.handle_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE));
    assert_eq!(app.input.lines, vec!["z"]);

    // Soft-wrapped input mouse selection unwraps properly via input_rect + input_rows.
    app.viewport.input_rect = Rect::new(1, 20, 30, 2);
    app.viewport.input_rows = vec![
        SelectableRow {
            text: "> нужно".to_string(),
            join_prev: RowWrapJoin::Newline,
            cont_prefix_cols: 0,
            lead_skip_cols: 2,
        },
        SelectableRow {
            text: "  реализовать".to_string(),
            join_prev: RowWrapJoin::SoftSpace,
            cont_prefix_cols: 2,
            lead_skip_cols: 2,
        },
    ];
    app.selection.mouse = Some(TextSelection {
        target: SelectionTarget::Input,
        start: (1, 20),
        end: (16, 21),
        active: false,
    });
    let extracted = app.extract_current_mouse_selection(app.selection.mouse.unwrap());
    assert_eq!(extracted, "нужно реализовать");
}
