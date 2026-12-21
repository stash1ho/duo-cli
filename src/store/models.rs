use crate::platform::run_command_bounded;
use crate::types::ModelOption;
use serde_json::Value;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::time::Duration;

/// Load selectable Codex models from `~/.codex/models_cache.json`.
pub(crate) fn load_codex_models() -> Vec<ModelOption> {
    let Some(home) = dirs::home_dir() else {
        return fallback_codex_models();
    };
    let path = home.join(".codex/models_cache.json");
    let Ok(raw) = fs::read_to_string(path) else {
        return fallback_codex_models();
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return fallback_codex_models();
    };
    let Some(arr) = val.get("models").and_then(|v| v.as_array()) else {
        return fallback_codex_models();
    };
    let mut models = Vec::new();
    for item in arr {
        let vis = item
            .get("visibility")
            .and_then(|v| v.as_str())
            .unwrap_or("list");
        if vis != "list" {
            continue;
        }
        let Some(slug) = item.get("slug").and_then(|v| v.as_str()) else {
            continue;
        };
        let display = item
            .get("display_name")
            .and_then(|v| v.as_str())
            .unwrap_or(slug)
            .to_string();
        let default_effort = item
            .get("default_reasoning_level")
            .and_then(|v| v.as_str())
            .unwrap_or("high")
            .to_string();
        let efforts: Vec<String> = item
            .get("supported_reasoning_levels")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|e| e.get("effort").and_then(|s| s.as_str()).map(String::from))
                    .collect()
            })
            .filter(|v: &Vec<String>| !v.is_empty())
            .unwrap_or_else(|| {
                vec![
                    "low".to_string(),
                    "medium".to_string(),
                    "high".to_string(),
                    "xhigh".to_string(),
                ]
            });
        models.push(ModelOption {
            id: slug.to_string(),
            display_name: display,
            efforts,
            default_effort,
        });
    }
    if models.is_empty() {
        fallback_codex_models()
    } else {
        models
    }
}

fn fallback_codex_models() -> Vec<ModelOption> {
    vec![
        ModelOption {
            id: "gpt-6.2-sol".into(),
            display_name: "GPT-6.2-Sol".into(),
            efforts: vec![
                "low".into(),
                "medium".into(),
                "high".into(),
                "xhigh".into(),
                "max".into(),
            ],
            default_effort: "high".into(),
        },
        ModelOption {
            id: "gpt-6.2-astra".into(),
            display_name: "GPT-6.2-Astra".into(),
            efforts: vec![
                "low".into(),
                "medium".into(),
                "high".into(),
                "xhigh".into(),
                "max".into(),
            ],
            default_effort: "high".into(),
        },
    ]
}

/// Load selectable AGY models via `agy models` (with safe fallback).
pub(crate) async fn load_agy_models(agy_bin: &str) -> Vec<ModelOption> {
    if let Ok(out) = run_command_bounded(
        OsStr::new(agy_bin),
        &["models"],
        None,
        Duration::from_secs(10),
        1024 * 1024,
        true,
    )
    .await
    {
        if out.status.success() && !out.truncated {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let parsed = parse_agy_models_output(&stdout);
            if !parsed.is_empty() {
                return parsed;
            }
        }
    }
    fallback_agy_models()
}

pub(crate) const AGY_ORCHESTRATOR_MODEL_ID: &str = "orchestrator";
const AGY_EFFORT_ORDER: &[&str] = &["low", "medium", "high", "xhigh", "max"];

/// Return true if `model_id` (or display string) selects AGY's Orchestrator bundle.
pub(crate) fn is_agy_orchestrator_model(model_id: &str) -> bool {
    let lower = model_id.trim().to_ascii_lowercase();
    lower == AGY_ORCHESTRATOR_MODEL_ID
        || lower == "gemini-pro-orchestrator"
        || lower.starts_with("gemini-pro-orchestrator-")
        || lower.starts_with("orchestrator (")
}

/// Resolve an AGY ACP `model` ID matching the selected Orchestrator Planner family.
pub(crate) fn resolve_agy_orchestrator_acp_id(planner_base: &str) -> &'static str {
    let lower = planner_base.trim().to_ascii_lowercase();
    if lower.starts_with("gemini-4-carbon") {
        "gemini-pro-orchestrator"
    } else if lower.starts_with("gemini-4-argon") {
        "gemini-pro-orchestrator-argon"
    } else {
        "gemini-pro-orchestrator-neon"
    }
}

/// Default thinking effort for AGY models and Orchestrator sub-roles (`high` if available, else highest).
pub(crate) fn default_agy_role_effort(efforts: &[String]) -> String {
    if efforts.iter().any(|e| e == "high") {
        "high".to_string()
    } else {
        efforts.last().cloned().unwrap_or_default()
    }
}

