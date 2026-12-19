use super::{OrchEvent, OrchRequest, PlanDecision};
use crate::backend::RunOptions;
use crate::config::AppConfig;
use crate::store::is_agy_orchestrator_model;
use crate::types::{AgentKind, BackendEvent, SafetyMode, TaskStatus, TaskStep};
use tokio::sync::{mpsc, oneshot, watch};

pub(super) fn model_and_effort(cfg: &AppConfig, agent: AgentKind) -> (&str, &str, &str) {
    match agent {
        AgentKind::Gemini => (&cfg.agy_bin, &cfg.agy_model, &cfg.agy_effort),
        AgentKind::Gpt => (&cfg.codex_bin, &cfg.codex_model, &cfg.codex_effort),
    }
}

fn orch_roles_for(
    cfg: &AppConfig,
    agent: AgentKind,
    model: &str,
) -> (Option<String>, Option<String>) {
    if agent == AgentKind::Gemini && is_agy_orchestrator_model(model) {
        let (p, e) = cfg.agy_orchestrator_role_ids();
        (Some(p), Some(e))
    } else {
        (None, None)
    }
}

pub(super) struct Phases<'a, B> {
    pub req: &'a OrchRequest,
    pub tx: &'a mpsc::UnboundedSender<OrchEvent>,
    pub cancel_rx: &'a watch::Receiver<bool>,
    pub backend: B,
    pub agy_sid: Option<String>,
    pub codex_sid: Option<String>,
}

impl<B> Phases<'_, B>
where
    B: FnMut(
        AgentKind,
        RunOptions,
        mpsc::UnboundedSender<BackendEvent>,
        watch::Receiver<bool>,
        mpsc::UnboundedReceiver<crate::types::SteerMessage>,
    ) -> tokio::task::JoinHandle<()>,
{
    pub(super) async fn run(
        &mut self,
        agent: AgentKind,
        safety: SafetyMode,
        prompt: String,
        images: Vec<String>,
    ) -> Result<String, String> {
        let (bin_path, model, effort) = model_and_effort(&self.req.config, agent);
        let (agy_orch_planner, agy_orch_executor) = orch_roles_for(&self.req.config, agent, model);
        let session = match agent {
            AgentKind::Gemini => &mut self.agy_sid,
            AgentKind::Gpt => &mut self.codex_sid,
        };
        let opts = RunOptions {
            bin_path: bin_path.to_owned(),
            workspace: self.req.workspace.clone(),
            model: model.to_owned(),
            effort: effort.to_owned(),
            safety,
            session_id: session.clone(),
            prompt,
            images,
            agy_orch_planner,
            agy_orch_executor,
        };
        let tx = self.tx;
        let (btx, mut brx) = mpsc::unbounded_channel::<BackendEvent>();
        let (_stx, srx) = mpsc::unbounded_channel();
        let runner = (self.backend)(agent, opts, btx, self.cancel_rx.clone(), srx);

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
        if new_sid.is_some() {
            *session = new_sid;
        }
        Ok(final_text)
    }
}
pub(super) fn emit_orch_tasks(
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

pub(super) async fn confirm_plan(
    tx: &mpsc::UnboundedSender<OrchEvent>,
    cancel_rx: &watch::Receiver<bool>,
    delegated_task: &str,
) -> Result<PlanDecision, oneshot::error::RecvError> {
    if *cancel_rx.borrow() {
        return Ok(PlanDecision::Cancel);
    }
    let (resp_tx, resp_rx) = oneshot::channel();
    let _ = tx.send(OrchEvent::AwaitPlanConfirm {
        delegated_task: delegated_task.to_owned(),
        responder: resp_tx,
    });

    let mut confirm_rx = resp_rx;
    let mut cancel_watch = cancel_rx.clone();
    loop {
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
    }
}
