use super::*;
use crate::backend::RunOptions;

#[test]
fn test_extract_delegate_block() {
    let txt =
        "План:\n1. Сделать X\n<<<DELEGATE>>>\nОтредактируй main.rs\n<<<END_DELEGATE>>>\nГотово";
    assert_eq!(
        extract_delegate_block(txt).as_deref(),
        Some("Отредактируй main.rs")
    );
    assert_eq!(extract_delegate_block("Просто ответ без блока"), None);
    assert_eq!(
        extract_delegate_block("Всё отлично, поэтому без <<<DELEGATE>>>"),
        None
    );
}

#[test]
fn test_orch_direction_toggle() {
    let d = OrchDirection::GeminiToGpt;
    assert_eq!(d.planner(), AgentKind::Gemini);
    assert_eq!(d.worker(), AgentKind::Gpt);
    let d2 = d.toggle();
    assert_eq!(d2.planner(), AgentKind::Gpt);
    assert_eq!(d2.worker(), AgentKind::Gemini);
}

const PLAN: &str = "plan\n<<<DELEGATE>>>\nfirst\n<<<END_DELEGATE>>>";
const RETRY: &str = "<<<DELEGATE>>>\nsecond\n<<<END_DELEGATE>>>";

#[derive(Default)]
struct Trace {
    calls: Vec<(AgentKind, RunOptions)>,
    steps: Vec<AgentKind>,
    confirmations: Vec<String>,
    deltas: Vec<String>,
    terminal: Vec<Result<(), String>>,
}

async fn simulate(
    direction: OrchDirection,
    limit: usize,
    responses: &[&str],
    decisions: Vec<PlanDecision>,
    cancel_after: Option<usize>,
) -> Trace {
    let req = OrchRequest {
        user_task: "исходное задание".into(),
        direction,
        safety: SafetyMode::Safe,
        workspace: "/synthetic".into(),
        config: AppConfig {
            max_orch_iterations: limit,
            confirm_orch_plan: !decisions.is_empty(),
            ..AppConfig::default()
        },
        agy_session_id: None,
        codex_session_id: None,
        handoff_context: "<handoff_context>test</handoff_context>".into(),
        images: vec!["fixture.png".into()],
    };
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (cancel, watch) = watch::channel(cancel_after == Some(0));
    let mut trace = Trace::default();
    let mut calls = Vec::new();
    let mut decisions = decisions.into_iter();
    let run = run_with_backend(req, tx, watch, |agent, opts, events, _, _| {
        let reply = responses[calls.len()].to_owned();
        calls.push((agent, opts));
        let n = calls.len();
        if cancel_after == Some(n) {
            cancel.send(true).unwrap();
        }
        tokio::spawn(async move {
            if reply == "error" {
                events
                    .send(BackendEvent::Error("fixture failure".into()))
                    .unwrap();
                return;
            }
            events
                .send(BackendEvent::SessionId(agent, format!("session-{n}")))
                .unwrap();
            events.send(BackendEvent::TextDelta(reply.clone())).unwrap();
            events
                .send(BackendEvent::Done { final_text: reply })
                .unwrap();
        })
    });
    let listen = async {
        while let Some(event) = rx.recv().await {
            match event {
                OrchEvent::StepStarted { active_agent, .. } => trace.steps.push(active_agent),
                OrchEvent::AwaitPlanConfirm {
                    delegated_task,
                    responder,
                } => {
                    trace.confirmations.push(delegated_task);
                    responder.send(decisions.next().unwrap()).unwrap();
                }
                OrchEvent::Backend(_, BackendEvent::TextDelta(delta)) => trace.deltas.push(delta),
                OrchEvent::Finished => trace.terminal.push(Ok(())),
                OrchEvent::Aborted(e) => trace.terminal.push(Err(e)),
                _ => {}
            }
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        tokio::join!(run, listen);
    })
    .await
    .unwrap();
    assert!(decisions.next().is_none());
    trace.calls = calls;
    assert_eq!(
        trace.steps,
        trace
            .calls
            .iter()
            .map(|(agent, _)| *agent)
            .collect::<Vec<_>>()
    );
    trace
}

