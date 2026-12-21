use crate::app::state::{ActivePermissionOverlay, App, AppEvent};
use crate::app::tests::fixtures::{make_test_app, make_test_app_with_history};
use crate::backend::build_prompt_with_handoff_opts;
use crate::config::{AppConfig, DisplayMode};
use crate::format::format_duration_secs;
use crate::orchestrator::OrchEvent;
use crate::store::{load_duo_thread_from, save_thread_to_dir, HistoryStore, StorePaths};
use crate::types::{
    AgentKind, BackendEvent, ChatMessage, ChatMode, DuoThread, MessageRole, ModelOption,
    PermissionOption, PermissionRequest, ToolCallUpdate, ToolCategory, ToolStatus,
};
use crate::ui::{Confirmation, Destructive};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
use ratatui::backend::TestBackend;
use ratatui::Terminal;
use std::time::{Duration, Instant};

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent {
        code,
        modifiers,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    }
}

fn tool_upd(
    call_id: &str,
    category: ToolCategory,
    status: ToolStatus,
    summary: &str,
) -> ToolCallUpdate {
    ToolCallUpdate {
        call_id: call_id.to_string(),
        category,
        status,
        summary: summary.to_string(),
        target: None,
        diff: None,
        tool_name: None,
        command: None,
        files: Vec::new(),
        output: None,
        error: None,
    }
}

fn send_backend(app: &mut App, agent: AgentKind, bev: BackendEvent) {
    let tid = app.agent.active_turn_id;
    app.handle_app_event(AppEvent::SingleBackend(tid, agent, bev));
}

fn send_orch(app: &mut App, oev: OrchEvent) {
    let tid = app.agent.active_turn_id;
    app.handle_app_event(AppEvent::Orch(tid, oev));
}

fn render_frame(app: &mut App, width: u16, height: u16) -> Terminal<TestBackend> {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("create test terminal");
    app.draw_test_frame(&mut terminal).expect("draw test frame");
    terminal
}

fn buffer_lines(terminal: &Terminal<TestBackend>) -> Vec<String> {
    let buf = terminal.backend().buffer();
    let area = buf.area;
    let mut out = Vec::with_capacity(area.height as usize);
    for y in 0..area.height {
        let mut line = String::new();
        for x in 0..area.width {
            if let Some(cell) = buf.cell((x, y)) {
                line.push_str(cell.symbol());
            }
        }
        out.push(line.trim_end().to_string());
    }
    out
}

fn roles(app: &App) -> Vec<&'static str> {
    app.thread
        .messages
        .iter()
        .map(|m| match &m.role {
            MessageRole::User => "User",
            MessageRole::Assistant(_) => "Assistant",
            MessageRole::Tool(_) => "Tool",
            MessageRole::OrchStep { .. } => "OrchStep",
            MessageRole::Bash { .. } => "Bash",
            MessageRole::System => "System",
        })
        .collect()
}

fn make_temp_dir(label: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("duo-timeline-{label}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn text_tools_text_preserves_chronology() {
    let mut app = make_test_app();
    app.thread
        .messages
        .push(ChatMessage::basic(MessageRole::User, "Запрос"));
    app.begin_agent_turn(AgentKind::Gemini, "gemini-2.5-pro".to_string());

    send_backend(
        &mut app,
        AgentKind::Gemini,
        BackendEvent::TextDelta("Первый текст".to_string()),
    );
    send_backend(
        &mut app,
        AgentKind::Gemini,
        BackendEvent::ToolUpdate(tool_upd(
            "c1",
            ToolCategory::Explore,
            ToolStatus::Success,
            "read a.rs",
        )),
    );
    send_backend(
        &mut app,
        AgentKind::Gemini,
        BackendEvent::ToolUpdate(tool_upd(
            "c2",
            ToolCategory::Edit,
            ToolStatus::Success,
            "edit a.rs",
        )),
    );
    send_backend(
        &mut app,
        AgentKind::Gemini,
        BackendEvent::TextDelta("Второй текст".to_string()),
    );
    send_backend(
        &mut app,
        AgentKind::Gemini,
        BackendEvent::Done {
            final_text: "Первый текстВторой текст".to_string(),
        },
    );

    assert_eq!(
        roles(&app),
        vec!["User", "Assistant", "Tool", "Tool", "Assistant"]
    );
    assert_eq!(app.thread.messages[1].content, "Первый текст");
    assert_eq!(app.thread.messages[4].content, "Второй текст");
}

#[test]
fn multiple_sequential_tool_groups() {
    let mut app = make_test_app();
    app.thread
        .messages
        .push(ChatMessage::basic(MessageRole::User, "Задача"));
    app.begin_agent_turn(AgentKind::Gpt, "gpt-5".to_string());

    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::TextDelta("Текст1".into()),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::ToolUpdate(tool_upd(
            "g1_a",
            ToolCategory::Explore,
            ToolStatus::Success,
            "read 1",
        )),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::ToolUpdate(tool_upd(
            "g1_b",
            ToolCategory::Explore,
            ToolStatus::Success,
            "read 2",
        )),
    );

    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::TextDelta("Текст2".into()),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::ToolUpdate(tool_upd(
            "g2_a",
            ToolCategory::Edit,
            ToolStatus::Success,
            "edit 1",
        )),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::ToolUpdate(tool_upd(
            "g2_b",
            ToolCategory::Edit,
            ToolStatus::Success,
            "edit 2",
        )),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::ToolUpdate(tool_upd(
            "g2_c",
            ToolCategory::Command,
            ToolStatus::Success,
            "test",
        )),
    );

    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::TextDelta("Текст3".into()),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::ToolUpdate(tool_upd(
            "g3_a",
            ToolCategory::Other,
            ToolStatus::Success,
            "check",
        )),
    );

    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::TextDelta("Финал".into()),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::Done {
            final_text: "Текст1Текст2Текст3Финал".into(),
        },
    );

    assert_eq!(
        roles(&app),
        vec![
            "User",
            "Assistant",
            "Tool",
            "Tool",
            "Assistant",
            "Tool",
            "Tool",
            "Tool",
            "Assistant",
            "Tool",
            "Assistant",
        ]
    );
    assert_eq!(app.tool_group_ids_in_order().len(), 3);

    let _term = render_frame(&mut app, 100, 40);
    assert_eq!(app.viewport.all_tool_group_lines.len(), 3);
}

