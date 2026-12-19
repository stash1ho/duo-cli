use crate::backend::RunOptions;
use crate::store::{
    is_agy_orchestrator_model, resolve_agy_orchestrator_acp_id, split_agy_model_effort,
    AGY_ORCHESTRATOR_MODEL_ID,
};
use crate::types::{
    truncate_chars, AgentKind, BackendEvent, PermissionOption, PermissionRequest, QuestionItem,
    QuestionOption, QuestionRequest, SafetyMode, SteerMessage, TaskStatus, TaskStep,
    ToolCallUpdate, ToolCategory, ToolStatus,
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{ChildStdin, Command};
use tokio::sync::{mpsc, oneshot, watch};

use super::shared::rpc::{collect_stderr, write_rpc};
const SERVER: &str = "agy acp";
mod state;
use state::*;
mod parsing;
use parsing::*;
mod tools;
use tools::*;
mod protocol;
use protocol::*;
mod permissions;
use permissions::*;
mod setup;
use setup::*;
mod runner;
pub use runner::*;
#[cfg(test)]
mod tests;
