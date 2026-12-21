use super::fixtures::make_test_app;
use crate::config::{AppConfig, DisplayMode};

#[test]
fn mode_cycle_and_named_selection_persist_legacy_flag() {
    let mut cfg = AppConfig::default();
    assert_eq!(cfg.display_mode(), DisplayMode::Standard);
    cfg.set_display_mode(DisplayMode::Minimal);
    assert!(!cfg.compact_ui);
    cfg.set_display_mode(DisplayMode::Focus);
    assert!(cfg.compact_ui);
    cfg.set_display_mode(DisplayMode::Standard);
    assert!(!cfg.compact_ui);
    let encoded = toml::to_string(&cfg).unwrap();
    let decoded: AppConfig = toml::from_str(&encoded).unwrap();
    assert_eq!(decoded.display_mode(), DisplayMode::Standard);
    let legacy: AppConfig = toml::from_str("compact_ui = false").unwrap();
    assert_eq!(legacy.display_mode(), DisplayMode::Standard);
    let old: AppConfig = toml::from_str("compact_ui = true").unwrap();
    assert_eq!(old.display_mode(), DisplayMode::Focus);
}

#[test]
fn compact_slash_cycles_and_selects_modes() {
    let mut app = make_test_app();
    app.handle_slash_command("/compact");
    assert_eq!(app.config.display_mode(), DisplayMode::Minimal);
    app.handle_slash_command("/compact focus");
    assert_eq!(app.config.display_mode(), DisplayMode::Focus);
    assert!(app.config.compact_ui);
}
