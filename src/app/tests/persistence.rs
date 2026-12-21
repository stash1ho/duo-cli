use crate::app::state::AppEvent;
use crate::app::tests::fixtures::make_test_app_with_history;
use crate::store::{HistoryStore, StorePaths};
use crate::types::{ChatListEntry, ChatMessage, DuoThread, MessageRole, ThreadKind};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc as std_mpsc, Arc, Mutex};
use std::time::Duration;

struct TempDirGuard(PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn make_temp_root(prefix: &str) -> TempDirGuard {
    let dir = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    TempDirGuard(dir)
}

fn make_thread(id: &str, title: &str, msg: &str) -> DuoThread {
    let mut t = DuoThread::new("/tmp/ws".into());
    t.id = id.to_string();
    t.title = title.to_string();
    t.messages.push(ChatMessage::basic(MessageRole::User, msg));
    t
}

fn entry_for_duo(t: &DuoThread) -> ChatListEntry {
    ChatListEntry {
        id: t.id.clone(),
        title: t.title.clone(),
        updated_at: "2026-12-21 12:00".into(),
        sort_ts: t.updated_at.timestamp(),
        kind: ThreadKind::Gpt,
        agy_id: None,
        codex_id: None,
        duo_thread_id: Some(t.id.clone()),
        workspaces: vec![t.workspace.clone()],
        pinned: t.pinned,
    }
}

#[tokio::test]
async fn deleting_active_chat_does_not_resurrect_on_shutdown() {
    let root = make_temp_root("duo-app-delete-active");
    let paths = StorePaths::in_dir(&root.0);
    let history = HistoryStore::new(paths.clone(), |_| {});
    let (mut app, _rx) = make_test_app_with_history(history);

    let active = make_thread("active-id", "Активный", "сообщение");
    app.thread.replace(active.clone());
    app.spawn_save_thread();
    app.history.flush().await.unwrap();
    let active_path = paths.threads_dir.join("active-id.json");
    assert!(active_path.exists());

    app.modals.chat_list.open = true;
    app.modals.chat_list.items = vec![entry_for_duo(&active)];
    app.handle_key(KeyEvent::new(KeyCode::Delete, KeyModifiers::NONE));
    // Safe default focus is on Cancel; confirm explicitly with 'y'.
    assert!(app.modals.confirmation.is_some());
    app.handle_key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));

    assert_ne!(app.thread.id, "active-id");
    assert!(app.thread.messages.is_empty());

    app.shutdown_persistence().await.unwrap();
    assert!(!active_path.exists(), "deleted active chat was resurrected");
}

