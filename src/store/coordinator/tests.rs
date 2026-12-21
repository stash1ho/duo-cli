use super::commands::{Envelope, FlushMode, HistoryCommand};
use super::{HistoryStore, StorePaths};
use crate::store::metadata::{
    chat_entry_key, load_chat_meta_from, ChatMetaLoadError, ChatMetaStore,
};
use crate::store::threads::{
    delete_duo_thread_in, is_empty_thread, list_all_chats_with_sources, load_duo_thread_from,
    save_thread_to_dir,
};
use crate::types::{ChatMessage, DuoThread, MessageRole};
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc as std_mpsc, Arc, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;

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

#[cfg(unix)]
struct PermissionGuard {
    path: PathBuf,
    mode: u32,
}

#[cfg(unix)]
impl PermissionGuard {
    fn new(path: PathBuf, restore_mode: u32) -> Self {
        Self {
            path,
            mode: restore_mode,
        }
    }
}

#[cfg(unix)]
impl Drop for PermissionGuard {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(self.mode));
    }
}

fn make_thread(id: &str, title: &str, msg: &str) -> DuoThread {
    let mut t = DuoThread::new("/tmp/ws".into());
    t.id = id.to_string();
    t.title = title.to_string();
    t.messages.push(ChatMessage::basic(MessageRole::User, msg));
    t
}

async fn wait_rx(rx: std_mpsc::Receiver<()>) {
    tokio::task::spawn_blocking(move || rx.recv_timeout(Duration::from_secs(5)).unwrap())
        .await
        .unwrap();
}

#[tokio::test]
async fn missing_chat_meta_returns_default_and_allows_updates() {
    let root = make_temp_root("duo-meta-missing");
    let paths = StorePaths::in_dir(&root.0);
    assert!(!paths.meta_path.exists());

    let meta = load_chat_meta_from(&paths.meta_path).unwrap();
    assert_eq!(meta, ChatMetaStore::default());

    let mut store = HistoryStore::new(paths.clone(), |_| {});
    store
        .save_thread(make_thread("t1", "Initial", "hello"))
        .unwrap();
    store
        .set_pinned("duo:t1".into(), Some("t1".into()), true)
        .unwrap();
    store
        .rename_chat("duo:t1".into(), Some("t1".into()), "Renamed".into())
        .unwrap();
    store.shutdown().await.unwrap();

    let saved_meta = load_chat_meta_from(&paths.meta_path).unwrap();
    assert!(saved_meta.pinned.contains("duo:t1"));
    assert_eq!(
        saved_meta.custom_titles.get("duo:t1").map(String::as_str),
        Some("Renamed")
    );

    let saved_thread = load_duo_thread_from(&paths.threads_dir, "t1").unwrap();
    assert!(saved_thread.pinned);
    assert_eq!(saved_thread.title, "Renamed");
}

#[tokio::test]
async fn corrupt_chat_meta_returns_error_and_preserves_original_file() {
    let root = make_temp_root("duo-meta-corrupt");
    let paths = StorePaths::in_dir(&root.0);
    let corrupt_bytes = b"{corrupt";
    fs::write(&paths.meta_path, corrupt_bytes).unwrap();

    assert!(matches!(
        load_chat_meta_from(&paths.meta_path),
        Err(ChatMetaLoadError::Corrupt { .. })
    ));

    let mut store = HistoryStore::new(paths.clone(), |_| {});
    store
        .save_thread(make_thread("t1", "Title", "hello"))
        .unwrap();
    assert!(store.flush().await.is_err());
    assert!(paths.threads_dir.join("t1.json").exists());
    assert_eq!(fs::read(&paths.meta_path).unwrap(), corrupt_bytes);

    store
        .rename_chat("duo:t1".into(), Some("t1".into()), "New Title".into())
        .unwrap();
    assert!(store.flush().await.is_err());
    assert_eq!(fs::read(&paths.meta_path).unwrap(), corrupt_bytes);

    store
        .set_pinned("duo:t1".into(), Some("t1".into()), true)
        .unwrap();
    assert!(store.flush().await.is_err());
    assert_eq!(fs::read(&paths.meta_path).unwrap(), corrupt_bytes);

    store
        .delete_chat("duo:t1".into(), Some("t1".into()), None, None)
        .unwrap();
    assert!(store.flush().await.is_err());
    assert_eq!(fs::read(&paths.meta_path).unwrap(), corrupt_bytes);

    let loaded = list_all_chats_with_sources(&paths, None, None, false).await;
    assert!(loaded.warning.is_some());

    let _ = store.shutdown().await;
    assert_eq!(fs::read(&paths.meta_path).unwrap(), corrupt_bytes);
}

