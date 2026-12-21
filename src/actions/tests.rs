use super::conflicts::reserved_editor_binding;
use super::*;
use crate::config::KeymapProfile;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::HashMap;

#[test]
fn default_bindings_have_zero_conflicts_in_all_profiles() {
    for profile in [
        KeymapProfile::Standard,
        KeymapProfile::Readline,
        KeymapProfile::VimLite,
    ] {
        let conflicts = find_profile_default_conflicts(profile);
        assert!(
            conflicts.is_empty(),
            "profile {profile:?} has default conflicts: {conflicts:?}"
        );
        for spec in ACTIONS {
            for raw in default_bindings(spec.id, profile) {
                let stroke = parse_key_combo(raw).unwrap_or_else(|| {
                    panic!("failed to parse default binding {raw} for {:?}", spec.id)
                });
                if spec.rebindable {
                    assert!(
                            reserved_editor_binding(stroke, profile).is_none(),
                            "default {raw} for {:?} collides with reserved editor binding in {profile:?}",
                            spec.id
                        );
                }
            }
        }
    }
}

#[test]
fn ru_layout_and_custom_override_resolution() {
    let mut custom = HashMap::new();
    custom.insert("diff".to_string(), "F7".to_string());
    assert_eq!(
        match_action(
            KeyEvent::new(KeyCode::F(7), KeyModifiers::NONE),
            KeymapProfile::Standard,
            &custom
        ),
        Some(ActionId::OpenDiff)
    );
    // Old default Ctrl+D no longer triggers OpenDiff once customized.
    assert_eq!(
        match_action(
            KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
            KeymapProfile::Standard,
            &custom
        ),
        None
    );
    // Russian layout Ctrl+'з' maps to Ctrl+P -> CommandPalette.
    assert_eq!(
        match_action(
            KeyEvent::new(KeyCode::Char('з'), KeyModifiers::CONTROL),
            KeymapProfile::Standard,
            &custom
        ),
        Some(ActionId::CommandPalette)
    );
}

#[test]
fn fuzzy_search_supports_en_ru_and_swapped_layout() {
    let models = ActionId::OpenModels.spec();
    assert!(fuzzy_score_action(models, "модел", Some("Alt+M")).is_some());
    assert!(fuzzy_score_action(models, "model", Some("Alt+M")).is_some());
    assert!(fuzzy_score_action(models, "vjltkb", Some("Alt+M")).is_some());
    let palette = ActionId::CommandPalette.spec();
    assert!(fuzzy_score_action(palette, "зфдуееу", Some("Ctrl+P")).is_some());
}

#[test]
fn overridden_defaults_and_duplicate_entries_have_one_owner() {
    let cfg = HashMap::from([
        ("diff".to_string(), "Ctrl+R".to_string()),
        ("keys".to_string(), "Ctrl+R".to_string()),
    ]);
    for profile in [
        KeymapProfile::Standard,
        KeymapProfile::Readline,
        KeymapProfile::VimLite,
    ] {
        let keys = |id| effective_all_keys(id, profile, &cfg);
        let owner = match_action(
            KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL),
            profile,
            &cfg,
        )
        .unwrap();
        assert_eq!(keys(ActionId::OpenChats), ["Alt+H"]);
        assert_eq!(keys(owner), ["Ctrl+R"]);
        assert_eq!(
            ACTIONS
                .iter()
                .filter(|s| keys(s.id).iter().any(|k| k == "Ctrl+R"))
                .count(),
            1
        );
    }
}
