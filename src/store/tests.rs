use crate::store::export::export_thread_to_markdown;
use crate::store::history::{load_input_history_from, save_input_history_to};
use crate::store::merge::merge_native_messages;
use crate::store::metadata::{load_chat_meta_from, save_chat_meta_to, ChatMetaStore};
use crate::store::models::{
    is_agy_orchestrator_model, parse_agy_models_output, resolve_agy_orchestrator_acp_id,
    AGY_ORCHESTRATOR_MODEL_ID,
};
use crate::store::native::{
    clean_user_request_tags, parse_agy_conversations_table, parse_agy_transcript_jsonl,
    parse_codex_rollout_messages,
};
use crate::store::threads::{fork_thread, is_empty_thread};
use crate::store::workspaces::{
    format_rfc3339_local, normalize_workspace_path, parse_agy_metadata_workspaces,
    parse_codex_session_meta_cwd,
};
use crate::types::{AgentKind, ChatMessage, DuoThread, MessageRole};
use chrono::{DateTime, Local, Utc};
use std::fs;

#[test]
fn test_clean_user_request_tags() {
    let raw =
        "<USER_REQUEST>\nПривет мир\n</USER_REQUEST>\n<ADDITIONAL_METADATA>x</ADDITIONAL_METADATA>";
    assert_eq!(clean_user_request_tags(raw), "Привет мир");
}

#[test]
fn test_parse_agy_conversations_table() {
    let sample = "ID  SIZE  MODIFIED  STATUS  TITLE\nabc3960e-dc28-4767-8b78-031a136e14f4  4.6 MB   2026-12-04 13:58  active  AI Terminal Client Recommendations\n";
    let rows = parse_agy_conversations_table(sample);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].title, "AI Terminal Client Recommendations");
}

#[test]
fn test_format_rfc3339_local() {
    let raw = "2026-12-04T10:02:44Z";
    let (ts, formatted) = format_rfc3339_local(raw);
    let expected = DateTime::parse_from_rfc3339(raw)
        .unwrap()
        .with_timezone(&Local)
        .format("%Y-%m-%d %H:%M")
        .to_string();
    assert_eq!(ts, DateTime::parse_from_rfc3339(raw).unwrap().timestamp());
    assert_eq!(formatted, expected);
}

#[test]
fn test_normalize_workspace_path_percent_decode() {
    assert_eq!(
        normalize_workspace_path("file:///home/user/My%20project/"),
        "/home/user/My project"
    );
    assert_eq!(normalize_workspace_path("/"), "/");
}

#[test]
fn test_parse_agy_metadata_workspaces() {
    let sample = r#"{"conversations":{"c1":{"summary":{"WorkspaceURIs":["file:///home/user/My%20project"]}}}}"#;
    let map = parse_agy_metadata_workspaces(sample);
    assert_eq!(
        map.get("c1").cloned(),
        Some(vec!["/home/user/My project".to_string()])
    );
}

#[test]
fn test_parse_codex_session_meta_cwd() {
    let sample = r#"{"timestamp":"2026-12-04T10:39:16Z","type":"session_meta","payload":{"id":"s-1","cwd":"/home/user/projects/demo-app/"}}"#;
    let parsed = parse_codex_session_meta_cwd(sample);
    assert_eq!(
        parsed,
        Some((
            "s-1".to_string(),
            "/home/user/projects/demo-app".to_string()
        ))
    );
}

#[test]
fn test_parse_codex_rollout_response_items() {
    let sample = concat!(
        r#"{"timestamp":"2026-12-04T10:00:00Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>\n<cwd>/home/user</cwd>\n</environment_context>"}]}}"#,
        "\n",
        r#"{"timestamp":"2026-12-04T10:00:01Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Привет"}]}}"#,
        "\n",
        r#"{"timestamp":"2026-12-04T10:00:02Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Привет! Чем помочь?"}]}}"#
    );
    let msgs = parse_codex_rollout_messages(sample);
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0].role, MessageRole::User);
    assert_eq!(msgs[0].content, "Привет");
    assert_eq!(msgs[1].role, MessageRole::Assistant(AgentKind::Gpt));
    assert_eq!(msgs[1].content, "Привет! Чем помочь?");
}