#[tokio::test]
async fn unreadable_chat_meta_returns_permission_denied_and_io_error_without_overwriting() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let root = make_temp_root("duo-meta-perm");
        let paths = StorePaths::in_dir(&root.0);
        let sentinel = b"{\"pinned\":[\"keep\"]}";
        fs::write(&paths.meta_path, sentinel).unwrap();

        {
            let _perm_guard = PermissionGuard::new(paths.meta_path.clone(), 0o600);
            fs::set_permissions(&paths.meta_path, fs::Permissions::from_mode(0o000)).unwrap();

            assert!(matches!(
                load_chat_meta_from(&paths.meta_path),
                Err(ChatMetaLoadError::PermissionDenied { .. })
            ));

            let mut store = HistoryStore::new(paths.clone(), |_| {});
            store.set_pinned("duo:keep".into(), None, false).unwrap();
            assert!(store.flush().await.is_err());

            store
                .rename_chat("duo:keep".into(), None, "Other".into())
                .unwrap();
            assert!(store.flush().await.is_err());

            store
                .delete_chat("duo:keep".into(), None, None, None)
                .unwrap();
            assert!(store.flush().await.is_err());

            let _ = store.shutdown().await;
        }

        assert_eq!(fs::read(&paths.meta_path).unwrap(), sentinel);
    }

    let root_dir = make_temp_root("duo-meta-dir");
    let paths_dir = StorePaths::in_dir(&root_dir.0);
    fs::create_dir_all(&paths_dir.meta_path).unwrap();
    assert!(matches!(
        load_chat_meta_from(&paths_dir.meta_path),
        Err(ChatMetaLoadError::Io { .. })
    ));
}