#[test]
fn tools_before_first_text() {
    let mut app = make_test_app();
    app.thread
        .messages
        .push(ChatMessage::basic(MessageRole::User, "Проверь"));
    app.begin_agent_turn(AgentKind::Gpt, "gpt-5".to_string());

    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::ToolUpdate(tool_upd(
            "t1",
            ToolCategory::Explore,
            ToolStatus::Success,
            "rg foo",
        )),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::ToolUpdate(tool_upd(
            "t2",
            ToolCategory::Command,
            ToolStatus::Success,
            "ls",
        )),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::TextDelta("Готово".into()),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::Done {
            final_text: "Готово".into(),
        },
    );

    assert_eq!(roles(&app), vec!["User", "Tool", "Tool", "Assistant"]);
}

#[test]
fn group_129_tool_calls_declension_and_collapsed() {
    let mut app = make_test_app();
    app.show_tool_details = false;
    app.thread
        .messages
        .push(ChatMessage::basic(MessageRole::User, "Массовая проверка"));
    app.begin_agent_turn(AgentKind::Gpt, "gpt-5".to_string());

    for i in 0..129usize {
        let cid = format!("call_{i}");
        send_backend(
            &mut app,
            AgentKind::Gpt,
            BackendEvent::ToolUpdate(tool_upd(
                &cid,
                ToolCategory::Explore,
                ToolStatus::Running,
                &format!("step {i}"),
            )),
        );
        // Repeated status update for the same call_id must mutate in place.
        send_backend(
            &mut app,
            AgentKind::Gpt,
            BackendEvent::ToolUpdate(tool_upd(
                &cid,
                ToolCategory::Explore,
                ToolStatus::Success,
                &format!("step {i} done"),
            )),
        );
    }

    // Empty / placeholder Thought events must not be added or counted.
    for (idx, empty_summary) in [
        "",
        "   ",
        "Thought",
        "мысль",
        "Thought for 0s",
        "Thought for 0с",
    ]
    .iter()
    .enumerate()
    {
        send_backend(
            &mut app,
            AgentKind::Gpt,
            BackendEvent::ToolUpdate(tool_upd(
                &format!("th_{idx}"),
                ToolCategory::Thought,
                ToolStatus::Success,
                empty_summary,
            )),
        );
    }

    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::Done {
            final_text: "Завершено".into(),
        },
    );

    let tool_count = app
        .thread
        .messages
        .iter()
        .filter(|m| matches!(m.role, MessageRole::Tool(_)))
        .count();
    assert_eq!(tool_count, 129);

    let term = render_frame(&mut app, 100, 30);
    let lines = buffer_lines(&term);
    let matched: Vec<&String> = lines
        .iter()
        .filter(|l| l.contains("129 вызовов инструментов"))
        .collect();
    assert_eq!(
        matched.len(),
        1,
        "expected exactly one collapsed tool group line with '129 вызовов инструментов', got: {lines:?}"
    );
}

#[test]
fn parallel_tool_execution_updates_in_place() {
    let mut app = make_test_app();
    app.thread
        .messages
        .push(ChatMessage::basic(MessageRole::User, "Параллельно"));
    app.begin_agent_turn(AgentKind::Gemini, "gemini-2.5-pro".to_string());

    for cid in ["c1", "c2", "c3"] {
        send_backend(
            &mut app,
            AgentKind::Gemini,
            BackendEvent::ToolUpdate(tool_upd(
                cid,
                ToolCategory::Command,
                ToolStatus::Running,
                &format!("run {cid}"),
            )),
        );
    }
    assert_eq!(app.thread.messages.len(), 4);

    for cid in ["c3", "c1", "c2"] {
        send_backend(
            &mut app,
            AgentKind::Gemini,
            BackendEvent::ToolUpdate(tool_upd(
                cid,
                ToolCategory::Command,
                ToolStatus::Success,
                &format!("done {cid}"),
            )),
        );
    }

    assert_eq!(app.thread.messages.len(), 4);
    let ids: Vec<Option<&str>> = app.thread.messages[1..]
        .iter()
        .map(|m| m.tool_call_id.as_deref())
        .collect();
    assert_eq!(ids, vec![Some("c1"), Some("c2"), Some("c3")]);
    for m in &app.thread.messages[1..] {
        assert_eq!(m.tool_status, Some(ToolStatus::Success));
    }
}

