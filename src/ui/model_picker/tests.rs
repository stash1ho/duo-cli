use super::*;
use crate::store::fallback_agy_models;

#[test]
fn test_orchestrator_picker_fields_defaults_and_selection() {
    let mut st = ModelPickerState {
        agy_models: fallback_agy_models(),
        ..Default::default()
    };
    let mut cfg = AppConfig {
        agy_model: "gemini-pro-orchestrator-neon".into(),
        agy_orch_planner_model: "gemini-4-neon".into(),
        agy_orch_planner_effort: "high".into(),
        agy_orch_executor_model: "gemini-4-hydrogen".into(),
        agy_orch_executor_effort: "medium".into(),
        ..Default::default()
    };
    st.sync_from_config(&cfg);

    assert!(st.is_agy_orchestrator_selected());
    assert_eq!(st.orch_focus, OrchPickerField::PlannerModel);

    st.orch_next_field();
    assert_eq!(st.orch_focus, OrchPickerField::PlannerEffort);
    st.orch_next_field();
    assert_eq!(st.orch_focus, OrchPickerField::ExecutorModel);
    st.orch_next_field();
    assert_eq!(st.orch_focus, OrchPickerField::ExecutorEffort);
    st.orch_next_field();
    assert_eq!(st.orch_focus, OrchPickerField::PlannerModel);

    st.orch_prev_field();
    assert_eq!(st.orch_focus, OrchPickerField::ExecutorEffort);
    st.orch_prev_field();
    assert_eq!(st.orch_focus, OrchPickerField::ExecutorModel);

    // Switching planner model selects "high" when offered (or highest otherwise).
    st.orch_focus = OrchPickerField::PlannerModel;
    st.cycle_focused_orchestrator(true);
    let (pb, pe, eb, ee) = st.selected_agy_orchestrator().unwrap();
    assert_eq!(pb, "gemini-4-carbon");
    assert_eq!(pe, "high");
    assert_eq!(eb, "gemini-4-hydrogen");
    assert_eq!(ee, "medium");

    assert_eq!(
        st.selected_agy_selection(),
        Some(AgyModelSelection::Orchestrator {
            acp_model_id: "gemini-pro-orchestrator".into(),
            planner_base: "gemini-4-carbon".into(),
            planner_effort: "high".into(),
            executor_base: "gemini-4-hydrogen".into(),
            executor_effort: "medium".into(),
        })
    );

    // Same model family with distinct efforts keeps Orchestrator mode.
    cfg.agy_orch_planner_model = "gemini-4-neon".into();
    cfg.agy_orch_planner_effort = "xhigh".into();
    cfg.agy_orch_executor_model = "gemini-4-neon".into();
    cfg.agy_orch_executor_effort = "low".into();
    st.sync_from_config(&cfg);
    assert!(matches!(
        st.selected_agy_selection(),
        Some(AgyModelSelection::Orchestrator { .. })
    ));

    // Identical model AND identical effort collapses to Single direct mode.
    cfg.agy_orch_executor_effort = "xhigh".into();
    st.sync_from_config(&cfg);
    assert_eq!(
        st.selected_agy_selection(),
        Some(AgyModelSelection::Single {
            model_id: "gemini-4-neon-xhigh".into(),
            effort: "xhigh".into(),
        })
    );
}
