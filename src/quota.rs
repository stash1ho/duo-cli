use crate::types::QuotaInfo;
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use tokio::process::Command;

/// Parsed remaining percentage quotas from `agy usage --json`.
#[derive(Debug, Clone, Default)]
pub struct AgyQuotaSnapshot {
    pub gemini_5h_rem: Option<f64>,
    pub gemini_5h_reset: Option<i64>,
    pub gemini_7d_rem: Option<f64>,
    pub gemini_7d_reset: Option<i64>,
    pub claude_5h_rem: Option<f64>,
    pub claude_5h_reset: Option<i64>,
    pub claude_7d_rem: Option<f64>,
    pub claude_7d_reset: Option<i64>,
}

pub fn apply_agy_quota(info: &mut QuotaInfo, snap: AgyQuotaSnapshot) {
    info.agy_gemini_5h_rem = snap.gemini_5h_rem;
    info.agy_gemini_5h_reset = snap.gemini_5h_reset;
    info.agy_gemini_7d_rem = snap.gemini_7d_rem;
    info.agy_gemini_7d_reset = snap.gemini_7d_reset;
    info.agy_claude_5h_rem = snap.claude_5h_rem;
    info.agy_claude_5h_reset = snap.claude_5h_reset;
    info.agy_claude_7d_rem = snap.claude_7d_rem;
    info.agy_claude_7d_reset = snap.claude_7d_reset;
    if snap.gemini_5h_rem.is_some_and(|r| r > 0.0) && info.agy_status == "LIMIT" {
        info.agy_status.clear();
    }
}

/// Parse `agy usage --json` output into `AgyQuotaSnapshot`.
pub fn parse_agy_usage_json(raw: &str) -> Option<AgyQuotaSnapshot> {
    let v: Value = serde_json::from_str(raw.trim()).ok()?;
    let groups = v.pointer("/command/data/groups")?.as_array()?;
    let mut snap = AgyQuotaSnapshot::default();
    let mut found_any = false;

    for g in groups {
        let Some(buckets) = g.get("buckets").and_then(|b| b.as_array()) else {
            continue;
        };
        for b in buckets {
            let id = b.get("id").and_then(|s| s.as_str()).unwrap_or("");
            let rem = b
                .get("remaining_fraction")
                .and_then(|f| f.as_f64())
                .map(|f| (f * 100.0).clamp(0.0, 100.0));
            let reset = b
                .get("reset_time")
                .and_then(|s| s.as_str())
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.timestamp())
                .filter(|&ts| ts > 0);

            match id {
                "gemini-5h" => {
                    snap.gemini_5h_rem = rem;
                    snap.gemini_5h_reset = reset;
                    found_any = true;
                }
                "gemini-weekly" => {
                    snap.gemini_7d_rem = rem;
                    snap.gemini_7d_reset = reset;
                    found_any = true;
                }
                "3p-5h" => {
                    snap.claude_5h_rem = rem;
                    snap.claude_5h_reset = reset;
                    found_any = true;
                }
                "3p-weekly" => {
                    snap.claude_7d_rem = rem;
                    snap.claude_7d_reset = reset;
                    found_any = true;
                }
                _ => {}
            }
        }
    }

    if found_any {
        Some(snap)
    } else {
        None
    }
}

/// Parsed Codex rate-limit telemetry read from local rollout JSONL logs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CodexDiskQuota {
    pub codex_5h_used: Option<f64>,
    pub codex_5h_reset: Option<i64>,
    pub codex_7d_used: Option<f64>,
    pub codex_7d_reset: Option<i64>,
    pub codex_plan: Option<String>,
    pub updated_at: Option<String>,
}

/// Disk-derived quota snapshot merged selectively into live `QuotaInfo`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DiskQuotaSnapshot {
    pub codex: Option<CodexDiskQuota>,
    pub agy_5h_tokens: u64,
    pub agy_5h_turns: u64,
    pub agy_7d_tokens: u64,
    pub agy_7d_turns: u64,
    pub agy_5h_gemini_tokens: u64,
    pub agy_5h_claude_tokens: u64,
    pub agy_7d_gemini_tokens: u64,
    pub agy_7d_claude_tokens: u64,
}