#[test]
fn late_update_to_earlier_tool_does_not_move_it() {
    let mut app = make_test_app();
    app.thread
        .messages
        .push(ChatMessage::basic(MessageRole::User, "Поздний апдейт"));
    app.begin_agent_turn(AgentKind::Gpt, "gpt-5".to_string());

    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::TextDelta("Text1".into()),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::ToolUpdate(tool_upd(
            "c1",
            ToolCategory::Explore,
            ToolStatus::Running,
            "c1 running",
        )),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::TextDelta("Text2".into()),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::ToolUpdate(tool_upd(
            "c2",
            ToolCategory::Explore,
            ToolStatus::Running,
            "c2 running",
        )),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::ToolUpdate(tool_upd(
            "c1",
            ToolCategory::Explore,
            ToolStatus::Success,
            "c1 finished",
        )),
    );

    assert_eq!(
        roles(&app),
        vec!["User", "Assistant", "Tool", "Assistant", "Tool"]
    );
    assert_eq!(app.thread.messages[2].tool_call_id.as_deref(), Some("c1"));
    assert_eq!(
        app.thread.messages[2].tool_status,
        Some(ToolStatus::Success)
    );
    assert!(app.thread.messages[2].content.contains("c1 finished"));
    assert_eq!(app.thread.messages[3].content, "Text2");
    assert_eq!(app.thread.messages[4].tool_call_id.as_deref(), Some("c2"));
    assert_eq!(
        app.thread.messages[4].tool_status,
        Some(ToolStatus::Running)
    );
}

#[test]
fn finish_without_final_text() {
    let mut app = make_test_app();
    app.thread
        .messages
        .push(ChatMessage::basic(MessageRole::User, "Только инструменты"));
    app.begin_agent_turn(AgentKind::Gpt, "gpt-5".to_string());

    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::ToolUpdate(tool_upd(
            "c1",
            ToolCategory::Edit,
            ToolStatus::Success,
            "write file",
        )),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::Done {
            final_text: String::new(),
        },
    );

    assert_eq!(roles(&app), vec!["User", "Tool"]);
    assert!(
        !app.thread
            .messages
            .iter()
            .any(|m| matches!(m.role, MessageRole::Assistant(_))),
        "no empty Assistant message should be created on empty Done"
    );

    // Note: CodexAppState is `pub(super)` in `crate::backend::codex` (`mod codex` is private),
    // so direct `CodexAppState::finish` verification lives in `crate::backend::codex::tests`.
}

#[test]
fn cancel_generation_marks_running_tools_cancelled() {
    let mut app = make_test_app();
    app.show_tool_details = false;
    app.thread
        .messages
        .push(ChatMessage::basic(MessageRole::User, "Прервать"));
    app.begin_agent_turn(AgentKind::Gemini, "gemini-2.5-pro".to_string());

    send_backend(
        &mut app,
        AgentKind::Gemini,
        BackendEvent::TextDelta("Частичный текст".into()),
    );
    send_backend(
        &mut app,
        AgentKind::Gemini,
        BackendEvent::ToolUpdate(tool_upd(
            "run_1",
            ToolCategory::Command,
            ToolStatus::Running,
            "cargo check",
        )),
    );
    send_backend(
        &mut app,
        AgentKind::Gemini,
        BackendEvent::ToolUpdate(tool_upd(
            "ok_1",
            ToolCategory::Explore,
            ToolStatus::Success,
            "read Cargo.toml",
        )),
    );

    app.cancel_active();

    assert_eq!(roles(&app), vec!["User", "Assistant", "Tool", "Tool"]);
    assert_eq!(app.thread.messages[1].content, "Частичный текст");
    assert_eq!(
        app.thread.messages[2].tool_status,
        Some(ToolStatus::Cancelled)
    );
    assert_eq!(
        app.thread.messages[3].tool_status,
        Some(ToolStatus::Success)
    );

    let term = render_frame(&mut app, 100, 30);
    let rendered = buffer_lines(&term).join("\n").to_lowercase();
    assert!(
        rendered.contains("отмен"),
        "collapsed tool group must display cancelled indicator, got:\n{rendered}"
    );
}

