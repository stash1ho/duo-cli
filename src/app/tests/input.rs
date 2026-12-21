use crate::app::input::attachments::extract_at_images;
use crate::app::input::selection::extract_selected_text;
use crate::app::state::{App, SelectionTarget, TextSelection};
use crate::ui::{RowWrapJoin, SelectableRow};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use std::fs;

use super::fixtures::{make_test_app, make_test_app_with_history};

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

    // First plain Ctrl+C arms quit safely without losing state; second Ctrl+C quits.
    app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(!app.should_quit);
    assert!(app
        .notice
        .as_deref()
        .is_some_and(|n| n.contains("Ctrl+C ещё раз")));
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

struct TempDirGuard(std::path::PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn make_input_temp_dir(prefix: &str) -> TempDirGuard {
    let dir = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    TempDirGuard(dir)
}

fn next_paste_ctx(app: &mut App) -> crate::app::state::ClipboardPasteContext {
    app.input.paste_req_id = app.input.paste_req_id.wrapping_add(1);
    crate::app::state::ClipboardPasteContext {
        req_id: app.input.paste_req_id,
        thread_id: app.thread.id.clone(),
        input_epoch: app.input.input_epoch,
    }
}

#[test]
fn stale_clipboard_paste_ignored_after_chat_switch_new_clear_submit_modal_and_quit() {
    use crate::app::state::AppEvent;
    use crate::config::BusySendMode;
    use crate::platform::ClipboardReadResult;
    use crate::store::{HistoryStore, StorePaths};
    use crate::types::{ChatListEntry, ThreadKind};

    let root = make_input_temp_dir("duo-paste-stale");
    let paths = StorePaths::in_dir(&root.0);
    let (mut app, _rx) = make_test_app_with_history(HistoryStore::new_sync(paths.clone()));

    let assert_ignored =
        |app: &mut App, ctx: crate::app::state::ClipboardPasteContext, tag: &str| {
            let before_lines = app.input.lines.clone();
            let before_imgs = app.input.pending_images.clone();
            app.handle_clipboard_pasted(ctx.clone(), ClipboardReadResult::Text("stale".into()));
            assert_eq!(app.input.lines, before_lines, "{tag}: stale text applied");
            app.handle_app_event(AppEvent::ClipboardPasted {
                ctx,
                payload: ClipboardReadResult::Image(b"\x89PNG\r\n\x1a\nstale".to_vec()),
            });
            assert_eq!(
                app.input.pending_images, before_imgs,
                "{tag}: stale image applied"
            );
            let saved_count = fs::read_dir(&paths.attachments_dir)
                .map(|it| it.count())
                .unwrap_or(0);
            assert_eq!(saved_count, 0, "{tag}: stale image file created on disk");
        };

    // 1. Chat switch (open_chat_entry)
    let ctx_switch = next_paste_ctx(&mut app);
    app.open_chat_entry(ChatListEntry {
        id: "other-chat".into(),
        title: "Other".into(),
        updated_at: "2026-12-21 12:00".into(),
        sort_ts: 1,
        kind: ThreadKind::Gpt,
        agy_id: None,
        codex_id: None,
        duo_thread_id: Some("missing-thread".into()),
        workspaces: vec![root.0.to_string_lossy().to_string()],
        pinned: false,
    });
    assert_ignored(&mut app, ctx_switch, "chat_switch");

    // 2. New chat (reset_to_new_chat)
    let ctx_new = next_paste_ctx(&mut app);
    app.reset_to_new_chat(false);
    assert_ignored(&mut app, ctx_new, "new_chat");

    // 3. /clear (needs at least one message now that /clear checks ClearChat availability)
    app.thread.messages.push(crate::types::ChatMessage::basic(
        crate::types::MessageRole::User,
        "msg to clear",
    ));
    let ctx_clear = next_paste_ctx(&mut app);
    app.handle_slash_command("/clear");
    app.handle_key(crossterm::event::KeyEvent::from(
        crossterm::event::KeyCode::Char('y'),
    ));
    assert_ignored(&mut app, ctx_clear, "slash_clear");

    // 4. Submit (submit_input)
    app.agent.busy_label = Some("busy".into());
    app.config.busy_send_mode = BusySendMode::Queue;
    app.insert_str("queued msg");
    let ctx_submit = next_paste_ctx(&mut app);
    app.submit_input();
    app.agent.busy_label = None;
    app.agent.queued_prompts.clear();
    assert_ignored(&mut app, ctx_submit, "submit_input");

    // 5. Modal open
    let ctx_modal = next_paste_ctx(&mut app);
    app.modals.settings_modal.open = true;
    assert_ignored(&mut app, ctx_modal, "modal_open");
    app.modals.settings_modal.open = false;

    // 6. should_quit = true
    let ctx_quit = next_paste_ctx(&mut app);
    app.should_quit = true;
    assert_ignored(&mut app, ctx_quit, "should_quit");
}

#[test]
fn overlapping_clipboard_pastes_apply_latest_while_sequential_both_apply() {
    use crate::platform::ClipboardReadResult;

    let mut app = make_test_app();
    let req1 = next_paste_ctx(&mut app);
    let req2 = next_paste_ctx(&mut app);

    app.handle_clipboard_pasted(req1, ClipboardReadResult::Text("first ".into()));
    assert_eq!(app.input.lines, vec![""]);

    app.handle_clipboard_pasted(req2, ClipboardReadResult::Text("second ".into()));
    assert_eq!(app.input.lines, vec!["second "]);

    let req3 = next_paste_ctx(&mut app);
    app.handle_clipboard_pasted(req3, ClipboardReadResult::Text("third".into()));
    assert_eq!(app.input.lines, vec!["second third"]);
}

#[test]
fn clipboard_paste_limits_show_explicit_notices_and_unique_attachment_names() {
    use crate::platform::ClipboardReadResult;
    use crate::store::{HistoryStore, StorePaths};

    let root = make_input_temp_dir("duo-paste-limits");
    let paths = StorePaths::in_dir(&root.0);
    let (mut app, _rx) = make_test_app_with_history(HistoryStore::new_sync(paths.clone()));

    let ctx_big = next_paste_ctx(&mut app);
    app.handle_clipboard_pasted(
        ctx_big,
        ClipboardReadResult::ImageTooLarge {
            limit_bytes: 16 * 1024 * 1024,
        },
    );
    let big_notice = app.notice.as_deref().unwrap_or("");
    assert!(
        big_notice.contains("16 МБ"),
        "unexpected notice: {big_notice}"
    );
    assert!(app.input.pending_images.is_empty());
    assert!(!paths.attachments_dir.exists());

    let ctx_trunc = next_paste_ctx(&mut app);
    app.handle_clipboard_pasted(
        ctx_trunc,
        ClipboardReadResult::TextTruncated {
            text: "prefix".into(),
            limit_bytes: 2 * 1024 * 1024,
        },
    );
    let trunc_notice = app.notice.as_deref().unwrap_or("");
    assert!(
        trunc_notice.contains("обрезан"),
        "unexpected notice: {trunc_notice}"
    );
    assert_eq!(app.input.lines, vec!["prefix"]);

    let ctx_img1 = next_paste_ctx(&mut app);
    app.handle_clipboard_pasted(
        ctx_img1,
        ClipboardReadResult::Image(b"\x89PNG\r\n\x1a\nfirst".to_vec()),
    );
    let ctx_img2 = next_paste_ctx(&mut app);
    app.handle_clipboard_pasted(
        ctx_img2,
        ClipboardReadResult::Image(b"\x89PNG\r\n\x1a\nsecond".to_vec()),
    );

    assert_eq!(app.input.pending_images.len(), 2);
    assert_ne!(app.input.pending_images[0], app.input.pending_images[1]);

    for p_str in &app.input.pending_images {
        let p = std::path::Path::new(p_str);
        assert!(p.starts_with(&paths.attachments_dir));
        let name = p.file_name().unwrap().to_string_lossy();
        assert!(name.starts_with("img_") && name.ends_with(".png"), "{name}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }
}

#[test]
fn discarded_draft_attachment_cleaned_without_touching_user_or_saved_files() {
    use crate::platform::ClipboardReadResult;
    use crate::store::{HistoryStore, StorePaths};
    use crate::types::{ChatMessage, MessageRole};

    let root = make_input_temp_dir("duo-draft-gc");
    let ws = root.0.join("ws");
    fs::create_dir_all(&ws).unwrap();
    let paths = StorePaths::in_dir(&root.0.join("store"));
    let (mut app, _rx) = make_test_app_with_history(HistoryStore::new_sync(paths.clone()));
    app.thread.workspace = ws.to_string_lossy().to_string();

    let ctx_draft = next_paste_ctx(&mut app);
    app.handle_clipboard_pasted(
        ctx_draft,
        ClipboardReadResult::Image(b"\x89PNG\r\n\x1a\ndraft".to_vec()),
    );
    assert_eq!(app.input.pending_images.len(), 1);
    let draft_path = std::path::PathBuf::from(&app.input.pending_images[0]);
    assert!(draft_path.exists());

    let user_png = ws.join("user_pic.png");
    fs::write(&user_png, b"\x89PNG\r\n\x1a\nuser").unwrap();
    app.attach_image_path(&user_png.to_string_lossy());
    assert_eq!(app.input.pending_images.len(), 2);

    app.handle_slash_command("/img clear");
    assert!(app.input.pending_images.is_empty());
    assert!(!draft_path.exists(), "unsent draft png should be removed");
    assert!(user_png.exists(), "external user png must be preserved");

    // Pasted PNG referenced in thread.messages is preserved by cleanup_unsent_draft_attachments().
    let ctx_saved = next_paste_ctx(&mut app);
    app.handle_clipboard_pasted(
        ctx_saved,
        ClipboardReadResult::Image(b"\x89PNG\r\n\x1a\nsaved".to_vec()),
    );
    let saved_path_str = app.input.pending_images[0].clone();
    let mut msg = ChatMessage::basic(MessageRole::User, "with image");
    msg.images.push(saved_path_str.clone());
    app.thread.messages.push(msg);

    app.cleanup_unsent_draft_attachments();
    assert!(
        std::path::Path::new(&saved_path_str).exists(),
        "referenced attachment must not be deleted by draft cleanup"
    );
}