/// Fetch official AGY account quota via `agy usage --json`.
pub async fn fetch_agy_usage(agy_bin: &str) -> Option<AgyQuotaSnapshot> {
    let mut cmd = Command::new(agy_bin);
    cmd.args(["usage", "--json"]).kill_on_drop(true);
    let out = tokio::time::timeout(std::time::Duration::from_secs(8), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_agy_usage_json(&stdout)
}

/// Clear expired Codex and AGY quota reset windows so stale percentages reset cleanly.
pub fn clear_expired_resets(info: &mut QuotaInfo, now_ts: i64) {
    if info.codex_5h_reset.is_some_and(|r| r <= now_ts) {
        info.codex_5h_used = Some(0.0);
        info.codex_5h_reset = None;
    }
    if info.codex_7d_reset.is_some_and(|r| r <= now_ts) {
        info.codex_7d_used = Some(0.0);
        info.codex_7d_reset = None;
    }
    if info.agy_gemini_5h_reset.is_some_and(|r| r <= now_ts) {
        info.agy_gemini_5h_reset = None;
    }
    if info.agy_gemini_7d_reset.is_some_and(|r| r <= now_ts) {
        info.agy_gemini_7d_reset = None;
    }
    if info.agy_claude_5h_reset.is_some_and(|r| r <= now_ts) {
        info.agy_claude_5h_reset = None;
    }
    if info.agy_claude_7d_reset.is_some_and(|r| r <= now_ts) {
        info.agy_claude_7d_reset = None;
    }
}

/// Read disk-backed Codex 5h/7d rate-limit telemetry and AGY 5h/7d local usage windows.
pub fn load_disk_quotas() -> DiskQuotaSnapshot {
    let codex_info = load_codex_quota(&QuotaInfo::default());
    let codex = if codex_info.codex_5h_used.is_some()
        || codex_info.codex_7d_used.is_some()
        || codex_info.codex_plan.is_some()
        || codex_info.updated_at.is_some()
    {
        Some(CodexDiskQuota {
            codex_5h_used: codex_info.codex_5h_used,
            codex_5h_reset: codex_info.codex_5h_reset,
            codex_7d_used: codex_info.codex_7d_used,
            codex_7d_reset: codex_info.codex_7d_reset,
            codex_plan: codex_info.codex_plan,
            updated_at: codex_info.updated_at,
        })
    } else {
        None
    };

    let mut agy_info = QuotaInfo::default();
    load_agy_usage_windows(&mut agy_info);
    DiskQuotaSnapshot {
        codex,
        agy_5h_tokens: agy_info.agy_5h_tokens,
        agy_5h_turns: agy_info.agy_5h_turns,
        agy_7d_tokens: agy_info.agy_7d_tokens,
        agy_7d_turns: agy_info.agy_7d_turns,
        agy_5h_gemini_tokens: agy_info.agy_5h_gemini_tokens,
        agy_5h_claude_tokens: agy_info.agy_5h_claude_tokens,
        agy_7d_gemini_tokens: agy_info.agy_7d_gemini_tokens,
        agy_7d_claude_tokens: agy_info.agy_7d_claude_tokens,
    }
}

/// Selectively merge a disk-derived quota snapshot into `info` without clobbering newer live fields.
pub fn apply_disk_quota(info: &mut QuotaInfo, snap: DiskQuotaSnapshot, now_ts: i64) {
    info.agy_5h_tokens = snap.agy_5h_tokens;
    info.agy_5h_turns = snap.agy_5h_turns;
    info.agy_7d_tokens = snap.agy_7d_tokens;
    info.agy_7d_turns = snap.agy_7d_turns;
    info.agy_5h_gemini_tokens = snap.agy_5h_gemini_tokens;
    info.agy_5h_claude_tokens = snap.agy_5h_claude_tokens;
    info.agy_7d_gemini_tokens = snap.agy_7d_gemini_tokens;
    info.agy_7d_claude_tokens = snap.agy_7d_claude_tokens;

    if let Some(codex) = snap.codex {
        let cur_dt = info
            .updated_at
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok());
        let disk_dt = codex
            .updated_at
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok());
        let apply_limits = (info.codex_5h_used.is_none() && info.codex_7d_used.is_none())
            || info.updated_at.is_none()
            || matches!((disk_dt, cur_dt), (Some(d), Some(c)) if d >= c);

        if apply_limits {
            info.codex_5h_used = codex.codex_5h_used;
            info.codex_5h_reset = codex.codex_5h_reset;
            info.codex_7d_used = codex.codex_7d_used;
            info.codex_7d_reset = codex.codex_7d_reset;
            info.codex_plan = codex.codex_plan;
            info.updated_at = codex.updated_at;
        } else if codex.codex_plan.is_some() && info.codex_plan.is_none() {
            info.codex_plan = codex.codex_plan;
        }
    }

    clear_expired_resets(info, now_ts);
}