#[tokio::test]
async fn save_switch_chat_and_reopen_returns_latest_while_disk_blocked() {
    let root = make_temp_root("duo-app-switch-blocked");
    let paths = StorePaths::in_dir(&root.0);

    let (entered_tx, entered_rx) = std_mpsc::channel::<()>();
    let (release_tx, release_rx) = std_mpsc::channel::<()>();
    let release_rx = Arc::new(Mutex::new(Some(release_rx)));
    let should_block = Arc::new(AtomicBool::new(false));
    let should_block_h = should_block.clone();
    let entered_tx_h = Arc::new(Mutex::new(Some(entered_tx)));
    let hook = Arc::new(move |label: &str| {
        if label == "save:chat-a" && should_block_h.swap(false, Ordering::SeqCst) {
            if let Some(tx) = entered_tx_h.lock().unwrap().take() {
                let _ = tx.send(());
            }
            if let Some(rx) = release_rx.lock().unwrap().take() {
                let _ = rx.recv();
            }
        }
    });

    let history = HistoryStore::new_with_hook(paths.clone(), Some(hook), |_| {});
    let (mut app, _rx) = make_test_app_with_history(history);

    let chat_a = make_thread("chat-a", "Чат A", "a-v1");
    let chat_b = make_thread("chat-b", "Чат B", "b-v1");
    app.thread.replace(chat_b.clone());
    app.spawn_save_thread();
    app.thread.replace(chat_a.clone());
    app.spawn_save_thread();
    app.history.flush().await.unwrap();

    // Block next save of chat-a before updating it and switching away and back.
    should_block.store(true, Ordering::SeqCst);
    app.thread
        .messages
        .push(ChatMessage::basic(MessageRole::User, "a-v2-latest"));
    app.open_chat_entry(entry_for_duo(&chat_b));
    assert_eq!(app.thread.id, "chat-b");

    // Wait deterministically until worker is paused inside save:chat-a.
    tokio::task::spawn_blocking(move || entered_rx.recv_timeout(Duration::from_secs(5)).unwrap())
        .await
        .unwrap();

    // Fast reopen of chat-a while disk write is still blocked must see latest message.
    app.open_chat_entry(entry_for_duo(&chat_a));
    assert_eq!(app.thread.id, "chat-a");
    assert!(app
        .thread
        .messages
        .iter()
        .any(|m| m.content == "a-v2-latest"));

    // Release barrier and verify final disk content.
    let _ = release_tx.send(());
    app.shutdown_persistence().await.unwrap();
    let raw = fs::read_to_string(paths.threads_dir.join("chat-a.json")).unwrap();
    let saved: DuoThread = serde_json::from_str(&raw).unwrap();
    assert!(saved.messages.iter().any(|m| m.content == "a-v2-latest"));
}

#[tokio::test]
async fn shutdown_with_non_empty_queue_persists_all_changes() {
    let root = make_temp_root("duo-app-shutdown-queue");
    let paths = StorePaths::in_dir(&root.0);

    let (entered_tx, entered_rx) = std_mpsc::channel::<()>();
    let (release_tx, release_rx) = std_mpsc::channel::<()>();
    let release_rx = Arc::new(Mutex::new(Some(release_rx)));
    let entered_tx_h = Arc::new(Mutex::new(Some(entered_tx)));
    let hook = Arc::new(move |label: &str| {
        if label == "save:gate" {
            if let Some(tx) = entered_tx_h.lock().unwrap().take() {
                let _ = tx.send(());
            }
            if let Some(rx) = release_rx.lock().unwrap().take() {
                let _ = rx.recv();
            }
        }
    });

    let history = HistoryStore::new_with_hook(paths.clone(), Some(hook), |_| {});
    let (mut app, _rx) = make_test_app_with_history(history);

    app.thread.replace(make_thread("gate", "Gate", "first"));
    app.spawn_save_thread();
    tokio::task::spawn_blocking(move || entered_rx.recv_timeout(Duration::from_secs(5)).unwrap())
        .await
        .unwrap();

    // Queue final thread and input history while worker is blocked on gate.
    app.thread
        .replace(make_thread("final-chat", "Final", "last-msg"));
    app.config.persist_input_history = true;
    app.input.global_prompt_history = vec!["saved-prompt".into()];
    assert!(!paths.threads_dir.join("final-chat.json").exists());
    assert!(!paths.history_path.exists());

    let shut_task = tokio::spawn(async move {
        let res = app.shutdown_persistence().await;
        (app, res)
    });
    let _ = release_tx.send(());
    let (_app, res) = tokio::time::timeout(Duration::from_secs(5), shut_task)
        .await
        .unwrap()
        .unwrap();
    res.unwrap();

    assert!(paths.threads_dir.join("gate.json").exists());
    let raw = fs::read_to_string(paths.threads_dir.join("final-chat.json")).unwrap();
    let final_t: DuoThread = serde_json::from_str(&raw).unwrap();
    assert_eq!(final_t.messages[0].content, "last-msg");
    let hist_raw = fs::read_to_string(&paths.history_path).unwrap();
    assert!(hist_raw.contains("saved-prompt"));
}