#[tokio::test]
async fn deleting_codex_linked_duo_chat_hides_codex_entry_without_modifying_source_file() {
    let root = make_temp_root("duo-delete-codex-linked");
    let paths = StorePaths::in_dir(&root.0);
    let codex_index = root.0.join("session_index.jsonl");
    let codex_bytes =
        br#"{"id":"codex-1","thread_name":"Codex Linked","updated_at":"2026-12-20T12:00:00Z"}"#
            .to_vec();
    fs::write(&codex_index, &codex_bytes).unwrap();

    let mut store = HistoryStore::new(paths.clone(), |_| {});
    let mut thread = make_thread("duo-codex-1", "Duo Codex", "msg");
    thread.codex_session_id = Some("codex-1".into());
    store.save_thread(thread).unwrap();
    store.flush().await.unwrap();

    let before = list_all_chats_with_sources(&paths, None, Some(&codex_index), false).await;
    assert!(before
        .items
        .iter()
        .any(|e| chat_entry_key(e) == "duo:duo-codex-1"));
    assert!(!before
        .items
        .iter()
        .any(|e| chat_entry_key(e) == "codex:codex-1"));

    store
        .delete_chat(
            "duo:duo-codex-1".into(),
            Some("duo-codex-1".into()),
            None,
            None,
        )
        .unwrap();
    store.flush().await.unwrap();

    let after = list_all_chats_with_sources(&paths, None, Some(&codex_index), false).await;
    assert!(after.items.is_empty());
    assert_eq!(fs::read(&codex_index).unwrap(), codex_bytes);

    store.shutdown().await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn deleting_agy_linked_duo_chat_hides_agy_entry_without_modifying_source_script() {
    use std::os::unix::fs::PermissionsExt;

    let root = make_temp_root("duo-delete-agy-linked");
    let paths = StorePaths::in_dir(&root.0);
    let agy_uuid = "11111111-1111-4111-8111-111111111111";
    let script_path = root.0.join("fake-agy.sh");
    let script_bytes = format!(
        "#!/bin/sh\nprintf '%s\\n' 'ID                                    SIZE    UPDATED           STATUS  TITLE'\nprintf '%s\\n' '{agy_uuid}  1.0 MB  2026-12-20 12:00  active  AGY Linked'\n"
    );
    fs::write(&script_path, script_bytes.as_bytes()).unwrap();
    fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755)).unwrap();
    let script_str = script_path.to_str().unwrap();

    // Ensure the fake AGY script output is actually parsed before linking.
    let unlinked = list_all_chats_with_sources(&paths, Some(script_str), None, false).await;
    assert!(unlinked
        .items
        .iter()
        .any(|e| chat_entry_key(e) == format!("agy:{agy_uuid}")));

    let mut store = HistoryStore::new(paths.clone(), |_| {});
    let mut thread = make_thread("duo-agy-1", "Duo AGY", "msg");
    thread.agy_session_id = Some(agy_uuid.into());
    store.save_thread(thread).unwrap();
    store.flush().await.unwrap();

    store
        .delete_chat("duo:duo-agy-1".into(), Some("duo-agy-1".into()), None, None)
        .unwrap();
    store.flush().await.unwrap();

    let after = list_all_chats_with_sources(&paths, Some(script_str), None, false).await;
    assert!(after.items.is_empty());
    assert_eq!(fs::read(&script_path).unwrap(), script_bytes.as_bytes());

    store.shutdown().await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn restart_after_deleting_linked_chats_keeps_them_hidden() {
    use std::os::unix::fs::PermissionsExt;

    let root = make_temp_root("duo-restart-hidden");
    let paths = StorePaths::in_dir(&root.0);
    let codex_index = root.0.join("session_index.jsonl");
    fs::write(
        &codex_index,
        br#"{"id":"codex-restart","thread_name":"Codex Restart","updated_at":"2026-12-20T12:00:00Z"}"#,
    )
    .unwrap();

    let agy_uuid = "22222222-2222-4222-8222-222222222222";
    let script_path = root.0.join("fake-agy.sh");
    fs::write(
        &script_path,
        format!(
            "#!/bin/sh\nprintf '%s\\n' 'ID                                    SIZE    UPDATED           STATUS  TITLE'\nprintf '%s\\n' '{agy_uuid}  1.0 MB  2026-12-20 12:00  active  AGY Linked'\n"
        ),
    )
    .unwrap();
    fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755)).unwrap();
    let script_str = script_path.to_str().unwrap();

    let mut store = HistoryStore::new(paths.clone(), |_| {});
    let mut t_codex = make_thread("duo-c", "Duo C", "msg");
    t_codex.codex_session_id = Some("codex-restart".into());
    let mut t_agy = make_thread("duo-a", "Duo A", "msg");
    t_agy.agy_session_id = Some(agy_uuid.into());
    store.save_thread(t_codex).unwrap();
    store.save_thread(t_agy).unwrap();
    store.flush().await.unwrap();

    store
        .delete_chat("duo:duo-c".into(), Some("duo-c".into()), None, None)
        .unwrap();
    store
        .delete_chat("duo:duo-a".into(), Some("duo-a".into()), None, None)
        .unwrap();
    store.shutdown().await.unwrap();
    drop(store);

    let mut fresh = HistoryStore::new(paths.clone(), |_| {});
    let mut loaded =
        list_all_chats_with_sources(&paths, Some(script_str), Some(&codex_index), false).await;
    fresh.reconcile_chat_list(&mut loaded.items);
    assert!(loaded.items.is_empty());

    fresh.shutdown().await.unwrap();
}

#[tokio::test]
async fn deleting_one_of_two_duo_chats_sharing_external_session_keeps_second_and_hides_after_last_deleted(
) {
    let root = make_temp_root("duo-shared-external");
    let paths = StorePaths::in_dir(&root.0);
    let codex_index = root.0.join("session_index.jsonl");
    fs::write(
        &codex_index,
        br#"{"id":"shared-1","thread_name":"Shared Codex","updated_at":"2026-12-20T12:00:00Z"}"#,
    )
    .unwrap();

    let mut store = HistoryStore::new(paths.clone(), |_| {});
    let mut t1 = make_thread("t1", "Duo 1", "msg1");
    t1.codex_session_id = Some("shared-1".into());
    let mut t2 = make_thread("t2", "Duo 2", "msg2");
    t2.codex_session_id = Some("shared-1".into());
    store.save_thread(t1).unwrap();
    store.save_thread(t2).unwrap();
    store.flush().await.unwrap();

    store
        .delete_chat("duo:t1".into(), Some("t1".into()), None, None)
        .unwrap();
    store.flush().await.unwrap();

    let mid = list_all_chats_with_sources(&paths, None, Some(&codex_index), false).await;
    assert_eq!(mid.items.len(), 1);
    assert_eq!(chat_entry_key(&mid.items[0]), "duo:t2");
    let meta_mid = load_chat_meta_from(&paths.meta_path).unwrap();
    assert!(!meta_mid.hidden.contains("codex:shared-1"));

    store
        .delete_chat("duo:t2".into(), Some("t2".into()), None, None)
        .unwrap();
    store.flush().await.unwrap();

    let meta_after = load_chat_meta_from(&paths.meta_path).unwrap();
    assert!(meta_after.hidden.contains("codex:shared-1"));
    store.shutdown().await.unwrap();
    drop(store);

    let mut fresh = HistoryStore::new(paths.clone(), |_| {});
    let after_restart = list_all_chats_with_sources(&paths, None, Some(&codex_index), false).await;
    assert!(after_restart.items.is_empty());
    fresh.shutdown().await.unwrap();
}