/// Refresh Codex 5h/7d rate-limit telemetry from the newest session JSONL logs.
pub fn load_codex_quota(prev: &QuotaInfo) -> QuotaInfo {
    let mut info = prev.clone();
    let Some(home) = dirs::home_dir() else {
        return info;
    };
    let sessions_root = home.join(".codex/sessions");
    if !sessions_root.exists() {
        return info;
    }

    let mut files = Vec::new();
    collect_recent_jsonl(&sessions_root, &mut files);
    let mut with_mtime: Vec<(std::time::SystemTime, PathBuf)> = files
        .into_iter()
        .map(|p| {
            let mtime = fs::metadata(&p)
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            (mtime, p)
        })
        .collect();
    with_mtime.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    // Inspect up to the 6 newest session files by mtime.
    for (_, path) in with_mtime.into_iter().take(6) {
        if let Ok(content) = fs::read_to_string(&path) {
            if let Some(parsed) = parse_codex_quota_from_jsonl(&content) {
                info.codex_5h_used = parsed.codex_5h_used;
                info.codex_5h_reset = parsed.codex_5h_reset;
                info.codex_7d_used = parsed.codex_7d_used;
                info.codex_7d_reset = parsed.codex_7d_reset;
                info.codex_plan = parsed.codex_plan;
                info.updated_at = parsed.updated_at;
                return info;
            }
        }
    }
    info
}

/// Aggregate AGY 5-hour and 7-day rolling usage from local transcript JSONL logs.
pub fn load_agy_usage_windows(info: &mut QuotaInfo) {
    info.agy_5h_tokens = 0;
    info.agy_5h_turns = 0;
    info.agy_7d_tokens = 0;
    info.agy_7d_turns = 0;
    info.agy_5h_gemini_tokens = 0;
    info.agy_5h_claude_tokens = 0;
    info.agy_7d_gemini_tokens = 0;
    info.agy_7d_claude_tokens = 0;

    let Some(home) = dirs::home_dir() else {
        return;
    };
    let brain_root = home.join(".gemini/antigravity-cli/brain");
    let Ok(entries) = fs::read_dir(&brain_root) else {
        return;
    };

    let now_ts = Utc::now().timestamp();
    let mut transcripts = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path().join(".system_generated/logs/transcript.jsonl");
        if p.is_file() {
            // Skip transcript files older than 8 days for speed
            if let Ok(meta) = fs::metadata(&p) {
                if let Ok(mtime) = meta.modified() {
                    if let Ok(age) = std::time::SystemTime::now().duration_since(mtime) {
                        if age.as_secs() > 8 * 86_400 {
                            continue;
                        }
                    }
                }
            }
            transcripts.push(p);
        }
    }

    for path in transcripts {
        if let Ok(raw) = fs::read_to_string(&path) {
            accumulate_agy_transcript_usage(&raw, now_ts, info);
        }
    }
}

pub fn accumulate_agy_transcript_usage(raw: &str, now_ts: i64, info: &mut QuotaInfo) {
    let cutoff_5h = now_ts - 5 * 3600;
    let cutoff_7d = now_ts - 7 * 86_400;

    for line in raw.lines() {
        if !line.contains("PLANNER_RESPONSE") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v.get("type").and_then(|s| s.as_str()) != Some("PLANNER_RESPONSE") {
            continue;
        }
        let Some(ts) = v
            .get("created_at")
            .and_then(|s| s.as_str())
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.timestamp())
        else {
            continue;
        };
        if ts < cutoff_7d {
            continue;
        }

        let inp = v.get("input_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
        let out = v.get("output_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
        let total = inp.saturating_add(out);
        let model = v
            .get("model")
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_claude = model.contains("claude");

        info.agy_7d_tokens = info.agy_7d_tokens.saturating_add(total);
        info.agy_7d_turns = info.agy_7d_turns.saturating_add(1);
        if is_claude {
            info.agy_7d_claude_tokens = info.agy_7d_claude_tokens.saturating_add(total);
        } else {
            info.agy_7d_gemini_tokens = info.agy_7d_gemini_tokens.saturating_add(total);
        }

        if ts >= cutoff_5h {
            info.agy_5h_tokens = info.agy_5h_tokens.saturating_add(total);
            info.agy_5h_turns = info.agy_5h_turns.saturating_add(1);
            if is_claude {
                info.agy_5h_claude_tokens = info.agy_5h_claude_tokens.saturating_add(total);
            } else {
                info.agy_5h_gemini_tokens = info.agy_5h_gemini_tokens.saturating_add(total);
            }
        }
    }
}

fn collect_recent_jsonl(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut dirs_vec = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            dirs_vec.push(p);
        } else if p.extension().and_then(|e| e.to_str()) == Some("jsonl") {
            out.push(p);
        }
    }
    dirs_vec.sort();
    // Only recurse into the latest subdirectories to stay fast.
    for d in dirs_vec.into_iter().rev().take(4) {
        collect_recent_jsonl(&d, out);
    }
}

