use crate::store::split_agy_model_effort;
use std::{fs, path::Path};

pub(super) fn seed_agy_defaults(home: &Path) -> (String, String, String, String, String, String) {
    let mut agy_model = "gemini-4-neon-high".to_string();
    let mut agy_effort = "high".to_string();
    let mut planner_model = "gemini-4-neon".to_string();
    let mut planner_effort = "high".to_string();
    let mut executor_model = "gemini-4-hydrogen".to_string();
    let mut executor_effort = "high".to_string();

    let path = home.join(".gemini/antigravity-cli/settings.json");
    if let Ok(raw) = fs::read_to_string(path) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(m) = val.get("model").and_then(|v| v.as_str()) {
                let norm = normalize_agy_model(m);
                let (_, eff) = split_agy_model_effort(&norm);
                agy_effort = eff.unwrap_or_else(|| "high".to_string());
                agy_model = norm;
            }
            let explicit_planner = val
                .pointer("/orchestrator/planner")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(p) = explicit_planner {
                let (base, eff) = split_agy_model_effort(&normalize_agy_model(p));
                planner_model = base;
                planner_effort = eff.unwrap_or_else(|| "high".to_string());
            } else if agy_model == "gemini-pro-orchestrator" {
                planner_model = "gemini-4-carbon".to_string();
            }

            let explicit_executor = val
                .pointer("/orchestrator/executor")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(e) = explicit_executor {
                let (base, eff) = split_agy_model_effort(&normalize_agy_model(e));
                executor_model = base;
                executor_effort = eff.unwrap_or_else(|| "high".to_string());
            }
        }
    }
    (
        agy_model,
        agy_effort,
        planner_model,
        planner_effort,
        executor_model,
        executor_effort,
    )
}

/// Update `orchestrator.planner` and `orchestrator.executor` inside `settings.json` atomically,
/// resolving symlinks, preserving permissions, and leaving all unrelated keys intact.
pub(super) fn sync_agy_orchestrator_settings_at(
    path: &Path,
    planner_id: &str,
    executor_id: &str,
) -> std::io::Result<()> {
    let target = if path.exists() {
        fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    };

    let existing_perms = if target.exists() {
        Some(fs::metadata(&target)?.permissions())
    } else {
        None
    };

    let mut root: serde_json::Value = if target.exists() {
        let raw = fs::read_to_string(&target)?;
        match serde_json::from_str::<serde_json::Value>(&raw) {
            Ok(v) if v.is_object() => v,
            _ => return Ok(()),
        }
    } else {
        serde_json::json!({})
    };

    let Some(root_obj) = root.as_object_mut() else {
        return Ok(());
    };
    let orch_val = root_obj
        .entry("orchestrator".to_string())
        .or_insert_with(|| serde_json::json!({}));
    if !orch_val.is_object() {
        *orch_val = serde_json::json!({});
    }
    if let Some(orch_obj) = orch_val.as_object_mut() {
        orch_obj.insert("planner".to_string(), serde_json::json!(planner_id));
        orch_obj.insert("executor".to_string(), serde_json::json!(executor_id));
    }

    if let Some(parent) = target.parent() {
        crate::platform::ensure_private_dir(parent)?;
    }
    let tmp_name = format!(
        ".{}.{}.tmp",
        target
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("settings.json"),
        uuid::Uuid::new_v4()
    );
    let tmp = target.with_file_name(tmp_name);
    let body = serde_json::to_string_pretty(&root).map_err(std::io::Error::other)?;
    let write_res = {
        use std::io::Write;
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        if existing_perms.is_none() {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        opts.open(&tmp).and_then(|mut f| {
            f.write_all(format!("{body}\n").as_bytes())?;
            f.flush()
        })
    };
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if let Some(perms) = existing_perms {
        let _ = fs::set_permissions(&tmp, perms);
    }
    if let Err(e) = fs::rename(&tmp, &target) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

#[cfg(not(test))]
pub fn sync_agy_orchestrator_settings(planner_id: &str, executor_id: &str) {
    if let Some(home) = dirs::home_dir() {
        let path = home.join(".gemini/antigravity-cli/settings.json");
        let _ = sync_agy_orchestrator_settings_at(&path, planner_id, executor_id);
    }
}

#[cfg(test)]
pub fn sync_agy_orchestrator_settings(_planner_id: &str, _executor_id: &str) {}

fn normalize_agy_model(display_or_id: &str) -> String {
    match display_or_id {
        "Orchestrator (Neon)" => "gemini-pro-orchestrator-neon".to_string(),
        "Orchestrator (Carbon)" => "gemini-pro-orchestrator".to_string(),
        "Orchestrator (Argon)" => "gemini-pro-orchestrator-argon".to_string(),
        "Gemini 4 Neon (High)" => "gemini-4-neon-high".to_string(),
        "Gemini 4 Neon (Medium)" => "gemini-4-neon-medium".to_string(),
        other => other.to_string(),
    }
}

pub(super) fn seed_codex_defaults(home: &Path) -> (String, String) {
    let path = home.join(".codex/config.toml");
    if let Ok(raw) = fs::read_to_string(path) {
        if let Ok(val) = toml::from_str::<toml::Value>(&raw) {
            let model = val
                .get("model")
                .and_then(|v| v.as_str())
                .unwrap_or("gpt-6.2-sol")
                .to_string();
            let effort = val
                .get("model_reasoning_effort")
                .and_then(|v| v.as_str())
                .unwrap_or("high")
                .to_string();
            return (model, effort);
        }
    }
    ("gpt-6.2-sol".to_string(), "high".to_string())
}
