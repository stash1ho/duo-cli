use super::SERVER;
use crate::backend::codex::parsing::{
    format_user_input_rpc_response, parse_codex_user_input_questions,
};
use crate::backend::shared::rpc::{request_ui_response, RpcUiCtx};
use crate::types::{
    truncate_chars, AgentKind, BackendEvent, PermissionOption, PermissionRequest, QuestionRequest,
};
use serde_json::{json, Value};
use tokio::process::ChildStdin;
use tokio::sync::{mpsc, watch};

pub(super) async fn server_response(
    v: &Value,
    req_id: Value,
    method: &str,
    tx: &mpsc::UnboundedSender<BackendEvent>,
    cancel_rx: &mut watch::Receiver<bool>,
    stdin: &mut ChildStdin,
    child: &mut tokio::process::Child,
) -> Option<Value> {
    let params = v.get("params").unwrap_or(&Value::Null);
    let rpc_resp = match method {
        "item/commandExecution/requestApproval" | "execCommandApproval" => {
            let cmd_str = params
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("команда");
            let reason = params.get("reason").and_then(Value::as_str).unwrap_or("");
            let detail = if reason.is_empty() {
                format!("$ {}", truncate_chars(cmd_str, 80))
            } else {
                format!(
                    "$ {} — {}",
                    truncate_chars(cmd_str, 55),
                    truncate_chars(reason, 45)
                )
            };
            let approval = Approval {
                title: "Выполнить команду Codex",
                detail,
                allow: "Разрешить",
                session: "Разрешить на сессию",
            };
            let chosen =
                await_permission_from_ui(tx, cancel_rx, stdin, &req_id, child, approval).await?;
            json!({"jsonrpc":"2.0","id":req_id,"result":{"decision":chosen}})
        }
        "item/fileChange/requestApproval" | "applyPatchApproval" => {
            let reason = params
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("Изменение файлов в проекте");
            let approval = Approval {
                title: "Изменить файлы (Codex)",
                detail: truncate_chars(reason, 90),
                allow: "Принять правки",
                session: "Принять на сессию",
            };
            let chosen =
                await_permission_from_ui(tx, cancel_rx, stdin, &req_id, child, approval).await?;
            json!({"jsonrpc":"2.0","id":req_id,"result":{"decision":chosen}})
        }
        "item/tool/requestUserInput" => {
            let questions = parse_codex_user_input_questions(params);
            if questions.is_empty() {
                json!({ "jsonrpc": "2.0", "id": req_id, "result": { "answers": {} } })
            } else {
                let cancel_rpc =
                    json!({ "jsonrpc": "2.0", "id": req_id, "result": { "answers": {} } });
                let answers = request_ui_response(
                    RpcUiCtx {
                        server: SERVER,
                        tx,
                        cancel_rx,
                        stdin,
                        child,
                    },
                    cancel_rpc,
                    |resp_tx| {
                        BackendEvent::RequestQuestion(QuestionRequest {
                            agent: AgentKind::Gpt,
                            questions,
                            responder: Some(resp_tx),
                        })
                    },
                )
                .await?;
                json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "result": format_user_input_rpc_response(answers)
                })
            }
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "error": { "code": -32601, "message": format!("Unsupported method: {method}") }
        }),
    };

    Some(rpc_resp)
}

struct Approval {
    title: &'static str,
    detail: String,
    allow: &'static str,
    session: &'static str,
}

async fn await_permission_from_ui(
    tx: &mpsc::UnboundedSender<BackendEvent>,
    cancel_rx: &mut watch::Receiver<bool>,
    stdin: &mut ChildStdin,
    req_id: &Value,
    child: &mut tokio::process::Child,
    approval: Approval,
) -> Option<String> {
    let Approval {
        title,
        detail,
        allow,
        session,
    } = approval;
    let options = vec![
        PermissionOption {
            id: "accept".into(),
            label: allow.into(),
            is_allow: true,
        },
        PermissionOption {
            id: "acceptForSession".into(),
            label: session.into(),
            is_allow: true,
        },
        PermissionOption {
            id: "decline".into(),
            label: "Отклонить".into(),
            is_allow: false,
        },
        PermissionOption {
            id: "cancel".into(),
            label: "Отменить ход".into(),
            is_allow: false,
        },
    ];

    let cancel_rpc = json!({ "jsonrpc": "2.0", "id": req_id, "result": { "decision": "cancel" } });
    let chosen = request_ui_response(
        RpcUiCtx {
            server: SERVER,
            tx,
            cancel_rx,
            stdin,
            child,
        },
        cancel_rpc,
        |responder| {
            BackendEvent::RequestPermission(PermissionRequest {
                agent: AgentKind::Gpt,
                title: title.to_string(),
                detail,
                options,
                responder,
            })
        },
    )
    .await?;

    Some(chosen.unwrap_or_else(|| "decline".to_string()))
}
