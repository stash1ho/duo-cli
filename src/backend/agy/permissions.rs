use super::SERVER;
use crate::backend::agy::tools::parse_acp_tool_summary;
use crate::backend::shared::rpc::write_rpc;
use crate::types::{AgentKind, BackendEvent, PermissionOption, PermissionRequest};
use serde_json::{json, Value};
use tokio::process::ChildStdin;
use tokio::sync::{mpsc, oneshot, watch};

pub(super) async fn permission_response(
    v: &Value,
    req_id: Value,
    tx: &mpsc::UnboundedSender<BackendEvent>,
    cancel_rx: &mut watch::Receiver<bool>,
    stdin: &mut ChildStdin,
    child: &mut tokio::process::Child,
) -> Option<Value> {
    let params = v.get("params").unwrap_or(&Value::Null);
    let tool_call = params.get("toolCall").unwrap_or(&Value::Null);
    let title = tool_call
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("tool")
        .to_string();
    let detail = parse_acp_tool_summary(tool_call);
    let mut options: Vec<PermissionOption> = params
        .get("options")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|o| {
                    let id = o.get("optionId").and_then(Value::as_str)?;
                    let label = o.get("name").and_then(Value::as_str).unwrap_or(id);
                    let kind = o.get("kind").and_then(Value::as_str).unwrap_or("");
                    Some(PermissionOption {
                        id: id.to_string(),
                        label: label.to_string(),
                        is_allow: kind.starts_with("allow") || id.eq_ignore_ascii_case("allow"),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    if options.is_empty() {
        options.push(PermissionOption {
            id: "allow".into(),
            label: "Allow".into(),
            is_allow: true,
        });
        options.push(PermissionOption {
            id: "deny".into(),
            label: "Deny".into(),
            is_allow: false,
        });
    }

    if *cancel_rx.borrow() {
        let _ = write_rpc(
            SERVER,
            stdin,
            &json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": { "outcome": { "outcome": "cancelled" } }
            }),
        )
        .await;
        let _ = child.kill().await;
        let _ = tx.send(BackendEvent::Error(
            "Остановлено пользователем (Esc)".to_string(),
        ));
        return None;
    }

    let (resp_tx, mut resp_rx) = oneshot::channel();
    let _ = tx.send(BackendEvent::RequestPermission(PermissionRequest {
        agent: AgentKind::Gemini,
        title,
        detail,
        options,
        responder: resp_tx,
    }));

    let decision = tokio::select! {
        r = &mut resp_rx => r.ok().flatten(),
        changed = cancel_rx.changed() => {
            if changed.is_ok() && *cancel_rx.borrow() {
                let _ = write_rpc(
                    SERVER,
                    stdin,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "result": { "outcome": { "outcome": "cancelled" } }
                    }),
                )
                .await;
                let _ = child.kill().await;
                let _ = tx.send(BackendEvent::Error("Остановлено пользователем (Esc)".to_string()));
                return None;
            }
            resp_rx.await.ok().flatten()
        }
    };

    let rpc_resp = match decision {
        Some(option_id) => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": { "outcome": { "outcome": "selected", "optionId": option_id } }
        }),
        None => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": { "outcome": { "outcome": "cancelled" } }
        }),
    };
    Some(rpc_resp)
}