#[test]
fn test_parse_agy_models_grouped_by_effort() {
    let sample = concat!(
            "\r⠋ Fetching available models...\rgemini-4-hydrogen-high         Gemini 4 Hydrogen (High)\n",
            "gemini-4-hydrogen-medium\tGemini 4 Hydrogen (Medium)\n",
            "gemini-4-hydrogen-xhigh        Gemini 4 Hydrogen (XHigh)\n",
            "gemini-pro-orchestrator-neon   Orchestrator (Neon)\n",
            "gemini-pro-orchestrator        Orchestrator (Carbon)\n",
            "gemini-pro-orchestrator-argon  Orchestrator (Argon)\n"
        );
    let models = parse_agy_models_output(sample);
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].id, "gemini-4-hydrogen");
    assert_eq!(models[0].display_name, "Gemini 4 Hydrogen");
    assert_eq!(
        models[0].efforts,
        vec![
            "medium".to_string(),
            "high".to_string(),
            "xhigh".to_string()
        ]
    );
    assert_eq!(models[0].default_effort, "high");
    assert_eq!(models[1].id, AGY_ORCHESTRATOR_MODEL_ID);
    assert_eq!(models[1].display_name, "Orchestrator");
    assert!(models[1].efforts.is_empty());
    assert!(is_agy_orchestrator_model("gemini-pro-orchestrator"));
    assert!(is_agy_orchestrator_model("gemini-pro-orchestrator-neon"));
    assert!(is_agy_orchestrator_model("orchestrator"));
    assert_eq!(
        resolve_agy_orchestrator_acp_id("gemini-4-carbon"),
        "gemini-pro-orchestrator"
    );
    assert_eq!(
        resolve_agy_orchestrator_acp_id("gemini-4-neon"),
        "gemini-pro-orchestrator-neon"
    );
}

fn mk_msg(role: MessageRole, content: &str, ts_secs: i64) -> ChatMessage {
    let mut m = ChatMessage::basic(role, content.to_string());
    m.timestamp = DateTime::<Utc>::from_timestamp(ts_secs, 0).unwrap();
    m
}

#[test]
fn test_merge_native_messages_replaces_stale_single_agent_and_clears_truncated() {
    let mut t = DuoThread::new("/tmp".to_string());
    t.agy_session_id = Some("agy-1".to_string());
    let mut old_reply = mk_msg(
        MessageRole::Assistant(AgentKind::Gemini),
        "Начало ответа... <truncated 500 bytes>",
        100,
    );
    old_reply.tokens_per_sec = Some(42.5);
    old_reply.response_secs = Some(2.0);
    t.messages = vec![mk_msg(MessageRole::User, "Вопрос", 90), old_reply];
    t.updated_at = DateTime::<Utc>::from_timestamp(100, 0).unwrap();

    let native = vec![
        mk_msg(MessageRole::User, "Вопрос", 90),
        mk_msg(
            MessageRole::Assistant(AgentKind::Gemini),
            "Начало ответа... и полный финал.",
            100,
        ),
        mk_msg(MessageRole::User, "Ещё вопрос", 200),
        mk_msg(
            MessageRole::Assistant(AgentKind::Gemini),
            "Новый ответ",
            210,
        ),
    ];

    assert!(merge_native_messages(
        &mut t,
        AgentKind::Gemini,
        native,
        DateTime::<Utc>::from_timestamp(220, 0)
    ));
    assert_eq!(t.messages.len(), 4);
    assert_eq!(t.messages[1].content, "Начало ответа... и полный финал.");
    assert_eq!(t.messages[1].tokens_per_sec, Some(42.5));
    assert_eq!(t.messages[3].content, "Новый ответ");
    assert_eq!(t.last_synced_agy_idx, 4);
    assert_eq!(t.updated_at.timestamp(), 220);
}