#[test]
fn history_restoration_preserves_timeline_and_native_sync() {
    let dir = make_temp_dir("history");
    let mut thread = DuoThread::new("/tmp/workspace".to_string());
    thread
        .messages
        .push(ChatMessage::basic(MessageRole::User, "Привет"));
    thread.messages.push(ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gpt),
        "Смотрю",
    ));

    let mut t1 = ChatMessage::basic(MessageRole::Tool(AgentKind::Gpt), "codex $ ls");
    t1.tool_call_id = Some("call_1".to_string());
    t1.tool_status = Some(ToolStatus::Success);
    t1.tool_category = Some(ToolCategory::Command);
    t1.tool_name = Some("shell".to_string());
    t1.tool_command = Some("ls -la".to_string());
    t1.tool_files = vec!["src/main.rs".to_string()];
    t1.tool_output = Some("Cargo.toml".to_string());
    thread.messages.push(t1);

    let mut t2 = ChatMessage::basic(MessageRole::Tool(AgentKind::Gpt), "codex: edit");
    t2.tool_call_id = Some("call_2".to_string());
    t2.tool_status = Some(ToolStatus::Error);
    t2.tool_category = Some(ToolCategory::Edit);
    t2.tool_error = Some("permission denied".to_string());
    thread.messages.push(t2);

    thread.messages.push(ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gpt),
        "Готово",
    ));

    save_thread_to_dir(&dir, &thread).expect("save thread to dir");
    let restored = load_duo_thread_from(&dir, &thread.id).expect("load thread from dir");

    assert_eq!(restored.messages.len(), 5);
    assert_eq!(restored.messages[2].tool_call_id.as_deref(), Some("call_1"));
    assert_eq!(restored.messages[2].tool_name.as_deref(), Some("shell"));
    assert_eq!(restored.messages[2].tool_command.as_deref(), Some("ls -la"));
    assert_eq!(restored.messages[2].tool_files, vec!["src/main.rs"]);
    assert_eq!(
        restored.messages[2].tool_output.as_deref(),
        Some("Cargo.toml")
    );
    assert_eq!(restored.messages[3].tool_status, Some(ToolStatus::Error));
    assert_eq!(
        restored.messages[3].tool_error.as_deref(),
        Some("permission denied")
    );

    let mut store = HistoryStore::new_sync(StorePaths::in_dir(&dir));
    store.save_thread(restored.clone()).expect("save via store");
    let (mut app, _rx) = make_test_app_with_history(store);
    app.thread.replace(restored);
    assert_eq!(
        roles(&app),
        vec!["User", "Assistant", "Tool", "Tool", "Assistant"]
    );
    let _term = render_frame(&mut app, 100, 30);
    assert_eq!(app.viewport.all_tool_group_lines.len(), 1);

    // Note: `merge_native_messages` and `parse_codex_rollout_messages` are crate-store-private
    // (`pub(super)` / `pub(in crate::store)`), so their direct unit coverage is in `crate::store::tests`.
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn done_does_not_duplicate_final_text() {
    let mut app = make_test_app();
    app.thread
        .messages
        .push(ChatMessage::basic(MessageRole::User, "Два блока"));
    app.begin_agent_turn(AgentKind::Gpt, "gpt-5".to_string());
    app.reset_turn_timing();

    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::TextItemBoundary("item_1".into()),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::TextDelta("блок1".into()),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::TextItemBoundary("item_2".into()),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::TextDelta("блок2".into()),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::Usage {
            agent: AgentKind::Gpt,
            input: 10,
            output: 20,
            visible_output: 20,
            cumulative: false,
        },
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::Done {
            final_text: "блок1\n\nблок2".into(),
        },
    );

    assert_eq!(roles(&app), vec!["User", "Assistant", "Assistant"]);
    assert_eq!(app.thread.messages[1].content, "блок1");
    assert_eq!(app.thread.messages[2].content, "блок2");
    assert!(app.thread.messages[1].response_secs.is_none());
    assert!(app.thread.messages[1].tokens_per_sec.is_none());
    assert!(app.thread.messages[2].response_secs.is_some());
    assert!(app.thread.messages[2].tokens_per_sec.is_some());

    let term = render_frame(&mut app, 100, 30);
    let rendered = buffer_lines(&term).join("\n");
    assert_eq!(rendered.matches("блок1").count(), 1);
    assert_eq!(rendered.matches("блок2").count(), 1);
    assert_eq!(rendered.matches("tok/s").count(), 1);
}

#[test]
fn independent_group_expand_collapse_and_streaming_preservation() {
    let mut app = make_test_app();
    app.show_tool_details = false;
    app.thread
        .messages
        .push(ChatMessage::basic(MessageRole::User, "Группы"));
    app.begin_agent_turn(AgentKind::Gemini, "gemini-2.5-pro".to_string());

    send_backend(
        &mut app,
        AgentKind::Gemini,
        BackendEvent::TextDelta("T1".into()),
    );
    send_backend(
        &mut app,
        AgentKind::Gemini,
        BackendEvent::ToolUpdate(tool_upd(
            "g1",
            ToolCategory::Explore,
            ToolStatus::Success,
            "step one",
        )),
    );
    let g1_id = app.thread.messages.last().unwrap().id.clone();

    send_backend(
        &mut app,
        AgentKind::Gemini,
        BackendEvent::TextDelta("T2".into()),
    );
    send_backend(
        &mut app,
        AgentKind::Gemini,
        BackendEvent::ToolUpdate(tool_upd(
            "g2",
            ToolCategory::Edit,
            ToolStatus::Running,
            "step two",
        )),
    );
    let g2_id = app.thread.messages.last().unwrap().id.clone();

    let _term = render_frame(&mut app, 100, 30);
    assert_eq!(app.viewport.tool_groups.len(), 2);

    // Alt+] focuses first tool group, Enter expands only group 1.
    app.handle_key(key(KeyCode::Char(']'), KeyModifiers::ALT));
    assert_eq!(app.focused_tool_group.as_deref(), Some(g1_id.as_str()));

    app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(app.expanded_tool_groups.get(&g1_id), Some(&true));
    assert!(!app
        .expanded_tool_groups
        .get(&g2_id)
        .copied()
        .unwrap_or(false));

    // Subsequent streaming TextDelta / ToolUpdate must preserve group 1 expanded state.
    send_backend(
        &mut app,
        AgentKind::Gemini,
        BackendEvent::ToolUpdate(tool_upd(
            "g2",
            ToolCategory::Edit,
            ToolStatus::Success,
            "step two done",
        )),
    );
    send_backend(
        &mut app,
        AgentKind::Gemini,
        BackendEvent::TextDelta("T3".into()),
    );
    assert_eq!(app.expanded_tool_groups.get(&g1_id), Some(&true));
    assert!(!app
        .expanded_tool_groups
        .get(&g2_id)
        .copied()
        .unwrap_or(false));

    // Clear focus with Esc; Space and letters must go straight into the editor.
    app.handle_key(key(KeyCode::Esc, KeyModifiers::NONE));
    assert!(app.focused_tool_group.is_none());

    app.handle_key(key(KeyCode::Char(' '), KeyModifiers::NONE));
    app.handle_key(key(KeyCode::Char('a'), KeyModifiers::NONE));
    app.handle_key(key(KeyCode::Char('b'), KeyModifiers::NONE));
    assert_eq!(app.input.lines[0], " ab");
}