/// Split trailing effort suffix (`-low`, `-medium`, `-high`, `-xhigh`, `-max`) from an AGY model ID.
pub(crate) fn split_agy_model_effort(model_id: &str) -> (String, Option<String>) {
    for eff in AGY_EFFORT_ORDER {
        let suffix = format!("-{eff}");
        if let Some(base) = model_id.strip_suffix(&suffix) {
            if !base.is_empty() {
                return (base.to_string(), Some((*eff).to_string()));
            }
        }
    }
    (model_id.to_string(), None)
}

/// Compose the full AGY model ID from base ID and effort (when the model supports efforts).
pub(crate) fn compose_agy_model_id(base_id: &str, effort: &str, has_efforts: bool) -> String {
    if has_efforts && !effort.trim().is_empty() {
        format!("{base_id}-{effort}")
    } else {
        base_id.to_string()
    }
}

fn strip_display_effort_suffix(display: &str) -> String {
    for tag in [" (Low)", " (Medium)", " (High)", " (XHigh)", " (Max)"] {
        if let Some(stripped) = display.strip_suffix(tag) {
            return stripped.trim().to_string();
        }
    }
    display.trim().to_string()
}

pub(super) fn parse_agy_models_output(raw: &str) -> Vec<ModelOption> {
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, ModelOption> = HashMap::new();

    for raw_line in raw.lines() {
        let line = raw_line.rsplit('\r').next().unwrap_or(raw_line);
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("Fetching") {
            continue;
        }
        let (id, display) = match trimmed.split_once(char::is_whitespace) {
            Some((left, right)) => {
                let l = left.trim();
                let r = right.trim();
                (l, if r.is_empty() { l } else { r })
            }
            None => (trimmed, trimmed),
        };
        if id.is_empty() {
            continue;
        }

        if is_agy_orchestrator_model(id) {
            groups
                .entry(AGY_ORCHESTRATOR_MODEL_ID.to_string())
                .or_insert_with(|| {
                    order.push(AGY_ORCHESTRATOR_MODEL_ID.to_string());
                    ModelOption {
                        id: AGY_ORCHESTRATOR_MODEL_ID.to_string(),
                        display_name: "Orchestrator".to_string(),
                        efforts: Vec::new(),
                        default_effort: String::new(),
                    }
                });
            continue;
        }

        let (base_id, maybe_eff) = split_agy_model_effort(id);
        let entry = groups.entry(base_id.clone()).or_insert_with(|| {
            order.push(base_id.clone());
            let clean_display = if maybe_eff.is_some() {
                strip_display_effort_suffix(display)
            } else {
                display.to_string()
            };
            ModelOption {
                id: base_id.clone(),
                display_name: clean_display,
                efforts: Vec::new(),
                default_effort: String::new(),
            }
        });

        if let Some(eff) = maybe_eff {
            if !entry.efforts.contains(&eff) {
                entry.efforts.push(eff);
            }
        }
    }

    let mut out = Vec::with_capacity(order.len());
    for base_id in order {
        if let Some(mut m) = groups.remove(&base_id) {
            m.efforts.sort_by_key(|e| {
                AGY_EFFORT_ORDER
                    .iter()
                    .position(|x| x == e)
                    .unwrap_or(usize::MAX)
            });
            if !m.efforts.is_empty() {
                m.default_effort = default_agy_role_effort(&m.efforts);
            }
            out.push(m);
        }
    }
    out
}

pub(crate) fn fallback_agy_models() -> Vec<ModelOption> {
    let gem_effs = vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()];
    let claude_effs = vec!["low".into(), "medium".into(), "high".into()];
    vec![
        ModelOption {
            id: "gemini-4-neon".into(),
            display_name: "Gemini 4 Neon".into(),
            efforts: gem_effs.clone(),
            default_effort: "high".into(),
        },
        ModelOption {
            id: "gemini-4-carbon".into(),
            display_name: "Gemini 4 Carbon".into(),
            efforts: vec!["low".into(), "medium".into(), "high".into()],
            default_effort: "high".into(),
        },
        ModelOption {
            id: "gemini-4-hydrogen".into(),
            display_name: "Gemini 4 Hydrogen".into(),
            efforts: gem_effs,
            default_effort: "high".into(),
        },
        ModelOption {
            id: AGY_ORCHESTRATOR_MODEL_ID.into(),
            display_name: "Orchestrator".into(),
            efforts: Vec::new(),
            default_effort: String::new(),
        },
        ModelOption {
            id: "claude-opus-5-5".into(),
            display_name: "Claude Opus 5.5".into(),
            efforts: claude_effs.clone(),
            default_effort: "high".into(),
        },
        ModelOption {
            id: "claude-sonnet-5-5".into(),
            display_name: "Claude Sonnet 5.5".into(),
            efforts: claude_effs,
            default_effort: "high".into(),
        },
    ]
}