#[tokio::test]
async fn filesystem_error_on_save_is_reported_to_app() {
    let root = make_temp_root("duo-app-fs-err");
    let paths = StorePaths::in_dir(&root.0);
    // Block threads directory creation with a regular file.
    fs::write(&paths.threads_dir, b"not-a-dir").unwrap();

    let (err_tx, mut err_rx) = tokio::sync::mpsc::unbounded_channel();
    let history = HistoryStore::new(paths, move |msg| {
        let _ = err_tx.send(AppEvent::SaveError(msg));
    });
    let (mut app, _rx) = make_test_app_with_history(history);
    app.thread.replace(make_thread("err-chat", "Err", "hello"));
    app.spawn_save_thread();

    let flush_res = app.history.flush().await;
    assert!(flush_res.is_err());

    let ev = err_rx.try_recv().expect("expected AppEvent::SaveError");
    assert!(matches!(ev, AppEvent::SaveError(_)));
    app.handle_app_event(ev);
    assert!(app
        .notice
        .as_deref()
        .is_some_and(|n| n.contains("Ошибка сохранения")));
}

#[tokio::test]
async fn final_save_error_on_exit_is_not_swallowed() {
    let root = make_temp_root("duo-app-exit-err");
    let paths = StorePaths::in_dir(&root.0);
    fs::write(&paths.threads_dir, b"not-a-dir").unwrap();

    let history = HistoryStore::new(paths, |_| {});
    let (mut app, _rx) = make_test_app_with_history(history);
    app.thread
        .replace(make_thread("exit-err", "Exit", "important"));
    app.config.persist_input_history = false;

    let res = app.shutdown_persistence().await;
    let errs = res.expect_err("final save error must not be swallowed");
    assert!(
        errs.iter().any(|e| e.contains("Ошибка сохранения")),
        "unexpected errors: {errs:?}"
    );
}

#[tokio::test]
async fn draw_error_before_exit_cancels_active_agent_and_persists_history() {
    let root = make_temp_root("duo-app-draw-err");
    let paths = StorePaths::in_dir(&root.0);
    let history = HistoryStore::new(paths.clone(), |_| {});
    let (mut app, rx) = make_test_app_with_history(history);

    let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
    app.agent.cancel_tx = Some(cancel_tx);
    app.agent.busy_label = Some("working".into());
    app.thread
        .replace(make_thread("draw-err-thread", "Draw Err", "saved message"));
    app.config.persist_input_history = true;
    app.input.global_prompt_history = vec!["p1".into()];
    app.needs_redraw = true;

    let mut pending = futures::stream::pending();
    let err = app
        .run_loop(rx, &mut pending, |_| {
            Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "draw boom",
            ))
        })
        .await
        .expect_err("expected draw error");

    assert_eq!(err.kind(), std::io::ErrorKind::BrokenPipe);
    assert!(err.to_string().contains("draw boom"));
    assert!(*cancel_rx.borrow());
    assert!(paths.threads_dir.join("draw-err-thread.json").exists());
    assert!(paths.history_path.exists());
}

#[tokio::test]
async fn draw_error_and_shutdown_save_error_preserve_both_errors() {
    let root = make_temp_root("duo-app-draw-and-save-err");
    let paths = StorePaths::in_dir(&root.0);
    fs::write(&paths.threads_dir, b"not-a-dir").unwrap();

    let history = HistoryStore::new(paths, |_| {});
    let (mut app, rx) = make_test_app_with_history(history);
    app.thread
        .replace(make_thread("both-err", "Both Err", "important"));
    app.config.persist_input_history = false;
    app.needs_redraw = true;

    let mut pending = futures::stream::pending();
    let err = app
        .run_loop(rx, &mut pending, |_| {
            Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "draw boom",
            ))
        })
        .await
        .expect_err("expected combined draw and save error");

    let msg = err.to_string();
    assert!(msg.contains("draw boom"), "missing draw error in: {msg}");
    assert!(
        msg.contains("Ошибка сохранения"),
        "missing save error in: {msg}"
    );
}