#[test]
fn global_ctrl_t_toggle_with_custom_keybind() {
    let mut app = make_test_app();
    app.thread
        .messages
        .push(ChatMessage::basic(MessageRole::User, "Тоггл"));
    app.begin_agent_turn(AgentKind::Gpt, "gpt-5".to_string());
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::ToolUpdate(tool_upd(
            "c1",
            ToolCategory::Explore,
            ToolStatus::Success,
            "g1",
        )),
    );
    let g1_id = app.thread.messages.last().unwrap().id.clone();
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::TextDelta("mid".into()),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::ToolUpdate(tool_upd(
            "c2",
            ToolCategory::Edit,
            ToolStatus::Success,
            "g2",
        )),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::Done {
            final_text: "mid".into(),
        },
    );

    app.expanded_tool_groups.insert(g1_id, true);
    assert!(!app.show_tool_details);

    app.handle_key(key(KeyCode::Char('t'), KeyModifiers::CONTROL));
    assert!(app.show_tool_details);
    assert!(app.expanded_tool_groups.is_empty());

    app.handle_key(key(KeyCode::Char('t'), KeyModifiers::CONTROL));
    assert!(!app.show_tool_details);

    app.config
        .custom_keybinds
        .insert("tools".to_string(), "F9".to_string());
    app.handle_key(key(KeyCode::F(9), KeyModifiers::NONE));
    assert!(app.show_tool_details);

    app.handle_key(key(KeyCode::F(9), KeyModifiers::NONE));
    assert!(!app.show_tool_details);
}

#[test]
fn scroll_position_preserved_on_toggle_and_streaming() {
    let mut app = make_test_app();
    app.show_tool_details = false;
    app.thread
        .messages
        .push(ChatMessage::basic(MessageRole::User, "Длинная лента"));
    let top_text = (0..18)
        .map(|i| format!("верхняя строка {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    app.thread.messages.push(ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gemini),
        top_text,
    ));

    let mut gid = String::new();
    for i in 0..6 {
        let mut tm = ChatMessage::basic(
            MessageRole::Tool(AgentKind::Gemini),
            format!("agy: step {i}"),
        );
        tm.tool_call_id = Some(format!("s{i}"));
        tm.tool_status = Some(ToolStatus::Success);
        tm.tool_category = Some(ToolCategory::Explore);
        if i == 0 {
            gid = tm.id.clone();
        }
        app.thread.messages.push(tm);
    }

    let bot_text = (0..18)
        .map(|i| format!("нижняя строка {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    app.thread.messages.push(ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gemini),
        bot_text,
    ));

    let _t0 = render_frame(&mut app, 80, 24);
    assert!(app.scroll.max > 0);
    let group_abs_line = app
        .viewport
        .all_tool_group_lines
        .iter()
        .find(|(id, _)| id == &gid)
        .map(|(_, line)| *line)
        .expect("group line present");
    let anchor = group_abs_line.saturating_sub(3).min(app.scroll.max);
    app.scroll.anchor_top = Some(anchor);

    let _t1 = render_frame(&mut app, 80, 24);
    let y_before = app
        .viewport
        .tool_groups
        .iter()
        .find(|g| g.group_id == gid)
        .map(|g| g.y)
        .expect("group visible before toggle");

    app.toggle_tool_group(&gid, None);
    let _t2 = render_frame(&mut app, 80, 24);
    let y_after = app
        .viewport
        .tool_groups
        .iter()
        .find(|g| g.group_id == gid)
        .map(|g| g.y)
        .expect("group visible after toggle");
    assert_eq!(
        y_before, y_after,
        "tool group screen y must stay pinned on toggle"
    );

    // When scrolled to top (`anchor_top = Some(0)`), streaming updates must not jump to bottom.
    app.scroll.anchor_top = Some(0);
    let _t3 = render_frame(&mut app, 80, 24);
    assert_eq!(app.scroll.anchor_top, Some(0));

    app.begin_agent_turn(AgentKind::Gemini, "gemini-2.5-pro".to_string());
    send_backend(
        &mut app,
        AgentKind::Gemini,
        BackendEvent::TextDelta("новый хвост\n".into()),
    );
    send_backend(
        &mut app,
        AgentKind::Gemini,
        BackendEvent::ToolUpdate(tool_upd(
            "late",
            ToolCategory::Explore,
            ToolStatus::Running,
            "more",
        )),
    );
    let _t4 = render_frame(&mut app, 80, 24);
    assert_eq!(app.scroll.anchor_top, Some(0));
}

