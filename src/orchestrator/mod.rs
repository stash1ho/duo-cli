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

mod delegation;
mod phases;
mod runner;
use delegation::extract_delegate_block;
use runner::run_with_backend;
#[cfg(test)]
mod tests;

/// Execute the bidirectional `Planner -> Worker -> Review` loop (bounded to protect quotas).
pub async fn run_orchestration(
    req: OrchRequest,
    tx: mpsc::UnboundedSender<OrchEvent>,
    cancel_rx: watch::Receiver<bool>,
) {
    run_with_backend(req, tx, cancel_rx, |agent, opts, events, cancel, steer| {
        tokio::spawn(run_agent_turn(agent, opts, events, cancel, steer))
    })
    .await;
}