#[test]
fn test_merge_native_messages_appends_tail_in_mix_thread_without_losing_other_agent() {
    let mut t = DuoThread::new("/tmp".to_string());
    t.agy_session_id = Some("agy-1".to_string());
    t.codex_session_id = Some("codex-1".to_string());
    t.messages = vec![
        mk_msg(MessageRole::User, "Запрос в AGY", 100),
        mk_msg(MessageRole::Assistant(AgentKind::Gemini), "Ответ AGY", 110),
        mk_msg(MessageRole::User, "Запрос в Codex", 200),
        mk_msg(MessageRole::Assistant(AgentKind::Gpt), "Ответ Codex 1", 210),
    ];
    t.updated_at = DateTime::<Utc>::from_timestamp(210, 0).unwrap();

    let native_codex = vec![
        mk_msg(MessageRole::User, "Запрос в Codex", 200),
        mk_msg(MessageRole::Assistant(AgentKind::Gpt), "Ответ Codex 1", 210),
        mk_msg(MessageRole::User, "Продолжение в Codex CLI", 300),
        mk_msg(MessageRole::Assistant(AgentKind::Gpt), "Ответ Codex 2", 310),
    ];

    assert!(merge_native_messages(
        &mut t,
        AgentKind::Gpt,
        native_codex,
        None
    ));
    assert_eq!(t.messages.len(), 6);
    assert_eq!(t.messages[1].content, "Ответ AGY");
    assert_eq!(t.messages[4].content, "Продолжение в Codex CLI");
    assert_eq!(t.messages[5].content, "Ответ Codex 2");
    assert_eq!(t.last_synced_codex_idx, 6);
    assert_eq!(t.updated_at.timestamp(), 310);
}

#[test]
fn test_empty_thread_detection() {
    let mut t = DuoThread::new("/tmp".to_string());
    assert!(is_empty_thread(&t));

    t.agy_session_id = Some("agy-1".to_string());
    assert!(!is_empty_thread(&t));

    t.agy_session_id = None;
    t.messages.push(mk_msg(MessageRole::User, "hi", 10));
    assert!(!is_empty_thread(&t));
}

#[test]
fn test_input_history_roundtrip() {
    let tmp = std::env::temp_dir().join(format!("duo_hist_test_{}.json", uuid::Uuid::new_v4()));
    let _ = fs::remove_file(&tmp);

    let prompts: Vec<String> = (0..210).map(|i| format!("prompt-{i}")).collect();
    let bash = vec!["ls -la".to_string(), "git status".to_string()];
    save_input_history_to(&tmp, &prompts, &bash).expect("save history");

    let loaded = load_input_history_from(&tmp);
    assert_eq!(loaded.prompt.len(), 200);
    assert_eq!(loaded.prompt.first().map(String::as_str), Some("prompt-10"));
    assert_eq!(loaded.prompt.last().map(String::as_str), Some("prompt-209"));
    assert_eq!(loaded.bash, bash);

    let _ = fs::remove_file(&tmp);
}

#[test]
fn test_chat_meta_export_and_fork() {
    let meta_path =
        std::env::temp_dir().join(format!("duo_meta_test_{}.json", uuid::Uuid::new_v4()));
    let _ = fs::remove_file(&meta_path);

    let mut meta = ChatMetaStore::default();
    meta.pinned.insert("duo:1".to_string());
    meta.custom_titles
        .insert("duo:1".to_string(), "Переименованный чат".to_string());
    save_chat_meta_to(&meta_path, &meta).unwrap();
    let loaded = load_chat_meta_from(&meta_path);
    assert!(loaded.pinned.contains("duo:1"));
    assert_eq!(
        loaded.custom_titles.get("duo:1").map(String::as_str),
        Some("Переименованный чат")
    );
    let _ = fs::remove_file(&meta_path);

    let mut th = DuoThread::new("/tmp".into());
    th.title = "Исходный".into();
    th.agy_session_id = Some("agy-parent".into());
    th.messages
        .push(ChatMessage::basic(MessageRole::User, "Привет"));
    th.messages.push(ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gemini),
        "Ответ",
    ));

    let md = export_thread_to_markdown(&th);
    assert!(md.contains("# Исходный"));
    assert!(md.contains("## Вы"));
    assert!(md.contains("Ответ"));

    let forked = fork_thread(&th, None);
    assert_ne!(forked.id, th.id);
    assert_eq!(forked.title, "Исходный (fork)");
    assert!(forked.agy_session_id.is_none());
    assert_eq!(forked.messages.len(), 2);
    assert_eq!(forked.last_synced_agy_idx, 0);
}