#[test]
fn gemini_gpt_orch_and_handoff_compatibility() {
    let mut app = make_test_app();

    // 1. Gemini turn
    app.thread
        .messages
        .push(ChatMessage::basic(MessageRole::User, "Шаг 1"));
    app.begin_agent_turn(AgentKind::Gemini, "gemini-2.5-pro".to_string());
    send_backend(
        &mut app,
        AgentKind::Gemini,
        BackendEvent::TextDelta("G1".into()),
    );
    send_backend(
        &mut app,
        AgentKind::Gemini,
        BackendEvent::ToolUpdate(tool_upd(
            "gem_1",
            ToolCategory::Explore,
            ToolStatus::Success,
            "find",
        )),
    );
    send_backend(
        &mut app,
        AgentKind::Gemini,
        BackendEvent::Done {
            final_text: "G1".into(),
        },
    );

    // 2. GPT turn
    app.thread
        .messages
        .push(ChatMessage::basic(MessageRole::User, "Шаг 2"));
    app.begin_agent_turn(AgentKind::Gpt, "gpt-5".to_string());
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::TextDelta("C1".into()),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::ToolUpdate(tool_upd(
            "gpt_1",
            ToolCategory::Edit,
            ToolStatus::Success,
            "patch",
        )),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::TextDelta("C2".into()),
    );
    send_backend(
        &mut app,
        AgentKind::Gpt,
        BackendEvent::Done {
            final_text: "C1C2".into(),
        },
    );

    // 3. Orchestrator turn
    send_orch(
        &mut app,
        OrchEvent::StepStarted {
            from: AgentKind::Gemini,
            to: AgentKind::Gpt,
            phase: "План".to_string(),
            active_agent: AgentKind::Gemini,
            model: "gemini-2.5-pro".to_string(),
        },
    );
    send_orch(
        &mut app,
        OrchEvent::Backend(
            AgentKind::Gemini,
            BackendEvent::TextDelta("Orch plan".into()),
        ),
    );
    send_orch(
        &mut app,
        OrchEvent::Backend(
            AgentKind::Gemini,
            BackendEvent::Done {
                final_text: "Orch plan".into(),
            },
        ),
    );
    send_orch(&mut app, OrchEvent::Finished);

    assert_eq!(
        roles(&app),
        vec![
            "User",
            "Assistant",
            "Tool",
            "User",
            "Assistant",
            "Tool",
            "Assistant",
            "OrchStep",
            "Assistant",
        ]
    );

    // Multi-segment assistant reply in handoff coalesces so earlier messages are not evicted.
    let mut t = DuoThread::new("/tmp".to_string());
    t.messages
        .push(ChatMessage::basic(MessageRole::User, "Ранее"));
    t.messages.push(ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gpt),
        "Сегмент А",
    ));
    let mut tool_msg = ChatMessage::basic(MessageRole::Tool(AgentKind::Gpt), "codex: read");
    tool_msg.tool_status = Some(ToolStatus::Success);
    tool_msg.tool_category = Some(ToolCategory::Explore);
    t.messages.push(tool_msg);
    t.messages.push(ChatMessage::basic(
        MessageRole::Assistant(AgentKind::Gpt),
        "Сегмент Б",
    ));
    t.messages
        .push(ChatMessage::basic(MessageRole::User, "Продолжи"));

    let (prompt, _) = build_prompt_with_handoff_opts(&t, AgentKind::Gemini, "Продолжи", true, 2);
    assert!(prompt.contains("Ранее"));
    assert!(prompt.contains("Сегмент А"));
    assert!(prompt.contains("Сегмент Б"));
}

#[test]
fn duration_formatting_all_boundaries() {
    let cases = [
        (0, "0s"),
        (1, "1s"),
        (59, "59s"),
        (60, "1m 00s"),
        (61, "1m 01s"),
        (90, "1m 30s"),
        (183, "3m 03s"),
        (1027, "17m 07s"),
        (3599, "59m 59s"),
        (3600, "1h 00m 00s"),
        (3665, "1h 01m 05s"),
    ];
    for (secs, expected) in cases {
        assert_eq!(format_duration_secs(secs), expected, "secs={secs}");
    }

    let mut app = make_test_app();
    app.agent.busy_label = Some("Генерация...".to_string());
    app.agent.metrics.turn_started_at = Some(Instant::now() - Duration::from_secs(65));
    let mut m1 = ChatMessage::basic(MessageRole::Assistant(AgentKind::Gemini), "Первый ответ");
    m1.response_secs = Some(65.0);
    app.thread.messages.push(m1);
    let term1 = render_frame(&mut app, 100, 24);
    let text1 = buffer_lines(&term1).join("\n");
    assert_eq!(
        text1.matches("1m 05s").count(),
        2,
        "expected '1m 05s' in both thinking bar and response stats:\n{text1}"
    );

    app.agent.metrics.turn_started_at = Some(Instant::now() - Duration::from_secs(3665));
    if let Some(m) = app.thread.messages.last_mut() {
        m.response_secs = Some(3665.0);
    }
    let term2 = render_frame(&mut app, 100, 24);
    let text2 = buffer_lines(&term2).join("\n");
    assert_eq!(
        text2.matches("1h 01m 05s").count(),
        2,
        "expected '1h 01m 05s' in both thinking bar and response stats:\n{text2}"
    );
}