#[tokio::test]
async fn terminal_stream_error_cancels_and_persists_before_returning_error() {
    let root = make_temp_root("duo-app-stream-err");
    let paths = StorePaths::in_dir(&root.0);
    let history = HistoryStore::new(paths.clone(), |_| {});
    let (mut app, rx) = make_test_app_with_history(history);

    let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
    app.agent.cancel_tx = Some(cancel_tx);
    app.agent.busy_label = Some("working".into());
    app.thread
        .replace(make_thread("tty-err-thread", "TTY Err", "persisted"));
    app.needs_redraw = false;

    let mut stream = futures::stream::iter([Err(std::io::Error::other("tty lost"))]);
    let err = app
        .run_loop(rx, &mut stream, |_| Ok(()))
        .await
        .expect_err("expected terminal stream error");

    assert!(err.to_string().contains("tty lost"));
    assert!(*cancel_rx.borrow());
    assert!(paths.threads_dir.join("tty-err-thread.json").exists());
}

#[tokio::test]
async fn open_chat_list_reports_flush_and_corrupt_meta_errors_as_app_events() {
    // (a) Corrupt chat_meta.json surfaces warning via SaveError after ChatsLoaded.
    let root = make_temp_root("duo-app-open-list-corrupt");
    let paths = StorePaths::in_dir(&root.0);
    fs::write(&paths.meta_path, b"{corrupt").unwrap();

    let history = HistoryStore::new(paths, |_| {});
    let (mut app, mut rx) = make_test_app_with_history(history);
    app.config.agy_bin = "/nonexistent/agy-bin".into();
    app.config.persist_input_history = false;

    app.open_chat_list();

    let mut saw_loaded = false;
    let mut saw_save_error = false;
    while !(saw_loaded && saw_save_error) {
        let ev = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("timed out waiting for chat list events")
            .expect("event channel closed");
        match &ev {
            AppEvent::ChatsLoaded(_) => saw_loaded = true,
            AppEvent::SaveError(_) => saw_save_error = true,
            _ => {}
        }
        app.handle_app_event(ev);
    }
    assert!(
        app.notice
            .as_deref()
            .is_some_and(|n| n.contains("повреждён")),
        "unexpected notice: {:?}",
        app.notice.as_deref()
    );
    app.shutdown_persistence().await.unwrap();

    // (b) Flush failure before listing surfaces as AppEvent::SaveError.
    let root_b = make_temp_root("duo-app-open-list-flush-err");
    let paths_b = StorePaths::in_dir(&root_b.0);
    fs::write(&paths_b.threads_dir, b"not-a-dir").unwrap();

    let history_b = HistoryStore::new(paths_b, |_| {});
    let (mut app_b, mut rx_b) = make_test_app_with_history(history_b);
    app_b.config.agy_bin = "/nonexistent/agy-bin".into();
    app_b.config.persist_input_history = false;
    app_b
        .history
        .save_thread(make_thread("bad-save", "Bad", "msg"))
        .unwrap();

    app_b.open_chat_list();

    let mut saw_loaded_b = false;
    let mut flush_err_msg = None;
    while !(saw_loaded_b && flush_err_msg.is_some()) {
        let ev = tokio::time::timeout(Duration::from_secs(5), rx_b.recv())
            .await
            .expect("timed out waiting for flush error event")
            .expect("event channel closed");
        match &ev {
            AppEvent::ChatsLoaded(_) => saw_loaded_b = true,
            AppEvent::SaveError(msg) => flush_err_msg = Some(msg.clone()),
            _ => {}
        }
        app_b.handle_app_event(ev);
    }
    let err_msg = flush_err_msg.expect("expected flush SaveError");
    assert!(
        err_msg.contains("Ошибка сохранения"),
        "unexpected flush SaveError: {err_msg}"
    );
    assert!(app_b
        .notice
        .as_deref()
        .is_some_and(|n| n.contains("Ошибка сохранения")));
    let _ = app_b.shutdown_persistence().await;
}
