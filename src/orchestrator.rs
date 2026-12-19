use crate::backend::{run_agent_turn, RunOptions};
use crate::config::AppConfig;
use crate::store::is_agy_orchestrator_model;
use crate::types::{
    truncate_chars, AgentKind, BackendEvent, OrchDirection, SafetyMode, TaskStatus, TaskStep,
};
use tokio::sync::{mpsc, oneshot, watch};

/// Events sent from the orchestration engine to the UI event loop.
#[derive(Debug)]
pub enum OrchEvent {
    StepStarted {
        from: AgentKind,
        to: AgentKind,
        phase: String,
        active_agent: AgentKind,
        model: String,
    },
    Backend(AgentKind, BackendEvent),
    AwaitPlanConfirm {
        delegated_task: String,
        responder: oneshot::Sender<PlanDecision>,
    },
    TasksUpdated(Vec<TaskStep>),
    Finished,
    Aborted(String),
}

#[derive(Debug, Clone)]
pub enum PlanDecision {
    Approve,
    Revise(String),
    Cancel,
}

#[derive(Debug, Clone)]
pub struct OrchRequest {
    pub user_task: String,
    pub direction: OrchDirection,
    pub safety: SafetyMode,
    pub workspace: String,
    pub config: AppConfig,
    pub agy_session_id: Option<String>,
    pub codex_session_id: Option<String>,
    pub handoff_context: String,
    pub images: Vec<String>,
}

/// Extract the content inside standalone `<<<DELEGATE>>>` ... `<<<END_DELEGATE>>>` lines.
pub fn extract_delegate_block(text: &str) -> Option<String> {
    let mut in_block = false;
    let mut body_lines: Vec<&str> = Vec::new();

    for raw_line in text.lines() {
        let t = raw_line.trim();
        if !in_block {
            if t == "<<<DELEGATE>>>" {
                in_block = true;
            }
        } else if t == "<<<END_DELEGATE>>>" {
            let body = body_lines.join("\n").trim().to_string();
            return (!body.is_empty()).then_some(body);
        } else {
            body_lines.push(raw_line);
        }
    }
    None
}

fn model_and_effort(cfg: &AppConfig, agent: AgentKind) -> (String, String, String) {
    match agent {
        AgentKind::Gemini => (
            cfg.agy_bin.clone(),
            cfg.agy_model.clone(),
            cfg.agy_effort.clone(),
        ),
        AgentKind::Gpt => (
            cfg.codex_bin.clone(),
            cfg.codex_model.clone(),
            cfg.codex_effort.clone(),
        ),
    }
}

fn orch_roles_for(cfg: &AppConfig, agent: AgentKind, model: &str) -> (Option<String>, Option<String>) {
    if agent == AgentKind::Gemini && is_agy_orchestrator_model(model) {
        let (p, e) = cfg.agy_orchestrator_role_ids();
        (Some(p), Some(e))
    } else {
        (None, None)
    }
}

async fn run_single_phase(
    agent: AgentKind,
    opts: RunOptions,
    tx: &mpsc::UnboundedSender<OrchEvent>,
    cancel_rx: watch::Receiver<bool>,
) -> Result<(String, Option<String>), String> {
    let (btx, mut brx) = mpsc::unbounded_channel::<BackendEvent>();
    let (_stx, srx) = mpsc::unbounded_channel();
    let runner = tokio::spawn(run_agent_turn(agent, opts, btx, cancel_rx, srx));

    let mut final_text = String::new();
    let mut new_sid: Option<String> = None;
    let mut err_msg: Option<String> = None;

    while let Some(ev) = brx.recv().await {
        match &ev {
            BackendEvent::SessionId(_, sid) => new_sid = Some(sid.clone()),
            BackendEvent::Done { final_text: ft } => final_text = ft.clone(),
            BackendEvent::Error(e) => err_msg = Some(e.clone()),
            _ => {}
        }
        let _ = tx.send(OrchEvent::Backend(agent, ev));
    }

    let _ = runner.await;
    if let Some(e) = err_msg {
        return Err(e);
    }
    Ok((final_text, new_sid))
}