#[test]
fn tps_toggle_on_off_all_modes_no_stray_separators() {
    let mut app = make_test_app();
    app.mode = ChatMode::Gpt;
    app.quota.codex_5h_used = Some(20.0);
    app.quota.codex_7d_used = Some(40.0);
    app.agent.busy_label = Some("Работает...".to_string());
    app.agent.metrics.turn_started_at = Some(Instant::now() - Duration::from_secs(5));
    app.agent.metrics.live_tps = Some(42.3);

    let mut msg = ChatMessage::basic(MessageRole::Assistant(AgentKind::Gpt), "Ответ модели");
    msg.response_secs = Some(2.5);
    msg.tokens_per_sec = Some(42.3);
    app.thread.messages.push(msg);

    for mode in [
        DisplayMode::Standard,
        DisplayMode::Minimal,
        DisplayMode::Focus,
    ] {
        app.base_config.set_display_mode(mode);
        app.config.set_display_mode(mode);

        // 1. Both response stats & tok/s ON
        app.config.show_response_stats = true;
        app.config.show_tokens_per_second = true;
        let term_on = render_frame(&mut app, 120, 30);
        let text_on = buffer_lines(&term_on).join("\n");
        assert!(text_on.contains("42.3 tok/s"), "mode={mode:?}:\n{text_on}");

        // 2. tok/s OFF, response stats ON
        app.config.show_tokens_per_second = false;
        let term_off = render_frame(&mut app, 120, 30);
        let lines_off = buffer_lines(&term_off);
        let text_off = lines_off.join("\n");
        assert!(!text_off.contains("tok/s"), "mode={mode:?}:\n{text_off}");
        assert!(
            !text_off.contains("· ·"),
            "stray separator in {mode:?}:\n{text_off}"
        );
        for line in &lines_off {
            assert!(
                !line.trim_end().ends_with('·'),
                "trailing separator in line '{line}' ({mode:?})"
            );
        }
        assert!(text_off.contains("2.5s"), "duration missing in {mode:?}");
        assert!(
            text_off.contains("5s"),
            "thinking duration missing in {mode:?}"
        );
        assert!(text_off.contains("Safe"), "safety missing in {mode:?}");
        assert!(text_off.contains("5h:80%"), "quota missing in {mode:?}");
        assert!(text_off.contains("gpt"), "model missing in {mode:?}");

        // 3. response_stats OFF overrides show_tokens_per_second = true for message stats
        for show_tps in [true, false] {
            app.config.show_response_stats = false;
            app.config.show_tokens_per_second = show_tps;
            let term_no_stats = render_frame(&mut app, 120, 30);
            let text_no_stats = buffer_lines(&term_no_stats).join("\n");
            assert!(
                !text_no_stats.contains("2.5s"),
                "response stats must be hidden when show_response_stats=false ({mode:?})"
            );
        }
    }
}

#[test]
fn tps_setting_persistence_and_backward_compat() {
    let cfg = AppConfig {
        show_tokens_per_second: false,
        ..AppConfig::default()
    };
    let encoded = toml::to_string(&cfg).expect("serialize AppConfig");
    let decoded: AppConfig = toml::from_str(&encoded).expect("deserialize AppConfig");
    assert!(!decoded.show_tokens_per_second);

    let legacy_toml = "max_orch_iterations = 3\ncompact_ui = false\n";
    let legacy: AppConfig = toml::from_str(legacy_toml).expect("deserialize legacy TOML");
    assert!(legacy.show_tokens_per_second);
}

#[test]
fn old_saved_chat_backward_compatibility() {
    let old_json = r#"{
        "id": "old-thread-1",
        "title": "Старый чат",
        "workspace": "/tmp",
        "created_at": "2025-01-01T00:00:00Z",
        "updated_at": "2025-01-01T00:05:00Z",
        "agy_session_id": null,
        "codex_session_id": null,
        "last_synced_agy_idx": 0,
        "last_synced_codex_idx": 0,
        "messages": [
            {
                "id": "m1",
                "timestamp": "2025-01-01T00:00:00Z",
                "role": "User",
                "content": "Привет",
                "model": null
            },
            {
                "id": "m2",
                "timestamp": "2025-01-01T00:01:00Z",
                "role": { "Tool": "Gpt" },
                "content": "codex: read file.rs",
                "model": null,
                "tool_call_id": "c1",
                "tool_status": "Success",
                "tool_category": "Explore"
            },
            {
                "id": "m3",
                "timestamp": "2025-01-01T00:02:00Z",
                "role": { "Assistant": "Gpt" },
                "content": "Готово",
                "model": "gpt-5"
            }
        ]
    }"#;

    let thread: DuoThread = serde_json::from_str(old_json).expect("deserialize old DuoThread");
    assert_eq!(thread.messages.len(), 3);
    assert!(thread.messages[1].turn_id.is_none());
    assert!(thread.messages[1].item_id.is_none());
    assert!(thread.messages[1].tool_name.is_none());
    assert!(thread.messages[1].tool_command.is_none());
    assert!(thread.messages[1].tool_files.is_empty());
    assert!(thread.messages[1].tool_output.is_none());
    assert!(thread.messages[1].tool_error.is_none());

    let mut app = make_test_app();
    app.thread.replace(thread);
    let term = render_frame(&mut app, 100, 30);
    let rendered = buffer_lines(&term).join("\n");
    assert!(rendered.contains("Привет"));
    assert!(rendered.contains("Готово"));
}