#[test]
fn agy_transcript_skips_broken_lines_and_preserves_roles() {
    let messages = parse_agy_transcript_jsonl(
        r#"{"type":"USER_INPUT","content":"<USER_REQUEST>вопрос🙂</USER_REQUEST>","created_at":"2020-01-01T00:00:00Z"}
broken
{"type":"PLANNER_RESPONSE","response":"答案"}"#,
    );
    assert_eq!(messages.len(), 2);
    assert!(matches!(messages[0].role, MessageRole::User));
    assert_eq!(messages[0].timestamp.timestamp(), 1577836800);
    assert_eq!(messages[0].content, "вопрос🙂");
    assert!(matches!(
        messages[1].role,
        MessageRole::Assistant(AgentKind::Gemini)
    ));
    assert_eq!(messages[1].content, "答案");
}

#[test]
fn save_thread_to_dir_concurrent_writes_leave_valid_json_and_no_tmp_files() {
    let dir = std::env::temp_dir().join(format!("duo-save-race-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let thread_id = format!("thread-{}", uuid::Uuid::new_v4());

    let mut handles = Vec::new();
    for i in 0..8 {
        let dir_c = dir.clone();
        let tid = thread_id.clone();
        handles.push(std::thread::spawn(move || {
            let mut t = DuoThread::new("/tmp".into());
            t.id = tid;
            t.title = format!("Save {i}");
            t.messages
                .push(ChatMessage::basic(MessageRole::User, format!("msg {i}")));
            for _ in 0..5 {
                crate::store::threads::save_thread_to_dir(&dir_c, &t).unwrap();
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }

    let final_path = dir.join(format!("{thread_id}.json"));
    let raw = std::fs::read_to_string(&final_path).unwrap();
    let parsed: DuoThread = serde_json::from_str(&raw).unwrap();
    assert_eq!(parsed.id, thread_id);
    assert_eq!(parsed.messages.len(), 1);

    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "leftover tmp files: {leftovers:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn corrupt_history_and_meta_json_return_defaults() {
    let dir = std::env::temp_dir().join(format!("duo-corrupt-json-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let hist_path = dir.join("history.json");
    let meta_path = dir.join("chat_meta.json");
    fs::write(&hist_path, "{broken json").unwrap();
    fs::write(&meta_path, "not-an-object").unwrap();

    let hist = load_input_history_from(&hist_path);
    assert!(hist.prompt.is_empty());
    assert!(hist.bash.is_empty());

    let meta = load_chat_meta_from(&meta_path);
    assert!(meta.pinned.is_empty());
    assert!(meta.custom_titles.is_empty());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn corrupt_codex_rollout_jsonl_skips_bad_lines() {
    let sample = concat!(
        "{not valid json}\n",
        r#"{"timestamp":"2026-12-04T10:00:00Z","type":"response_item","payload":{"role":"user"}}"#,
        "\n",
        r#"{"timestamp":"2026-12-04T10:00:01Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"valid"}]}}"#,
        "\n",
        r#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"reply"}]}}"#,
    );
    let msgs = parse_codex_rollout_messages(sample);
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0].role, MessageRole::User);
    assert_eq!(msgs[0].content, "valid");
    assert_eq!(msgs[1].role, MessageRole::Assistant(AgentKind::Gpt));
    assert_eq!(msgs[1].content, "reply");
}