fn emit_orch_tasks(
    tx: &mpsc::UnboundedSender<OrchEvent>,
    confirm: bool,
    plan_st: TaskStatus,
    confirm_st: TaskStatus,
    exec_st: TaskStatus,
    rev_st: TaskStatus,
) {
    let mut steps = vec![TaskStep {
        title: "Планирование".to_string(),
        status: plan_st,
    }];
    if confirm {
        steps.push(TaskStep {
            title: "Подтверждение плана".to_string(),
            status: confirm_st,
        });
    }
    steps.push(TaskStep {
        title: "Выполнение".to_string(),
        status: exec_st,
    });
    steps.push(TaskStep {
        title: "Проверка".to_string(),
        status: rev_st,
    });
    let _ = tx.send(OrchEvent::TasksUpdated(steps));
}

/// Execute the bidirectional `Planner -> Worker -> Review` loop (bounded to protect quotas).
pub async fn run_orchestration(
    req: OrchRequest,
    tx: mpsc::UnboundedSender<OrchEvent>,
    cancel_rx: watch::Receiver<bool>,
) {
    let planner = req.direction.planner();
    let worker = req.direction.worker();
    let max_iters = req.config.max_orch_iterations.clamp(1, 5);

    let mut agy_sid = req.agy_session_id.clone();
    let mut codex_sid = req.codex_session_id.clone();

    let (p_bin, p_model, p_effort) = model_and_effort(&req.config, planner);
    let (w_bin, w_model, w_effort) = model_and_effort(&req.config, worker);

    // Phase 1: Planning (+ optional user revision loop)
    let mut current_task = req.user_task.clone();
    let mut delegated_task;
    let mut first_plan_pass = true;

    loop {
        if *cancel_rx.borrow() {
            let _ = tx.send(OrchEvent::Aborted("Отменено".into()));
            return;
        }

        emit_orch_tasks(
            &tx,
            req.config.confirm_orch_plan,
            TaskStatus::InProgress,
            TaskStatus::Pending,
            TaskStatus::Pending,
            TaskStatus::Pending,
        );
        let _ = tx.send(OrchEvent::StepStarted {
            from: planner,
            to: worker,
            phase: "План".to_string(),
            active_agent: planner,
            model: p_model.clone(),
        });

        let ctx_block = if first_plan_pass && !req.handoff_context.is_empty() {
            format!("{}\n\n", req.handoff_context)
        } else {
            String::new()
        };
        let phase_images = if first_plan_pass {
            req.images.clone()
        } else {
            Vec::new()
        };
        first_plan_pass = false;

        let planner_prompt = format!(
            "{ctx_block}Ты выступаешь Оркестратором ({}). Твой исполнитель — {} ({}).\n\
Составь краткий, чёткий план решения задачи пользователя и сформулируй конкретное задание для исполнителя.\n\
В конце ответа ОБЯЗАТЕЛЬНО добавь отдельный блок:\n\
<<<DELEGATE>>>\n\
[точное задание для исполнителя: какие файлы изучить/изменить, что проверить]\n\
<<<END_DELEGATE>>>\n\n\
Задача пользователя:\n{}",
            planner.label(),
            worker.label(),
            worker.cli_name(),
            current_task
        );

        let p_sid = match planner {
            AgentKind::Gemini => agy_sid.clone(),
            AgentKind::Gpt => codex_sid.clone(),
        };

        let (p_orch_planner, p_orch_executor) = orch_roles_for(&req.config, planner, &p_model);
        let p_res = run_single_phase(
            planner,
            RunOptions {
                bin_path: p_bin.clone(),
                workspace: req.workspace.clone(),
                model: p_model.clone(),
                effort: p_effort.clone(),
                safety: SafetyMode::Plan,
                session_id: p_sid,
                prompt: planner_prompt,
                images: phase_images,
                agy_orch_planner: p_orch_planner,
                agy_orch_executor: p_orch_executor,
            },
            &tx,
            cancel_rx.clone(),
        )
        .await;

        let (plan_out, maybe_sid) = match p_res {
            Ok(v) => v,
            Err(e) => {
                emit_orch_tasks(
                    &tx,
                    req.config.confirm_orch_plan,
                    TaskStatus::Failed,
                    TaskStatus::Pending,
                    TaskStatus::Pending,
                    TaskStatus::Pending,
                );
                let _ = tx.send(OrchEvent::Aborted(e));
                return;
            }
        };
        if let Some(sid) = maybe_sid {
            match planner {
                AgentKind::Gemini => agy_sid = Some(sid),
                AgentKind::Gpt => codex_sid = Some(sid),
            }
        }

        delegated_task = extract_delegate_block(&plan_out).unwrap_or_else(|| {
            format!(
                "Выполни задачу пользователя согласно плану оркестратора:\n{}\n\nПлан:\n{}",
                current_task,
                truncate_chars(&plan_out, 2500)
            )
        });

        if !req.config.confirm_orch_plan {
            break;
        }

        emit_orch_tasks(
            &tx,
            req.config.confirm_orch_plan,
            TaskStatus::Done,
            TaskStatus::InProgress,
            TaskStatus::Pending,
            TaskStatus::Pending,
        );
        let (resp_tx, resp_rx) = oneshot::channel();
        let _ = tx.send(OrchEvent::AwaitPlanConfirm {
            delegated_task: delegated_task.clone(),
            responder: resp_tx,
        });

        let mut confirm_rx = resp_rx;
        let mut cancel_watch = cancel_rx.clone();
        let decision = loop {
            tokio::select! {
                res = &mut confirm_rx => break res,
                changed = cancel_watch.changed() => {
                    if changed.is_ok() && *cancel_watch.borrow() {
                        break Ok(PlanDecision::Cancel);
                    }
                    if changed.is_err() {
                        break confirm_rx.await;
                    }
                }
            }
        };

        match decision {
            Ok(PlanDecision::Approve) => break,
            Ok(PlanDecision::Revise(note)) => {
                current_task.push_str(&format!("\n\nПравка пользователя к плану: {note}"));
                continue;
            }
            Ok(PlanDecision::Cancel) | Err(_) => {
                emit_orch_tasks(
                    &tx,
                    req.config.confirm_orch_plan,
                    TaskStatus::Done,
                    TaskStatus::Failed,
                    TaskStatus::Pending,
                    TaskStatus::Pending,
                );
                let _ = tx.send(OrchEvent::Aborted("Запуск отменён пользователем".into()));
                return;
            }
        }
    }

    // Phase 2 & 3: Bounded Execute -> Review loop
    for iter in 1..=max_iters {
        if *cancel_rx.borrow() {
            let _ = tx.send(OrchEvent::Aborted("Отменено".into()));
            return;
        }

        emit_orch_tasks(
            &tx,
            req.config.confirm_orch_plan,
            TaskStatus::Done,
            TaskStatus::Done,
            TaskStatus::InProgress,
            TaskStatus::Pending,
        );
        let _ = tx.send(OrchEvent::StepStarted {
            from: planner,
            to: worker,
            phase: format!("Исполнение #{iter}/{max_iters}"),
            active_agent: worker,
            model: w_model.clone(),
        });

        let w_sid = match worker {
            AgentKind::Gemini => agy_sid.clone(),
            AgentKind::Gpt => codex_sid.clone(),
        };

        let worker_ctx = if iter == 1 && !req.handoff_context.is_empty() {
            format!("{}\n\n", req.handoff_context)
        } else {
            String::new()
        };
        let worker_prompt = format!(
            "{worker_ctx}Ты Исполнитель ({}). Выполни задание от Оркестратора ({}) в проекте и кратко отчитайся о сделанных изменениях и проверках.\n\nЗадание:\n{}",
            worker.label(),
            planner.label(),
            delegated_task
        );

        let (w_orch_planner, w_orch_executor) = orch_roles_for(&req.config, worker, &w_model);
        let w_res = run_single_phase(
            worker,
            RunOptions {
                bin_path: w_bin.clone(),
                workspace: req.workspace.clone(),
                model: w_model.clone(),
                effort: w_effort.clone(),
                safety: req.safety,
                session_id: w_sid,
                prompt: worker_prompt,
                images: if iter == 1 { req.images.clone() } else { Vec::new() },
                agy_orch_planner: w_orch_planner,
                agy_orch_executor: w_orch_executor,
            },
            &tx,
            cancel_rx.clone(),
        )
        .await;

        let (worker_out, maybe_sid) = match w_res {
            Ok(v) => v,
            Err(e) => {
                emit_orch_tasks(
                    &tx,
                    req.config.confirm_orch_plan,
                    TaskStatus::Done,
                    TaskStatus::Done,
                    TaskStatus::Failed,
                    TaskStatus::Pending,
                );
                let _ = tx.send(OrchEvent::Aborted(e));
                return;
            }
        };
        if let Some(sid) = maybe_sid {
            match worker {
                AgentKind::Gemini => agy_sid = Some(sid),
                AgentKind::Gpt => codex_sid = Some(sid),
            }
        }

        if *cancel_rx.borrow() {
            let _ = tx.send(OrchEvent::Aborted("Отменено".into()));
            return;
        }

        // Planner review pass
        emit_orch_tasks(
            &tx,
            req.config.confirm_orch_plan,
            TaskStatus::Done,
            TaskStatus::Done,
            TaskStatus::Done,
            TaskStatus::InProgress,
        );
        let _ = tx.send(OrchEvent::StepStarted {
            from: worker,
            to: planner,
            phase: format!("Ревью #{iter}"),
            active_agent: planner,
            model: p_model.clone(),
        });

        let p_sid = match planner {
            AgentKind::Gemini => agy_sid.clone(),
            AgentKind::Gpt => codex_sid.clone(),
        };

        let can_retry = iter < max_iters;
        let review_instruction = if can_retry {
            "Если всё выполнено верно — подведи короткий итог для пользователя БЕЗ блока DELEGATE.\nЕсли нужны правки — укажи их в блоке <<<DELEGATE>>>...<<<END_DELEGATE>>>."
        } else {
            "Это финальное ревью (лимит итераций). Подведи краткий итог для пользователя и укажи, если что-то осталось доделать."
        };

        let review_prompt = format!(
            "Проверь отчёт исполнителя ({}) по исходной задаче:\n{}\n\nОтчёт исполнителя:\n{}\n\n{}",
            worker.label(),
            req.user_task,
            truncate_chars(&worker_out, 4500),
            review_instruction
        );

        let (r_orch_planner, r_orch_executor) = orch_roles_for(&req.config, planner, &p_model);
        let rev_res = run_single_phase(
            planner,
            RunOptions {
                bin_path: p_bin.clone(),
                workspace: req.workspace.clone(),
                model: p_model.clone(),
                effort: p_effort.clone(),
                safety: SafetyMode::Plan,
                session_id: p_sid,
                prompt: review_prompt,
                images: Vec::new(),
                agy_orch_planner: r_orch_planner,
                agy_orch_executor: r_orch_executor,
            },
            &tx,
            cancel_rx.clone(),
        )
        .await;

        let (rev_out, maybe_sid) = match rev_res {
            Ok(v) => v,
            Err(e) => {
                emit_orch_tasks(
                    &tx,
                    req.config.confirm_orch_plan,
                    TaskStatus::Done,
                    TaskStatus::Done,
                    TaskStatus::Done,
                    TaskStatus::Failed,
                );
                let _ = tx.send(OrchEvent::Aborted(e));
                return;
            }
        };
        if let Some(sid) = maybe_sid {
            match planner {
                AgentKind::Gemini => agy_sid = Some(sid),
                AgentKind::Gpt => codex_sid = Some(sid),
            }
        }

        if can_retry {
            if let Some(next_task) = extract_delegate_block(&rev_out) {
                delegated_task = next_task;
                continue;
            }
        }
        break;
    }

    emit_orch_tasks(
        &tx,
        req.config.confirm_orch_plan,
        TaskStatus::Done,
        TaskStatus::Done,
        TaskStatus::Done,
        TaskStatus::Done,
    );
    let _ = tx.send(OrchEvent::Finished);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_delegate_block() {
        let txt = "План:\n1. Сделать X\n<<<DELEGATE>>>\nОтредактируй main.rs\n<<<END_DELEGATE>>>\nГотово";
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
}
