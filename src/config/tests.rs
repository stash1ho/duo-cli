use super::defaults::sync_agy_orchestrator_settings_at;
use super::*;

#[test]
fn test_config_roundtrip() {
    let cfg = AppConfig {
        startup_action: StartupAction::ContinueLast,
        new_chat_mode: NewChatModePolicy::Gpt,
        scroll_lines_per_tick: 5,
        link_click_mode: LinkClickMode::PlainClick,
        persist_input_history: false,
        agy_orch_planner_model: "gemini-4-carbon".to_string(),
        agy_orch_planner_effort: "medium".to_string(),
        agy_orch_executor_model: "claude-sonnet-5-5".to_string(),
        agy_orch_executor_effort: "low".to_string(),
        ..Default::default()
    };

    let raw = toml::to_string_pretty(&cfg).expect("serialize config");
    let parsed: AppConfig = toml::from_str(&raw).expect("parse config");
    assert_eq!(parsed.max_orch_iterations, cfg.max_orch_iterations);
    assert_eq!(parsed.codex_model, cfg.codex_model);
    assert_eq!(parsed.startup_action, StartupAction::ContinueLast);
    assert_eq!(parsed.new_chat_mode, NewChatModePolicy::Gpt);
    assert_eq!(parsed.scroll_lines_per_tick, 5);
    assert_eq!(parsed.link_click_mode, LinkClickMode::PlainClick);
    assert!(!parsed.persist_input_history);
    assert_eq!(parsed.agy_orch_planner_model, "gemini-4-carbon");
    assert_eq!(parsed.agy_orch_planner_effort, "medium");
    assert_eq!(parsed.agy_orch_executor_model, "claude-sonnet-5-5");
    assert_eq!(parsed.agy_orch_executor_effort, "low");
    assert_eq!(
        parsed.agy_orchestrator_role_ids(),
        (
            "gemini-4-carbon-medium".to_string(),
            "claude-sonnet-5-5-low".to_string()
        )
    );

    // Old minimal config still deserializes with sane Stage 9/13 defaults.
    let legacy = "max_orch_iterations = 4\nconfirm_orch_plan = false\n";
    let legacy_parsed: AppConfig = toml::from_str(legacy).expect("parse legacy config");
    assert_eq!(legacy_parsed.max_orch_iterations, 4);
    assert!(!legacy_parsed.confirm_orch_plan);
    assert_eq!(legacy_parsed.startup_action, StartupAction::NewChat);
    assert!(legacy_parsed.persist_input_history);
    assert_eq!(legacy_parsed.scroll_lines_per_tick, 3);
    assert!(legacy_parsed.smooth_scroll);
    assert_eq!(legacy_parsed.keymap_profile, KeymapProfile::Standard);
    assert!(!legacy_parsed.agy_orch_planner_model.is_empty());
    assert!(!legacy_parsed.agy_orch_executor_model.is_empty());
}

#[test]
fn test_sync_agy_orchestrator_settings_preserves_other_keys() {
    let dir = std::env::temp_dir().join(format!(
        "duo_agy_settings_sync_test_{}",
        uuid::Uuid::new_v4()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("settings.json");
    fs::write(
        &path,
        r#"{"theme":"tokyo","orchestrator":{"extra":true,"planner":"old"}}"#,
    )
    .unwrap();

    sync_agy_orchestrator_settings_at(&path, "gemini-4-neon-xhigh", "gemini-4-hydrogen-medium")
        .unwrap();
    let updated: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(updated["theme"], "tokyo");
    assert_eq!(updated["orchestrator"]["extra"], true);
    assert_eq!(updated["orchestrator"]["planner"], "gemini-4-neon-xhigh");
    assert_eq!(
        updated["orchestrator"]["executor"],
        "gemini-4-hydrogen-medium"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn test_project_config_discovery_and_override() {
    let base = std::env::temp_dir().join(format!("duo_proj_cfg_test_{}", uuid::Uuid::new_v4()));
    let sub = base.join("nested").join("dir");
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&sub).unwrap();
    fs::write(
        base.join(".duo.toml"),
        "default_mode = \"Gpt\"\ndefault_safety_mode = \"Plan\"\nsmooth_scroll = false\n",
    )
    .unwrap();

    let (found_path, proj) =
        find_project_config(&sub.to_string_lossy()).expect("find .duo.toml in parent");
    assert_eq!(found_path, base.join(".duo.toml"));

    let global = AppConfig::default();
    let effective = global.with_project_overrides(&proj);
    assert_eq!(effective.default_mode, ChatMode::Gpt);
    assert_eq!(effective.default_safety_mode, SafetyMode::Plan);
    assert!(!effective.smooth_scroll);

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn corrupt_project_config_toml_returns_none() {
    let base = std::env::temp_dir().join(format!("duo_bad_proj_cfg_{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&base).unwrap();
    fs::write(base.join(".duo.toml"), "default_mode = [not valid toml").unwrap();

    assert!(find_project_config(&base.to_string_lossy()).is_none());

    let _ = fs::remove_dir_all(&base);
}