#[tokio::test]
async fn intermediate_flush_handle_reports_error_without_hiding_it_from_shutdown() {
    let root = make_temp_root("duo-flush-handle-err");
    let paths = StorePaths::in_dir(&root.0);
    fs::write(&paths.threads_dir, b"not-a-dir").unwrap();

    let mut store = HistoryStore::new(paths, |_| {});
    let handle = store.flush_handle();
    store
        .save_thread(make_thread("t1", "Blocked", "msg"))
        .unwrap();

    assert!(handle.flush().await.is_err());
    assert!(handle.flush().await.is_ok());

    let shut_errs = store
        .shutdown()
        .await
        .expect_err("shutdown must still see intermediate flush error");
    assert!(shut_errs
        .iter()
        .any(|e| e.contains("Ошибка сохранения чата")));
}

#[tokio::test]
async fn flush_handle_reports_error_when_worker_dead_and_dropped_reply_preserves_errors() {
    let root = make_temp_root("duo-flush-dropped-reply");
    let paths = StorePaths::in_dir(&root.0);
    fs::write(&paths.threads_dir, b"not-a-dir").unwrap();

    let mut store = HistoryStore::new(paths.clone(), |_| {});
    let handle = store.flush_handle();
    store
        .save_thread(make_thread("t1", "Blocked", "msg"))
        .unwrap();

    let (reply_tx, reply_rx) = oneshot::channel();
    drop(reply_rx);
    store
        .tx
        .as_ref()
        .unwrap()
        .send(Envelope {
            seq: 0,
            cmd: HistoryCommand::Flush {
                reply: reply_tx,
                mode: FlushMode::Barrier,
            },
        })
        .unwrap();

    // Channel FIFO guarantees the dropped-reply Barrier executes before this Barrier flush.
    assert!(handle.flush().await.is_err());
    let _ = store.shutdown().await;

    let mut dead_store = HistoryStore::new(paths, |_| {});
    let dead_handle = dead_store.flush_handle();
    dead_store.abort_worker_for_test().await;
    assert!(dead_handle.flush().await.is_err());
    let _ = dead_store.shutdown().await;
}

#[tokio::test]
async fn worker_abort_with_inflight_blocking_write_preserves_latest_version_on_recovery() {
    let root = make_temp_root("duo-abort-inflight");
    let paths = StorePaths::in_dir(&root.0);

    let (entered_tx, entered_rx) = std_mpsc::channel::<()>();
    let (release_tx, release_rx) = std_mpsc::channel::<()>();
    let (recover_entered_tx, recover_entered_rx) = std_mpsc::channel::<()>();
    let pause_first_save = Arc::new(AtomicBool::new(true));
    let entered_tx_h = Arc::new(Mutex::new(Some(entered_tx)));
    let release_rx_h = Arc::new(Mutex::new(Some(release_rx)));
    let recover_tx_h = Arc::new(Mutex::new(Some(recover_entered_tx)));

    let hook = Arc::new(move |label: &str| {
        if label == "save:race" && pause_first_save.swap(false, Ordering::SeqCst) {
            if let Some(tx) = entered_tx_h.lock().unwrap().take() {
                let _ = tx.send(());
            }
            if let Some(rx) = release_rx_h.lock().unwrap().take() {
                let _ = rx.recv();
            }
        } else if label == "recover:before_lock" {
            if let Some(tx) = recover_tx_h.lock().unwrap().take() {
                let _ = tx.send(());
            }
        }
    });

    let mut store = HistoryStore::new_with_hook(paths.clone(), Some(hook), |_| {});
    store
        .save_thread(make_thread("race", "Race", "v1"))
        .unwrap();
    wait_rx(entered_rx).await;

    store
        .save_thread(make_thread("race", "Race", "v2"))
        .unwrap();
    store.abort_worker_for_test().await;

    let shut_task = tokio::spawn(async move {
        let res = store.shutdown().await;
        (store, res)
    });
    wait_rx(recover_entered_rx).await;
    let _ = release_tx.send(());

    let (_store, res) = tokio::time::timeout(Duration::from_secs(5), shut_task)
        .await
        .unwrap()
        .unwrap();
    assert!(res.is_err());

    let on_disk = load_duo_thread_from(&paths.threads_dir, "race").unwrap();
    assert_eq!(on_disk.messages.len(), 1);
    assert_eq!(on_disk.messages[0].content, "v2");
}