/// Parse the newest `rate_limits` block from a Codex rollout JSONL string.
pub fn parse_codex_quota_from_jsonl(content: &str) -> Option<QuotaInfo> {
    let mut found: Option<QuotaInfo> = None;
    for line in content.lines().rev() {
        if !line.contains("rate_limits") {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(rl) = val.pointer("/payload/rate_limits") else {
            continue;
        };
        if rl.is_null() {
            continue;
        }
        let mut q = QuotaInfo::default();
        if let Some(primary) = rl.get("primary") {
            q.codex_5h_used = primary.get("used_percent").and_then(|v| v.as_f64());
            q.codex_5h_reset = primary.get("resets_at").and_then(|v| v.as_i64());
        }
        if let Some(secondary) = rl.get("secondary") {
            q.codex_7d_used = secondary.get("used_percent").and_then(|v| v.as_f64());
            q.codex_7d_reset = secondary.get("resets_at").and_then(|v| v.as_i64());
        }
        q.codex_plan = rl
            .get("plan_type")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        q.updated_at = val
            .get("timestamp")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        found = Some(q);
        break;
    }
    found
}

/// Format remaining reset duration concisely (e.g. `2h14m` or `3d`).
pub fn format_reset_delta(reset_epoch: Option<i64>) -> String {
    let Some(epoch) = reset_epoch else {
        return String::new();
    };
    let now = chrono::Utc::now().timestamp();
    let diff = epoch - now;
    if diff <= 0 {
        return "now".to_string();
    }
    let mins = diff / 60;
    let hours = mins / 60;
    let days = hours / 24;
    if days >= 1 {
        format!("{}d{}h", days, hours % 24)
    } else if hours >= 1 {
        format!("{}h{}m", hours, mins % 60)
    } else {
        format!("{}m", mins.max(1))
    }
}

pub fn format_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        format!("{n}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_codex_quota_jsonl() {
        let sample = r#"{"timestamp":"2026-12-04T10:13:12.701Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":27.0,"window_minutes":300,"resets_at":1796388798},"secondary":{"used_percent":14.0,"window_minutes":10080,"resets_at":1796894465},"plan_type":"plus"}}}"#;
        let q = parse_codex_quota_from_jsonl(sample).expect("quota parsed");
        assert_eq!(q.codex_5h_used, Some(27.0));
        assert_eq!(q.codex_7d_used, Some(14.0));
        assert_eq!(q.codex_plan.as_deref(), Some("plus"));
    }

    #[test]
    fn test_parse_agy_usage_windows_jsonl() {
        let now = DateTime::parse_from_rfc3339("2026-12-04T12:00:00Z")
            .unwrap()
            .timestamp();
        let sample = concat!(
            r#"{"type":"PLANNER_RESPONSE","created_at":"2026-12-04T10:00:00Z","model":"gemini-4-neon-high","input_tokens":1000,"output_tokens":500}"#,
            "\n",
            r#"{"type":"PLANNER_RESPONSE","created_at":"2026-12-04T09:00:00Z","model":"claude-opus-5-5-high","input_tokens":400,"output_tokens":100}"#,
            "\n",
            r#"{"type":"PLANNER_RESPONSE","created_at":"2026-12-02T12:00:00Z","model":"gemini-4-hydrogen-low","input_tokens":2000,"output_tokens":1000}"#,
            "\n",
            r#"{"type":"PLANNER_RESPONSE","created_at":"2026-11-20T12:00:00Z","model":"gemini-4-neon-high","input_tokens":9999,"output_tokens":1}"#
        );
        let mut q = QuotaInfo::default();
        accumulate_agy_transcript_usage(sample, now, &mut q);
        assert_eq!(q.agy_5h_turns, 2);
        assert_eq!(q.agy_5h_tokens, 2000);
        assert_eq!(q.agy_5h_gemini_tokens, 1500);
        assert_eq!(q.agy_5h_claude_tokens, 500);
        assert_eq!(q.agy_7d_turns, 3);
        assert_eq!(q.agy_7d_tokens, 5000);
        assert_eq!(q.agy_7d_gemini_tokens, 4500);
        assert_eq!(q.agy_7d_claude_tokens, 500);
    }

    #[test]
    fn test_parse_agy_usage_json() {
        let sample = r#"{"status":"SUCCESS","command":{"name":"usage","data":{"groups":[{"name":"Gemini Models","buckets":[{"id":"gemini-weekly","window":"weekly","remaining_fraction":0.6939,"reset_time":"2026-12-08T09:59:41Z"},{"id":"gemini-5h","window":"5h","remaining_fraction":0.4090,"reset_time":"2026-12-04T15:00:15Z"}]},{"name":"Claude and GPT models","buckets":[{"id":"3p-weekly","window":"weekly","remaining_fraction":1,"reset_time":"1970-01-01T00:00:00Z"},{"id":"3p-5h","window":"5h","remaining_fraction":1,"reset_time":"1970-01-01T00:00:00Z"}]}]}}}"#;
        let snap = parse_agy_usage_json(sample).expect("parsed agy usage json");
        assert!((snap.gemini_5h_rem.unwrap() - 40.9).abs() < 0.1);
        assert!((snap.gemini_7d_rem.unwrap() - 69.39).abs() < 0.1);
        assert!(snap.gemini_5h_reset.is_some());
        assert_eq!(snap.claude_5h_rem, Some(100.0));
        assert_eq!(snap.claude_5h_reset, None);
    }

    #[test]
    fn test_clear_expired_resets_and_sticky_limit() {
        let mut q = QuotaInfo {
            codex_5h_used: Some(95.0),
            codex_5h_reset: Some(1000),
            codex_7d_used: Some(25.0),
            codex_7d_reset: Some(5000),
            agy_status: "LIMIT".to_string(),
            agy_gemini_5h_reset: Some(1000),
            ..QuotaInfo::default()
        };
        clear_expired_resets(&mut q, 2000);
        assert_eq!(q.codex_5h_used, Some(0.0));
        assert_eq!(q.codex_5h_reset, None);
        assert_eq!(q.codex_7d_used, Some(25.0));
        assert_eq!(q.codex_7d_reset, Some(5000));
        assert_eq!(q.agy_gemini_5h_reset, None);

        apply_agy_quota(
            &mut q,
            AgyQuotaSnapshot {
                gemini_5h_rem: Some(42.0),
                ..AgyQuotaSnapshot::default()
            },
        );
        assert!(q.agy_status.is_empty());
    }

    #[test]
    fn test_apply_disk_quota_preserves_live_fields_and_newer_codex_timestamp() {
        let mut q = QuotaInfo {
            codex_5h_used: Some(61.0),
            codex_5h_reset: Some(5000),
            codex_7d_used: Some(20.0),
            codex_7d_reset: Some(9000),
            updated_at: Some("2026-12-19T12:00:00Z".into()),
            agy_session_in: 500,
            agy_session_out: 250,
            agy_status: "LIMIT".into(),
            agy_gemini_5h_rem: Some(12.0),
            ..QuotaInfo::default()
        };

        // Older disk snapshot must not overwrite newer live rate limits, but still fills missing plan & AGY windows.
        apply_disk_quota(
            &mut q,
            DiskQuotaSnapshot {
                codex: Some(CodexDiskQuota {
                    codex_5h_used: Some(10.0),
                    codex_5h_reset: Some(4000),
                    codex_7d_used: Some(5.0),
                    codex_7d_reset: Some(8000),
                    codex_plan: Some("pro".into()),
                    updated_at: Some("2026-12-19T11:00:00Z".into()),
                }),
                agy_5h_tokens: 7777,
                agy_5h_turns: 3,
                ..DiskQuotaSnapshot::default()
            },
            2000,
        );
        assert_eq!(q.codex_5h_used, Some(61.0));
        assert_eq!(q.codex_plan.as_deref(), Some("pro"));
        assert_eq!(q.agy_session_in, 500);
        assert_eq!(q.agy_session_out, 250);
        assert_eq!(q.agy_status, "LIMIT");
        assert_eq!(q.agy_gemini_5h_rem, Some(12.0));
        assert_eq!(q.agy_5h_tokens, 7777);

        // Newer disk snapshot updates Codex rate limits and clears expired reset windows.
        apply_disk_quota(
            &mut q,
            DiskQuotaSnapshot {
                codex: Some(CodexDiskQuota {
                    codex_5h_used: Some(88.0),
                    codex_5h_reset: Some(1000),
                    codex_7d_used: Some(33.0),
                    codex_7d_reset: Some(9000),
                    codex_plan: Some("plus".into()),
                    updated_at: Some("2026-12-19T13:00:00Z".into()),
                }),
                ..DiskQuotaSnapshot::default()
            },
            2000,
        );
        assert_eq!(q.codex_5h_used, Some(0.0));
        assert_eq!(q.codex_5h_reset, None);
        assert_eq!(q.codex_7d_used, Some(33.0));
        assert_eq!(q.codex_plan.as_deref(), Some("plus"));
    }
}