#[test]
fn astra_bugs_regressions() {
    // 1. compact_ui: true -> DisplayMode::Focus
    let cfg = AppConfig {
        compact_ui: true,
        ..AppConfig::default()
    };
    assert_eq!(cfg.display_mode(), DisplayMode::Focus);

    // 2. SettingsModalState::refresh_binaries on reset_selected (Del) and 'r'
    let mut app = make_test_app();
    app.base_config.agy_bin = "/bin/sh".to_string();
    app.modals.settings_modal.open_with(&app.base_config);
    assert!(app.modals.settings_modal.binaries[0]);
    app.base_config.agy_bin = "/nonexistent/duo-missing-agy".to_string();
    app.handle_settings_modal_key(key(KeyCode::Delete, KeyModifiers::NONE));
    assert!(
        !app.modals.settings_modal.binaries[0],
        "Del (reset_selected) must refresh binaries"
    );

    app.modals.settings_modal.binaries = [
        !AppConfig::binary_exists(&AppConfig::default().agy_bin),
        false,
    ];
    app.handle_settings_modal_key(key(KeyCode::Char('r'), KeyModifiers::NONE));
    let def = AppConfig::default();
    assert_eq!(
        app.modals.settings_modal.binaries,
        [
            AppConfig::binary_exists(&def.agy_bin),
            AppConfig::binary_exists(&def.codex_bin),
        ],
        "'r' reset must refresh binaries"
    );
    app.modals.settings_modal.open = false;

    // 3. Ctrl+U in model_picker calls refilter()
    app.modals.model_picker.codex_models = vec![
        ModelOption {
            id: "alpha".to_string(),
            display_name: "Alpha".to_string(),
            efforts: vec!["medium".to_string()],
            default_effort: "medium".to_string(),
        },
        ModelOption {
            id: "beta".to_string(),
            display_name: "Beta".to_string(),
            efforts: vec!["medium".to_string()],
            default_effort: "medium".to_string(),
        },
    ];
    app.modals.model_picker.switch(AgentKind::Gpt);
    app.modals.model_picker.open = true;
    app.handle_model_picker_key(key(KeyCode::Char('b'), KeyModifiers::NONE));
    app.handle_model_picker_key(key(KeyCode::Char('e'), KeyModifiers::NONE));
    assert_eq!(app.modals.model_picker.filtered(), vec![1]);
    app.handle_model_picker_key(key(KeyCode::Char('u'), KeyModifiers::CONTROL));
    assert!(app.modals.model_picker.query.is_empty());
    assert_eq!(app.modals.model_picker.filtered(), vec![0, 1]);

    // 4. Codex quota 103.0% renders as 0% (never -3%) in model_picker
    app.quota.codex_5h_used = Some(103.0);
    app.quota.codex_7d_used = Some(103.0);
    let term_mp = render_frame(&mut app, 100, 30);
    let text_mp = buffer_lines(&term_mp).join("\n");
    assert!(text_mp.contains("0%"), "expected clamped 0%:\n{text_mp}");
    assert!(
        !text_mp.contains("-3%"),
        "must not render negative quota:\n{text_mp}"
    );
    app.modals.model_picker.open = false;

    // 5. render_permission_overlay at height == 4 (inner height == 2, visible == 0) does not highlight rows[0]
    app.base_config.set_display_mode(DisplayMode::Focus);
    app.config.set_display_mode(DisplayMode::Focus);
    let (resp_tx, _resp_rx) = tokio::sync::oneshot::channel();
    app.modals.active_permission = Some(ActivePermissionOverlay {
        req: PermissionRequest {
            agent: AgentKind::Gpt,
            title: "exec".to_string(),
            detail: "echo hi".to_string(),
            options: vec![
                PermissionOption {
                    id: "allow".to_string(),
                    label: "Разрешить".to_string(),
                    is_allow: true,
                },
                PermissionOption {
                    id: "deny".to_string(),
                    label: "Отказать".to_string(),
                    is_allow: false,
                },
            ],
            responder: resp_tx,
        },
        selected: 0,
    });
    let term_perm = render_frame(&mut app, 80, 8);
    let sel_bg = app.theme.c(&app.theme.selection_bg);
    let perm_buf = term_perm.backend().buffer();
    for y in 3..7 {
        for x in 0..80 {
            if let Some(cell) = perm_buf.cell((x, y)) {
                assert_ne!(
                    cell.bg, sel_bg,
                    "permission overlay cell ({x},{y}) must not use selection_bg when visible==0"
                );
            }
        }
    }
    app.modals.active_permission = None;
    app.base_config.set_display_mode(DisplayMode::Standard);
    app.config.set_display_mode(DisplayMode::Standard);

    // 6. /clear on empty chat does not open Confirmation
    assert!(app.thread.messages.is_empty());
    app.handle_slash_command("/clear");
    assert!(app.modals.confirmation.is_none());

    // 7. Confirmation over open /keys preserves /keys content in background
    app.open_keys_modal();
    app.modals.confirmation = Some(Confirmation {
        action: Destructive::ResetKeys,
        accept: false,
    });
    let term_keys = render_frame(&mut app, 100, 32);
    let text_keys = buffer_lines(&term_keys).join("\n");
    assert!(
        text_keys.contains("Клавиши и команды"),
        "/keys content must stay visible behind Confirmation:\n{text_keys}"
    );
    assert!(
        text_keys.contains("Сбросить назначения?"),
        "Confirmation dialog must be rendered:\n{text_keys}"
    );
}