#[tokio::test]
async fn worker_abort_with_delayed_blocking_write_before_lock_cannot_overwrite_recovery() {
    let root = make_temp_root("duo-abort-before-lock");
    let paths = StorePaths::in_dir(&root.0);

    let (before_lock_tx, before_lock_rx) = std_mpsc::channel::<()>();
    let (release_tx, release_rx) = std_mpsc::channel::<()>();
    let (skipped_tx, skipped_rx) = std_mpsc::channel::<()>();
    let pause_first = Arc::new(AtomicBool::new(true));
    let before_lock_tx_h = Arc::new(Mutex::new(Some(before_lock_tx)));
    let release_rx_h = Arc::new(Mutex::new(Some(release_rx)));
    let skipped_tx_h = Arc::new(Mutex::new(Some(skipped_tx)));

    let hook = Arc::new(move |label: &str| {
        if label == "before_lock:save:race" && pause_first.swap(false, Ordering::SeqCst) {
            if let Some(tx) = before_lock_tx_h.lock().unwrap().take() {
                let _ = tx.send(());
            }
            if let Some(rx) = release_rx_h.lock().unwrap().take() {
                let _ = rx.recv();
            }
        } else if label == "skipped_stale:save:race" {
            if let Some(tx) = skipped_tx_h.lock().unwrap().take() {
                let _ = tx.send(());
            }
        }
    });

    let mut store = HistoryStore::new_with_hook(paths.clone(), Some(hook), |_| {});
    store
        .save_thread(make_thread("race", "Race", "v1"))
        .unwrap();
    wait_rx(before_lock_rx).await;

    store
        .save_thread(make_thread("race", "Race", "v2"))
        .unwrap();
    store.abort_worker_for_test().await;

    let res = store.shutdown().await;
    assert!(res.is_err());

    let on_disk = load_duo_thread_from(&paths.threads_dir, "race").unwrap();
    assert_eq!(on_disk.messages[0].content, "v2");

    let _ = release_tx.send(());
    wait_rx(skipped_rx).await;

    let after_stale = load_duo_thread_from(&paths.threads_dir, "race").unwrap();
    assert_eq!(after_stale.messages[0].content, "v2");
}

#[test]
fn delete_thread_propagates_non_notfound_io_errors() {
    let root = make_temp_root("duo-delete-missing");
    let threads_dir = root.0.join("threads");
    fs::create_dir_all(&threads_dir).unwrap();
    assert!(delete_duo_thread_in(&threads_dir, "missing").is_ok());

    let root_file = make_temp_root("duo-delete-file-parent");
    let file_threads_dir = root_file.0.join("threads");
    fs::write(&file_threads_dir, b"not-a-dir").unwrap();
    assert!(delete_duo_thread_in(&file_threads_dir, "any").is_err());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let root_perm = make_temp_root("duo-delete-perm");
        let perm_dir = root_perm.0.join("threads");
        fs::create_dir_all(&perm_dir).unwrap();
        fs::write(perm_dir.join("t.json"), b"{}").unwrap();

        let _perm_guard = PermissionGuard::new(perm_dir.clone(), 0o755);
        fs::set_permissions(&perm_dir, fs::Permissions::from_mode(0o555)).unwrap();

        let del_err = delete_duo_thread_in(&perm_dir, "t").unwrap_err();
        assert_eq!(del_err.kind(), ErrorKind::PermissionDenied);

        let mut empty = DuoThread::new("/tmp/ws".into());
        empty.id = "t".into();
        assert!(is_empty_thread(&empty));
        let save_err = save_thread_to_dir(&perm_dir, &empty).unwrap_err();
        assert_eq!(save_err.kind(), ErrorKind::PermissionDenied);
    }
}

