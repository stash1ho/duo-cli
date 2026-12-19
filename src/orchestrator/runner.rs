use super::delegation::planned_task;
use super::phases::{confirm_plan, emit_orch_tasks, model_and_effort, Phases};
use super::{extract_delegate_block, OrchEvent, OrchRequest, PlanDecision};
use crate::backend::RunOptions;
use crate::types::{truncate_chars, AgentKind, BackendEvent, SafetyMode, TaskStatus};
use tokio::sync::{mpsc, watch};

pub(super) async fn run_with_backend<B>(
    req: OrchRequest,
    tx: mpsc::UnboundedSender<OrchEvent>,
    cancel_rx: watch::Receiver<bool>,
    backend: B,
) where
    B: FnMut(
        AgentKind,
        RunOptions,
        mpsc::UnboundedSender<BackendEvent>,
        watch::Receiver<bool>,
        mpsc::UnboundedReceiver<crate::types::SteerMessage>,
    ) -> tokio::task::JoinHandle<()>,
{
    let planner = req.direction.planner();
    let worker = req.direction.worker();
    let max_iters = req.config.max_orch_iterations.clamp(1, 5);

    let mut phases = Phases {
        req: &req,
        tx: &tx,
        cancel_rx: &cancel_rx,
        backend,
        agy_sid: req.agy_session_id.clone(),
        codex_sid: req.codex_session_id.clone(),
    };
    let Some(mut delegated_task) = plan(&mut phases).await else {
        return;
    };
    let (_, p_model, _) = model_and_effort(&req.config, planner);
    let (_, w_model, _) = model_and_effort(&req.config, worker);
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
            model: w_model.to_owned(),
        });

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

        let w_res = phases
            .run(
                worker,
                req.safety,
                worker_prompt,
                if iter == 1 {
                    req.images.clone()
                } else {
                    Vec::new()
                },
            )
            .await;
        let worker_out = match w_res {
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
            model: p_model.to_owned(),
        });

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

        let rev_res = phases
            .run(planner, SafetyMode::Plan, review_prompt, Vec::new())
            .await;
        let rev_out = match rev_res {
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

async fn plan<B>(phases: &mut Phases<'_, B>) -> Option<String>
where
    B: FnMut(
        AgentKind,
        RunOptions,
        mpsc::UnboundedSender<BackendEvent>,
        watch::Receiver<bool>,
        mpsc::UnboundedReceiver<crate::types::SteerMessage>,
    ) -> tokio::task::JoinHandle<()>,
{
    let req = phases.req;
    let tx = phases.tx;
    let cancel_rx = phases.cancel_rx;
    let planner = req.direction.planner();
    let worker = req.direction.worker();

    let (_, p_model, _) = model_and_effort(&req.config, planner);
    // Phase 1: Planning (+ optional user revision loop)
    let mut current_task = req.user_task.clone();
    let mut delegated_task;
    let mut first_plan_pass = true;

    loop {
        if *cancel_rx.borrow() {
            let _ = tx.send(OrchEvent::Aborted("Отменено".into()));
            return None;
        }

        emit_orch_tasks(
            tx,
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
            model: p_model.to_owned(),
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

        let p_res = phases
            .run(planner, SafetyMode::Plan, planner_prompt, phase_images)
            .await;
        let plan_out = match p_res {
            Ok(v) => v,
            Err(e) => {
                emit_orch_tasks(
                    tx,
                    req.config.confirm_orch_plan,
                    TaskStatus::Failed,
                    TaskStatus::Pending,
                    TaskStatus::Pending,
                    TaskStatus::Pending,
                );
                let _ = tx.send(OrchEvent::Aborted(e));
                return None;
            }
        };

        delegated_task = planned_task(&plan_out, &current_task);
        if !req.config.confirm_orch_plan {
            break;
        }

        emit_orch_tasks(
            tx,
            req.config.confirm_orch_plan,
            TaskStatus::Done,
            TaskStatus::InProgress,
            TaskStatus::Pending,
            TaskStatus::Pending,
        );

        let decision = confirm_plan(tx, cancel_rx, &delegated_task).await;
        match decision {
            Ok(PlanDecision::Approve) => break,
            Ok(PlanDecision::Revise(note)) => {
                current_task.push_str(&format!("\n\nПравка пользователя к плану: {note}"));
                continue;
            }
            Ok(PlanDecision::Cancel) | Err(_) => {
                emit_orch_tasks(
                    tx,
                    req.config.confirm_orch_plan,
                    TaskStatus::Done,
                    TaskStatus::Failed,
                    TaskStatus::Pending,
                    TaskStatus::Pending,
                );
                let _ = tx.send(OrchEvent::Aborted("Запуск отменён пользователем".into()));
                return None;
            }
        }
    }
    Some(delegated_task)
}