#[tokio::test]
async fn full_cycle_in_both_directions_preserves_roles_and_context() {
    for direction in [OrchDirection::GeminiToGpt, OrchDirection::GptToGemini] {
        let t = simulate(
            direction,
            3,
            &[PLAN, "worker output", "accepted"],
            vec![PlanDecision::Approve],
            None,
        )
        .await;
        assert_eq!(t.terminal, [Ok(())]);
        assert_eq!(t.confirmations, ["first"]);
        assert_eq!(
            t.steps,
            [direction.planner(), direction.worker(), direction.planner()]
        );
        assert_eq!(t.deltas, [PLAN, "worker output", "accepted"]);
        for (_, opts) in &t.calls[..2] {
            assert!(opts
                .prompt
                .starts_with("<handoff_context>test</handoff_context>\n\n"));
            assert_eq!(opts.images, ["fixture.png"]);
        }
        assert_eq!(t.calls[0].1.safety, SafetyMode::Plan);
        assert_eq!(t.calls[1].1.safety, SafetyMode::Safe);
        assert!(t.calls[1].1.prompt.ends_with("first"));
        let review = &t.calls[2].1;
        assert_eq!(review.safety, SafetyMode::Plan);
        assert_eq!(review.session_id.as_deref(), Some("session-1"));
        assert!(review.prompt.contains("worker output"));
        assert!(review.images.is_empty() && !review.prompt.contains("handoff_context"));
    }
}

#[tokio::test]
async fn review_retries_once_and_ignores_delegation_at_limit() {
    let t = simulate(
        OrchDirection::GptToGemini,
        2,
        &[PLAN, "report", RETRY, "fixed", RETRY],
        vec![],
        None,
    )
    .await;
    assert_eq!(t.terminal, [Ok(())]);
    assert_eq!(t.calls.len(), 5);
    assert_eq!(t.calls[3].1.session_id.as_deref(), Some("session-2"));
    assert!(t.calls[3].1.prompt.ends_with("second"));
    assert!(t.calls[3].1.images.is_empty());
    assert_eq!(t.calls[4].1.session_id.as_deref(), Some("session-3"));
    assert!(t.calls[4].1.prompt.contains("лимит итераций"));
}

#[tokio::test]
async fn revise_then_cancel_never_starts_worker() {
    let t = simulate(
        OrchDirection::GeminiToGpt,
        3,
        &[PLAN, RETRY],
        vec![
            PlanDecision::Revise("поправка".into()),
            PlanDecision::Cancel,
        ],
        None,
    )
    .await;
    assert_eq!(t.steps, [AgentKind::Gemini; 2]);
    assert_eq!(t.confirmations, ["first", "second"]);
    assert!(t.calls[1].1.prompt.ends_with("поправка"));
    assert!(t.calls[1].1.images.is_empty());
    assert_eq!(t.terminal, [Err("Запуск отменён пользователем".into())]);
}

#[tokio::test]
async fn cancellation_before_each_phase_stops_dispatch() {
    for n in 0..=2 {
        let t = simulate(
            OrchDirection::GptToGemini,
            3,
            &[PLAN, "report"],
            vec![],
            Some(n),
        )
        .await;
        assert_eq!(t.calls.len(), n);
        assert_eq!(t.terminal, [Err("Отменено".into())]);
    }
}

#[tokio::test]
async fn errors_from_each_phase_abort_without_retry() {
    for n in 0..=2 {
        let mut responses = [PLAN, "report", "review"];
        responses[n] = "error";
        let t = simulate(OrchDirection::GeminiToGpt, 2, &responses, vec![], None).await;
        assert_eq!(t.calls.len(), n + 1);
        assert_eq!(t.terminal, [Err("fixture failure".into())]);
    }
}

#[tokio::test]
async fn extreme_limits_are_clamped_and_missing_plan_block_uses_fallback() {
    for (limit, iterations) in [(0, 1), (99, 5)] {
        let mut responses = vec!["plain plan"];
        for _ in 0..iterations {
            responses.extend(["report", RETRY]);
        }
        let t = simulate(OrchDirection::GeminiToGpt, limit, &responses, vec![], None).await;
        assert_eq!(t.terminal, [Ok(())]);
        assert_eq!(t.calls.len(), 1 + iterations * 2);
        assert!(t.calls[1]
            .1
            .prompt
            .ends_with("исходное задание\n\nПлан:\nplain plan"));
    }
}