#[tokio::test]
async fn coalesced_queue_collapses_rapid_saves_while_worker_is_blocked() {
    let root = make_temp_root("duo-coalesced-queue");
    let paths = StorePaths::in_dir(&root.0);
    let (entered_tx, entered_rx) = std_mpsc::channel::<()>();
    let (release_tx, release_rx) = std_mpsc::channel::<()>();
    let entered_tx_h = Arc::new(Mutex::new(Some(entered_tx)));
    let release_rx_h = Arc::new(Mutex::new(Some(release_rx)));
    let pause_first = Arc::new(AtomicBool::new(true));

    let hook = Arc::new(move |label: &str| {
        if label == "save:c1" && pause_first.swap(false, Ordering::SeqCst) {
            if let Some(tx) = entered_tx_h.lock().unwrap().take() {
                let _ = tx.send(());
            }
            if let Some(rx) = release_rx_h.lock().unwrap().take() {
                let _ = rx.recv();
            }
        }
    });

    let mut store = HistoryStore::new_with_hook(paths.clone(), Some(hook), |_| {});
    store
        .save_thread(make_thread("c1", "Coalesce", "v0"))
        .unwrap();
    wait_rx(entered_rx).await;

    for i in 1..=50 {
        store
            .save_thread(make_thread("c1", "Coalesce", &format!("v{i}")))
            .unwrap();
    }
    assert_eq!(
        store.pending_channel_len_for_test(),
        1,
        "expected 50 rapid saves to coalesce into 1 queued command"
    );

    let _ = release_tx.send(());
    store.flush().await.unwrap();
    let on_disk = load_duo_thread_from(&paths.threads_dir, "c1").unwrap();
    assert_eq!(on_disk.messages[0].content, "v50");
}

#[tokio::test]
async fn deleting_duo_chat_removes_unreferenced_managed_attachment_only() {
    let root = make_temp_root("duo-attach-gc");
    let paths = StorePaths::in_dir(&root.0);
    fs::create_dir_all(&paths.attachments_dir).unwrap();
    let ext_dir = root.0.join("external");
    fs::create_dir_all(&ext_dir).unwrap();

    let img_a = paths.attachments_dir.join("img_a.png");
    let img_shared = paths.attachments_dir.join("img_shared.png");
    let user_png = ext_dir.join("user.png");
    fs::write(&img_a, b"\x89PNG\r\n\x1a\na").unwrap();
    fs::write(&img_shared, b"\x89PNG\r\n\x1a\nshared").unwrap();
    fs::write(&user_png, b"\x89PNG\r\n\x1a\nuser").unwrap();

    let mut thread_a = make_thread("thread-a", "Chat A", "msg a");
    thread_a.messages[0].images = vec![
        img_a.to_string_lossy().to_string(),
        img_shared.to_string_lossy().to_string(),
        user_png.to_string_lossy().to_string(),
    ];
    let mut thread_b = make_thread("thread-b", "Chat B", "msg b");
    thread_b.messages[0].images = vec![img_shared.to_string_lossy().to_string()];

    let mut store = HistoryStore::new(paths.clone(), |_| {});
    store.save_thread(thread_a).unwrap();
    store.save_thread(thread_b).unwrap();
    store
        .set_pinned("duo:thread-b".into(), Some("thread-b".into()), true)
        .unwrap();
    store
        .save_input_history(vec!["prompt1".into()], vec!["echo hi".into()])
        .unwrap();
    store.flush().await.unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for file_path in [
            paths.threads_dir.join("thread-a.json"),
            paths.threads_dir.join("thread-b.json"),
            paths.meta_path.clone(),
            paths.history_path.clone(),
        ] {
            let mode = fs::metadata(&file_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "expected 0o600 for {}", file_path.display());
        }
    }

    store
        .delete_chat("duo:thread-a".into(), Some("thread-a".into()), None, None)
        .unwrap();
    store.flush().await.unwrap();

    assert!(!img_a.exists(), "unreferenced img_a.png should be deleted");
    assert!(img_shared.exists(), "shared img_shared.png must remain");
    assert!(user_png.exists(), "external user.png must remain");

    store
        .delete_chat("duo:thread-b".into(), Some("thread-b".into()), None, None)
        .unwrap();
    store.flush().await.unwrap();

    assert!(
        !img_shared.exists(),
        "img_shared.png should be deleted once no threads reference it"
    );
    assert!(user_png.exists(), "external user.png must remain");

    store.shutdown().await.unwrap();
}
