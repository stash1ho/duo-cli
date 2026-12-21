use crate::app::{App, AppEvent};
use crate::complete::discover_local_skills;
use crate::config::{find_project_config, AppConfig};
use crate::orchestrator::OrchEvent;
use crate::store::{
    list_all_chats_in, load_codex_models, load_duo_thread_from, load_input_history,
    save_thread_to_dir, HistoryStore, StorePaths,
};
use crate::theme::Theme;
use crate::types::{
    AgentKind, BackendEvent, ChatListEntry, ChatMessage, DuoThread, MessageRole, ThreadKind,
};
use crate::ui::diff_modal::DiffEntry;
use chrono::{TimeZone, Utc};
use crossterm::event::Event;
use ratatui::{backend::TestBackend, Terminal};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

struct TempBenchDir {
    path: PathBuf,
}

impl TempBenchDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "duo_perf_{label}_{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&path).expect("create temp bench dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempBenchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct ProcMem {
    rss_kib: u64,
    hwm_kib: u64,
}

#[cfg(target_os = "linux")]
fn read_proc_mem() -> ProcMem {
    let Ok(raw) = fs::read_to_string("/proc/self/status") else {
        return ProcMem::default();
    };
    let mut mem = ProcMem::default();
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            mem.rss_kib = parse_kib_field(rest);
        } else if let Some(rest) = line.strip_prefix("VmHWM:") {
            mem.hwm_kib = parse_kib_field(rest);
        }
    }
    mem
}

#[cfg(not(target_os = "linux"))]
fn read_proc_mem() -> ProcMem {
    ProcMem::default()
}

#[cfg(target_os = "linux")]
fn parse_kib_field(rest: &str) -> u64 {
    rest.split_whitespace()
        .next()
        .and_then(|tok| tok.parse::<u64>().ok())
        .unwrap_or(0)
}

/// Reads process CPU time (utime + stime) in milliseconds from `/proc/self/stat`,
/// assuming standard Linux `USER_HZ = 100` (10 ms per tick).
#[cfg(target_os = "linux")]
fn read_proc_cpu_ms() -> u64 {
    let Ok(raw) = fs::read_to_string("/proc/self/stat") else {
        return 0;
    };
    let Some(rparen) = raw.rfind(')') else {
        return 0;
    };
    let after = raw.get(rparen + 1..).unwrap_or("");
    let fields: Vec<&str> = after.split_whitespace().collect();
    // After `(comm)`, field 3 (`state`) is index 0; utime is field 14 (idx 11), stime is 15 (idx 12).
    let utime = fields
        .get(11)
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let stime = fields
        .get(12)
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    (utime.saturating_add(stime)).saturating_mul(10)
}

#[cfg(not(target_os = "linux"))]
fn read_proc_cpu_ms() -> u64 {
    0
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let clamped = p.clamp(0.0, 100.0);
    let rank = (clamped / 100.0) * ((sorted.len() - 1) as f64);
    let lo = rank.floor() as usize;
    let hi = rank.ceil() as usize;
    if lo == hi {
        sorted[lo]
    } else {
        let frac = rank - (lo as f64);
        sorted[lo] + (sorted[hi] - sorted[lo]) * frac
    }
}

#[derive(Debug, Clone, Copy)]
struct LatencyStats {
    p50_us: f64,
    p95_us: f64,
    max_us: f64,
    mean_us: f64,
}

fn compute_stats_us(samples_us: &[f64]) -> LatencyStats {
    if samples_us.is_empty() {
        return LatencyStats {
            p50_us: 0.0,
            p95_us: 0.0,
            max_us: 0.0,
            mean_us: 0.0,
        };
    }
    let mut sorted = samples_us.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let sum: f64 = sorted.iter().sum();
    LatencyStats {
        p50_us: percentile(&sorted, 50.0),
        p95_us: percentile(&sorted, 95.0),
        max_us: *sorted.last().unwrap_or(&0.0),
        mean_us: sum / (sorted.len() as f64),
    }
}

fn print_latency_row(bench: &str, case: &str, samples_us: &[f64], extra: &str) {
    let st = compute_stats_us(samples_us);
    if st.p95_us >= 10_000.0 {
        println!(
            "[bench] {bench:<18} | {case:<32} | n={:<4} | p50={:>8.2} ms | p95={:>8.2} ms | max={:>8.2} ms | mean={:>8.2} ms | {extra}",
            samples_us.len(),
            st.p50_us / 1_000.0,
            st.p95_us / 1_000.0,
            st.max_us / 1_000.0,
            st.mean_us / 1_000.0,
        );
    } else {
        println!(
            "[bench] {bench:<18} | {case:<32} | n={:<4} | p50={:>8.1} us | p95={:>8.1} us | max={:>8.1} us | mean={:>8.1} us | {extra}",
            samples_us.len(),
            st.p50_us,
            st.p95_us,
            st.max_us,
            st.mean_us,
        );
    }
}

fn is_env_isolated_to_temp() -> bool {
    let tmp = std::env::temp_dir();
    let check_var = |key: &str| -> bool {
        std::env::var_os(key).is_some_and(|v| {
            let p = PathBuf::from(v);
            p.starts_with(&tmp) || p.starts_with("/tmp")
        })
    };
    check_var("HOME") && check_var("XDG_CONFIG_HOME") && check_var("XDG_DATA_HOME")
}

fn synth_ts(idx: usize) -> chrono::DateTime<Utc> {
    let base = Utc
        .with_ymd_and_hms(2026, 1, 15, 10, 0, 0)
        .single()
        .expect("valid base timestamp");
    base + chrono::Duration::seconds((idx as i64) * 15)
}

fn synth_message(idx: usize, role: MessageRole, content: String) -> ChatMessage {
    let is_assistant = matches!(role, MessageRole::Assistant(_));
    ChatMessage {
        id: format!("msg-{idx:06}"),
        timestamp: synth_ts(idx),
        role,
        content,
        model: is_assistant.then(|| "gemini-2.5-pro".to_string()),
        tokens_per_sec: is_assistant.then_some(48.5),
        response_secs: is_assistant.then_some(1.4),
        images: Vec::new(),
        tool_call_id: None,
        tool_status: None,
        tool_category: None,
        tool_target: None,
        tool_diff: None,
        turn_id: None,
        item_id: None,
        tool_name: None,
        tool_command: None,
        tool_files: Vec::new(),
        tool_output: None,
        tool_error: None,
    }
}

fn synth_thread(id: &str, title: &str, workspace: &str, messages: Vec<ChatMessage>) -> DuoThread {
    let created_at = synth_ts(0);
    let updated_at = synth_ts(messages.len());
    DuoThread {
        id: id.to_string(),
        title: title.to_string(),
        workspace: workspace.to_string(),
        created_at,
        updated_at,
        agy_session_id: None,
        codex_session_id: None,
        messages,
        last_synced_agy_idx: 0,
        last_synced_codex_idx: 0,
        pinned: false,
    }
}

fn gen_empty(workspace: &str) -> DuoThread {
    synth_thread("bench-empty", "Empty Thread", workspace, Vec::new())
}

fn gen_chat_n(workspace: &str, count: usize, tag: &str) -> DuoThread {
    let mut messages = Vec::with_capacity(count);
    for i in 0..count {
        let role = if i % 2 == 0 {
            MessageRole::User
        } else if i % 4 == 1 {
            MessageRole::Assistant(AgentKind::Gemini)
        } else {
            MessageRole::Assistant(AgentKind::Gpt)
        };
        let content = if i % 2 == 0 {
            format!(
                "Turn {i}: Check `src/app/render.rs` and verify `cache_key_{}` in module `ui::markdown`.",
                i % 17
            )
        } else {
            format!(
                "### Step {i} Summary\n\nUpdated `handle_turn_{}` with **bounded** latency and *cached* spans:\n- Verified `fn draw_frame_{}`\n- Checked `[metric_{}]` against `StorePaths::in_dir`\n",
                i % 13,
                i % 11,
                i % 7
            )
        };
        messages.push(synth_message(i, role, content));
    }
    synth_thread(
        &format!("bench-{tag}"),
        &format!("Synthetic {tag} ({count} msgs)"),
        workspace,
        messages,
    )
}

fn gen_chat_100(workspace: &str) -> DuoThread {
    gen_chat_n(workspace, 100, "chat_100")
}

fn gen_chat_1000(workspace: &str) -> DuoThread {
    gen_chat_n(workspace, 1000, "chat_1000")
}

fn gen_chat_10000(workspace: &str) -> DuoThread {
    gen_chat_n(workspace, 10_000, "chat_10000")
}

fn gen_long_markdown(workspace: &str) -> DuoThread {
    let mut messages = Vec::with_capacity(20);
    for m in 0..20 {
        let role = if m % 2 == 0 {
            MessageRole::User
        } else {
            MessageRole::Assistant(AgentKind::Gemini)
        };
        let mut body = String::with_capacity(6400);
        let _ = writeln!(
            body,
            "# Architecture Report Section {m}\n\n\
             This section reviews **rendering**, *caching*, ~~legacy paths~~, and `inline_code_{m}`.\n\
             Reference link: [Render Docs](https://example.invalid/duo/section/{m}).\n"
        );
        for sec in 0..10 {
            let _ = writeln!(
                body,
                "## Subsection {m}.{sec}\n\
                 > Blockquote note {sec}: keep `ViewportState` and `MarkdownRenderCache` deterministic.\n\n\
                 1. Primary item `{sec}` with **bold** and *italic* emphasis\n\
                    - Nested bullet A for `chunk_{sec}`\n\
                    - Nested bullet B linking [item {sec}](https://example.invalid/item/{m}/{sec})\n\
                      - Deep nested detail `depth=3`\n\
                 2. Secondary validation pass `{sec}`\n\n\
                 | Component | Status | Notes |\n\
                 | --- | --- | --- |\n\
                 | `cache_{sec}` | OK | **hit** rate stable |\n\
                 | `wrap_{sec}` | OK | *unicode* width safe |\n\n\
                 ```rust\n\
                 fn stage_{m}_{sec}(acc: usize) -> usize {{\n\
                     acc.saturating_add({sec} * 3 + 1)\n\
                 }}\n\
                 ```\n"
            );
        }
        messages.push(synth_message(m, role, body));
    }
    synth_thread(
        "bench-long-markdown",
        "Long Markdown (~120 KB)",
        workspace,
        messages,
    )
}

fn gen_large_code_blocks(workspace: &str) -> DuoThread {
    let mut messages = Vec::with_capacity(20);
    for m in 0..20 {
        let role = if m % 2 == 0 {
            MessageRole::User
        } else {
            MessageRole::Assistant(AgentKind::Gpt)
        };
        let mut body = String::with_capacity(6000);
        match m % 3 {
            0 => {
                let _ = writeln!(body, "Generated Rust module #{m}:\n\n```rust");
                for line in 0..150 {
                    let _ = writeln!(
                        body,
                        "pub fn compute_step_{m}_{line}(input: u64, mask: u64) -> u64 {{ (input ^ {line}) & mask }}"
                    );
                }
                body.push_str("```\n");
            }
            1 => {
                let _ = writeln!(body, "Generated Python pipeline #{m}:\n\n```python");
                for line in 0..150 {
                    let _ = writeln!(
                        body,
                        "def process_row_{m}_{line}(record: dict[str, int]) -> int: return record.get('v{line}', {line}) * 2"
                    );
                }
                body.push_str("```\n");
            }
            _ => {
                let _ = writeln!(body, "Generated JSON payload #{m}:\n\n```json\n{{");
                for line in 0..148 {
                    let comma = if line + 1 < 148 { "," } else { "" };
                    let _ = writeln!(
                        body,
                        "  \"metric_{m}_{line}\": {{\"count\": {}, \"active\": true}}{comma}",
                        line * 7
                    );
                }
                body.push_str("}\n```\n");
            }
        }
        messages.push(synth_message(m, role, body));
    }
    synth_thread(
        "bench-large-code",
        "Large Code Blocks (20x150 lines)",
        workspace,
        messages,
    )
}

fn gen_cyrillic_unicode(workspace: &str) -> DuoThread {
    let mut messages = Vec::with_capacity(200);
    for i in 0..200 {
        let role = if i % 2 == 0 {
            MessageRole::User
        } else {
            MessageRole::Assistant(AgentKind::Gemini)
        };
        let content = format!(
            "┌─── Шаг {i}: Проверка Unicode и перенос строк ───┐\n\
             │ Кириллица: Привет, мир! Отладка рендера ленты сообщений и квот.\n\
             │ CJK: 日本語テスト・中文字符宽度检查・한국어 테스트 {i}\n\
             │ Combining: e\u{0301} a\u{0308} n\u{0303} o\u{0302} й\u{0306} | ZWJ: 👨‍👩‍👧‍👦 👩‍💻\n\
             └──────────────────────────────────────────────────┘"
        );
        messages.push(synth_message(i, role, content));
    }
    synth_thread(
        "bench-cyrillic-unicode",
        "Cyrillic & Unicode (200 msgs)",
        workspace,
        messages,
    )
}

fn gen_long_spaceless_lines(workspace: &str) -> DuoThread {
    let mut messages = Vec::with_capacity(50);
    for i in 0..50 {
        let role = if i % 2 == 0 {
            MessageRole::User
        } else {
            MessageRole::Assistant(AgentKind::Gpt)
        };
        let mut line = String::with_capacity(4200);
        match i % 3 {
            0 => {
                line.push_str("https://example.invalid/api/v2/stream?");
                while line.len() < 4040 {
                    let _ = write!(line, "param_{i}=val_{:04x}&", line.len());
                }
            }
            1 => {
                let pattern = "QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVowMTIzNDU2Nzg5";
                while line.len() < 4040 {
                    line.push_str(pattern);
                }
            }
            _ => {
                line.push_str("{\"items\":[");
                let mut k = 0usize;
                while line.len() < 4020 {
                    if k > 0 {
                        line.push(',');
                    }
                    let _ = write!(line, "{{\"id\":{k},\"tag\":\"t{i}_{k}\"}}");
                    k += 1;
                }
                line.push_str("]}");
            }
        }
        messages.push(synth_message(i, role, line));
    }
    synth_thread(
        "bench-spaceless",
        "Long Spaceless Lines (50x4KB)",
        workspace,
        messages,
    )
}

fn gen_streaming_deltas() -> Vec<String> {
    let mut doc = String::with_capacity(9000);
    doc.push_str("# Streaming Benchmark Reply\n\n");
    for section in 0..45 {
        let _ = writeln!(
            doc,
            "## Section {section}\n\
             Streaming **markdown** analysis for `module_{section}` with [ref {section}](https://example.invalid/{section}).\n\
             - Bullet one: latency tracking for chunk group {section}\n\
             - Bullet two: `render_ui_frame` cache coherence check\n\n\
             ```rust\nlet v_{section} = {section} * 2 + 1;\n```\n"
        );
    }

    let chars: Vec<char> = doc.chars().collect();
    let mut chunks = Vec::with_capacity(1000);
    let mut pos = 0usize;
    for i in 0..1000 {
        let size = 4 + (i * 5 + 3) % 9; // deterministic 4..=12 chars
        if pos >= chars.len() {
            pos = 0;
        }
        let end = (pos + size).min(chars.len());
        let mut s: String = chars[pos..end].iter().collect();
        if s.chars().count() < 4 {
            s.push_str("abcd");
        }
        chunks.push(s);
        pos = end;
    }
    chunks
}

fn gen_many_saved_chats(paths: &StorePaths, workspace: &str, count: usize) -> Vec<ChatListEntry> {
    fs::create_dir_all(&paths.threads_dir).expect("create threads_dir");
    if let Some(parent) = paths.meta_path.parent() {
        fs::create_dir_all(parent).expect("create meta parent");
    }

    let mut entries = Vec::with_capacity(count);
    let mut pinned = HashSet::new();
    let mut custom_titles = HashMap::new();

    for i in 0..count {
        let id = format!("11111111-1111-4111-8111-{i:012}");
        let mut thread = gen_chat_n(workspace, 8, &format!("saved_{i:03}"));
        thread.id = id.clone();
        thread.title = format!("Saved Chat #{i:03}");
        thread.updated_at = synth_ts(i * 10);
        thread.pinned = i % 15 == 0;
        save_thread_to_dir(&paths.threads_dir, &thread).expect("save synthetic chat");

        if thread.pinned {
            pinned.insert(format!("duo:{id}"));
        }
        if i % 10 == 0 {
            custom_titles.insert(format!("duo:{id}"), format!("Custom Title #{i:03}"));
        }
        entries.push(ChatListEntry {
            id: id.clone(),
            title: thread.title,
            updated_at: "2026-01-15 10:00".to_string(),
            sort_ts: thread.updated_at.timestamp(),
            kind: ThreadKind::Mix,
            agy_id: None,
            codex_id: None,
            duo_thread_id: Some(id),
            workspaces: vec![workspace.to_string()],
            pinned: thread.pinned,
        });
    }

    let meta_json = serde_json::json!({
        "pinned": pinned,
        "custom_titles": custom_titles,
        "hidden": Vec::<String>::new(),
    });
    fs::write(
        &paths.meta_path,
        serde_json::to_string_pretty(&meta_json).expect("serialize chat_meta"),
    )
    .expect("write chat_meta.json");

    entries
}

fn gen_diff_entries_5000_lines() -> Vec<DiffEntry> {
    let mut diff = String::with_capacity(240_000);
    diff.push_str("diff --git a/src/large_module.rs b/src/large_module.rs\n");
    diff.push_str("--- a/src/large_module.rs\n");
    diff.push_str("+++ b/src/large_module.rs\n");
    diff.push_str("@@ -1,2500 +1,2500 @@\n");
    for i in 0..5000 {
        match i % 5 {
            0 => {
                let _ = writeln!(diff, "-    let old_val_{i} = compute_legacy({i});");
            }
            1 => {
                let _ = writeln!(diff, "+    let new_val_{i} = compute_cached({i});");
            }
            _ => {
                let _ = writeln!(diff, "     let unchanged_{i} = keep_invariant({i});");
            }
        }
    }
    vec![DiffEntry {
        title: "src/large_module.rs (5000 lines)".to_string(),
        diff,
    }]
}

fn start_active_stream(app: &mut App, agent: AgentKind) -> u64 {
    let turn_id = app.bench_start_streaming_turn(agent);
    app.bench_handle_app_event(AppEvent::Orch(
        turn_id,
        OrchEvent::StepStarted {
            from: agent.other(),
            to: agent,
            phase: "Streaming".to_string(),
            active_agent: agent,
            model: "gemini-2.5-pro".to_string(),
        },
    ));
    turn_id
}

#[tokio::test]
#[ignore]
async fn bench_a_startup() {
    let temp = TempBenchDir::new("startup");
    let ws_dir = temp.path().join("workspace");
    fs::create_dir_all(&ws_dir).expect("create ws dir");
    let ws = ws_dir.to_string_lossy().to_string();
    let paths = StorePaths::in_dir(&temp.path().join("store"));

    println!("[bench] === bench_a_startup ===");

    let isolated = is_env_isolated_to_temp();
    let config = if isolated {
        let t0 = Instant::now();
        let cfg = AppConfig::load_or_create();
        let cfg_us = t0.elapsed().as_secs_f64() * 1e6;

        let t1 = Instant::now();
        let _theme = Theme::load_or_create();
        let theme_us = t1.elapsed().as_secs_f64() * 1e6;

        let t2 = Instant::now();
        let _hist = load_input_history();
        let hist_us = t2.elapsed().as_secs_f64() * 1e6;

        let t3 = Instant::now();
        let models = load_codex_models();
        let models_us = t3.elapsed().as_secs_f64() * 1e6;

        print_latency_row(
            "bench_a_startup",
            "AppConfig::load_or_create",
            &[cfg_us],
            "isolated",
        );
        print_latency_row(
            "bench_a_startup",
            "Theme::load_or_create",
            &[theme_us],
            "isolated",
        );
        print_latency_row(
            "bench_a_startup",
            "load_input_history",
            &[hist_us],
            "isolated",
        );
        print_latency_row(
            "bench_a_startup",
            "load_codex_models",
            &[models_us],
            &format!("models={}", models.len()),
        );
        cfg
    } else {
        println!(
            "[bench] bench_a_startup    | env_note: HOME/XDG not isolated to temp; skipping live load_or_create/host reads"
        );
        AppConfig::default()
    };

    // Always benchmark TOML serialization + round-trip parse on temp files.
    let cfg_tmp = temp.path().join("config.toml");
    let theme_tmp = temp.path().join("theme.toml");
    let default_theme = Theme::default();
    let t_cfg_rt = Instant::now();
    let cfg_toml = toml::to_string_pretty(&config).expect("serialize config");
    fs::write(&cfg_tmp, &cfg_toml).expect("write temp config");
    let cfg_raw = fs::read_to_string(&cfg_tmp).expect("read temp config");
    let parsed_cfg: AppConfig = toml::from_str(&cfg_raw).expect("parse temp config");
    let cfg_rt_us = t_cfg_rt.elapsed().as_secs_f64() * 1e6;

    let t_theme_rt = Instant::now();
    let theme_toml = toml::to_string_pretty(&default_theme).expect("serialize theme");
    fs::write(&theme_tmp, &theme_toml).expect("write temp theme");
    let theme_raw = fs::read_to_string(&theme_tmp).expect("read temp theme");
    let parsed_theme: Theme = toml::from_str(&theme_raw).expect("parse temp theme");
    let theme_rt_us = t_theme_rt.elapsed().as_secs_f64() * 1e6;

    print_latency_row(
        "bench_a_startup",
        "AppConfig toml roundtrip",
        &[cfg_rt_us],
        "temp",
    );
    print_latency_row(
        "bench_a_startup",
        "Theme toml roundtrip",
        &[theme_rt_us],
        "temp",
    );

    let t_skills = Instant::now();
    let skills = discover_local_skills(&ws);
    let skills_us = t_skills.elapsed().as_secs_f64() * 1e6;
    print_latency_row(
        "bench_a_startup",
        "discover_local_skills",
        &[skills_us],
        &format!("skills={}", skills.len()),
    );

    let t_proj = Instant::now();
    let proj_cfg = find_project_config(&ws);
    let proj_us = t_proj.elapsed().as_secs_f64() * 1e6;
    print_latency_row(
        "bench_a_startup",
        "find_project_config",
        &[proj_us],
        &format!("found={}", proj_cfg.is_some()),
    );

    let t_app = Instant::now();
    let (mut app, _rx) = App::new_for_bench(parsed_cfg, parsed_theme, ws.clone(), paths.clone());
    let app_us = t_app.elapsed().as_secs_f64() * 1e6;
    print_latency_row("bench_a_startup", "App::new_for_bench", &[app_us], "");

    let mut terminal = Terminal::new(TestBackend::new(140, 42)).expect("create test terminal");
    let t_draw = Instant::now();
    app.draw_test_frame(&mut terminal).expect("first frame");
    let first_frame_us = t_draw.elapsed().as_secs_f64() * 1e6;
    print_latency_row(
        "bench_a_startup",
        "first draw_test_frame (140x42)",
        &[first_frame_us],
        "",
    );

    let entries = gen_many_saved_chats(&paths, &ws, 200);
    assert_eq!(entries.len(), 200);

    let t_list_noagy = Instant::now();
    let load_noagy = list_all_chats_in(&paths, "__nonexistent_agy_bin__").await;
    let list_noagy_us = t_list_noagy.elapsed().as_secs_f64() * 1e6;
    assert!(load_noagy.items.len() >= 200);
    print_latency_row(
        "bench_a_startup",
        "list_all_chats_in (no agy)",
        &[list_noagy_us],
        &format!("items={}", load_noagy.items.len()),
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mock_agy = temp.path().join("mock_agy.sh");
        let mut script = String::from("#!/bin/sh\ncat << 'EOF'\n");
        for i in 0..200 {
            let _ = writeln!(
                script,
                "22222222-2222-4222-8222-{i:012}  12 KB  2026-01-15 10:30  Done  Mock Agy Chat {i}"
            );
        }
        script.push_str("EOF\n");
        fs::write(&mock_agy, script).expect("write mock agy script");
        let mut perms = fs::metadata(&mock_agy)
            .expect("stat mock agy")
            .permissions();
        perms.set_mode(0o700);
        fs::set_permissions(&mock_agy, perms).expect("chmod mock agy");

        let mock_agy_str = mock_agy.to_string_lossy().to_string();
        let t_list_mock = Instant::now();
        let load_mock = list_all_chats_in(&paths, &mock_agy_str).await;
        let list_mock_us = t_list_mock.elapsed().as_secs_f64() * 1e6;
        assert!(load_mock.items.len() >= 400);
        print_latency_row(
            "bench_a_startup",
            "list_all_chats_in (mock agy)",
            &[list_mock_us],
            &format!("items={}", load_mock.items.len()),
        );
    }

    let latest_id = entries.last().expect("at least one chat").id.clone();
    let t_open = Instant::now();
    let loaded_thread =
        load_duo_thread_from(&paths.threads_dir, &latest_id).expect("load latest saved thread");
    app.bench_set_thread(loaded_thread);
    app.draw_test_frame(&mut terminal)
        .expect("draw latest chat frame");
    let open_latest_us = t_open.elapsed().as_secs_f64() * 1e6;
    assert!(app.bench_feed_blocks_len() > 0);
    print_latency_row(
        "bench_a_startup",
        "open latest chat + frame",
        &[open_latest_us],
        &format!("blocks={}", app.bench_feed_blocks_len()),
    );
}

#[tokio::test]
#[ignore]
async fn bench_b_memory() {
    let temp = TempBenchDir::new("memory");
    let ws = temp.path().to_string_lossy().to_string();
    let paths = StorePaths::in_dir(&temp.path().join("store"));
    let (mut app, _rx) = App::new_for_bench(
        AppConfig::default(),
        Theme::default(),
        ws.clone(),
        paths.clone(),
    );
    let mut terminal = Terminal::new(TestBackend::new(140, 42)).expect("create terminal");

    println!("[bench] === bench_b_memory (Linux /proc/self/status KiB) ===");
    let mem_startup = read_proc_mem();
    println!(
        "[bench] bench_b_memory     | stage=startup      | VmRSS={:>8} KiB | VmHWM={:>8} KiB",
        mem_startup.rss_kib, mem_startup.hwm_kib
    );

    app.bench_set_thread(gen_empty(&ws));
    app.draw_test_frame(&mut terminal).expect("draw idle");
    let mem_idle = read_proc_mem();
    println!(
        "[bench] bench_b_memory     | stage=idle         | VmRSS={:>8} KiB | VmHWM={:>8} KiB | md_cache={} | blocks={}",
        mem_idle.rss_kib,
        mem_idle.hwm_kib,
        app.bench_md_cache_len(),
        app.bench_feed_blocks_len()
    );

    for (name, thread) in [
        ("chat_100", gen_chat_100(&ws)),
        ("chat_1000", gen_chat_1000(&ws)),
        ("chat_10000", gen_chat_10000(&ws)),
    ] {
        app.bench_clear_md_cache();
        app.bench_set_thread(thread);
        app.draw_test_frame(&mut terminal).expect("draw dataset");
        let mem = read_proc_mem();
        assert!(app.bench_feed_blocks_len() > 0);
        println!(
            "[bench] bench_b_memory     | stage={name:<12} | VmRSS={:>8} KiB | VmHWM={:>8} KiB | md_cache={} | blocks={}",
            mem.rss_kib,
            mem.hwm_kib,
            app.bench_md_cache_len(),
            app.bench_feed_blocks_len()
        );
    }

    // Prepare 5 different 500-message threads in temp StorePaths and switch 50 times.
    fs::create_dir_all(&paths.threads_dir).expect("create threads_dir");
    let mut switch_entries = Vec::with_capacity(5);
    for i in 0..5 {
        let id = format!("33333333-3333-4333-8333-{i:012}");
        let mut t = gen_chat_n(&ws, 500, &format!("switch_{i}"));
        t.id = id.clone();
        t.title = format!("Switch Thread {i}");
        save_thread_to_dir(&paths.threads_dir, &t).expect("save switch thread");
        switch_entries.push(ChatListEntry {
            id: id.clone(),
            title: t.title,
            updated_at: "2026-01-15 10:00".to_string(),
            sort_ts: t.updated_at.timestamp(),
            kind: ThreadKind::Mix,
            agy_id: None,
            codex_id: None,
            duo_thread_id: Some(id),
            workspaces: vec![ws.clone()],
            pinned: false,
        });
    }

    // Warm first switch, then measure RSS delta over 50 repeated switches.
    app.bench_open_chat_entry(switch_entries[0].clone());
    app.draw_test_frame(&mut terminal)
        .expect("warm switch frame");
    let rss_before_switches = read_proc_mem().rss_kib;
    for step in 0..50 {
        let entry = switch_entries[step % switch_entries.len()].clone();
        app.bench_open_chat_entry(entry);
        app.draw_test_frame(&mut terminal).expect("switch frame");
    }
    let mem_after_switches = read_proc_mem();
    let rss_delta_kib = mem_after_switches.rss_kib as i64 - rss_before_switches as i64;
    println!(
        "[bench] bench_b_memory     | stage=50_switches  | rss_before={rss_before_switches} KiB | rss_after={} KiB | delta={rss_delta_kib:+} KiB | md_cache={} | blocks={}",
        mem_after_switches.rss_kib,
        app.bench_md_cache_len(),
        app.bench_feed_blocks_len()
    );

    for _ in 0..30 {
        app.bench_track_noop_bg_task();
        tokio::task::yield_now().await;
    }
    tokio::task::yield_now().await;
    let bg_len = app.bench_bg_tasks_len();
    let draining_len = app.bench_draining_tasks_len();
    assert!(bg_len <= 30);
    println!(
        "[bench] bench_b_memory     | stage=30_bg_tasks  | bg_tasks_len={bg_len} | draining_tasks_len={draining_len}"
    );
}

#[tokio::test]
#[ignore]
async fn bench_c_cpu() {
    let temp = TempBenchDir::new("cpu");
    let ws = temp.path().to_string_lossy().to_string();
    let paths = StorePaths::in_dir(&temp.path().join("store"));
    let (mut app, _rx) = App::new_for_bench(
        AppConfig::default(),
        Theme::default(),
        ws.clone(),
        paths.clone(),
    );
    let mut terminal = Terminal::new(TestBackend::new(140, 42)).expect("create terminal");

    println!("[bench] === bench_c_cpu (proc CPU ms assuming USER_HZ=100) ===");

    // 1. Idle: 13 calls to bench_idle_tick() spaced by 120 ms (~1.56 s wall time).
    app.bench_set_thread(gen_chat_100(&ws));
    app.draw_test_frame(&mut terminal)
        .expect("initial idle frame");
    app.bench_clear_redraw();
    let mut tick_triggers = 0usize;
    let mut redraws = 0usize;
    let cpu0 = read_proc_cpu_ms();
    let wall0 = Instant::now();
    for _ in 0..13 {
        tokio::time::sleep(Duration::from_millis(120)).await;
        if app.bench_idle_tick() {
            tick_triggers += 1;
        }
        if app.bench_needs_redraw() {
            app.draw_test_frame(&mut terminal).expect("idle redraw");
            app.bench_clear_redraw();
            redraws += 1;
        }
    }
    let wall_ms = wall0.elapsed().as_secs_f64() * 1e3;
    let cpu_ms = read_proc_cpu_ms().saturating_sub(cpu0);
    let cpu_pct = if wall_ms > 0.0 {
        (cpu_ms as f64 / wall_ms) * 100.0
    } else {
        0.0
    };
    println!(
        "[bench] bench_c_cpu        | window=idle_13x120ms      | wall={wall_ms:>7.1} ms | cpu={cpu_ms:>5} ms ({cpu_pct:>5.2}%) | tick_triggers={tick_triggers} | redraws={redraws}"
    );

    // 2. Scrolling: 200 frames on chat_1000 and chat_10000.
    for (name, thread) in [
        ("scroll_chat_1000", gen_chat_1000(&ws)),
        ("scroll_chat_10000", gen_chat_10000(&ws)),
    ] {
        app.bench_clear_md_cache();
        app.bench_set_thread(thread);
        app.draw_test_frame(&mut terminal)
            .expect("warm scroll frame");
        let max_scroll = app.bench_scroll_max().max(1);
        let cpu_s = read_proc_cpu_ms();
        let wall_s = Instant::now();
        for step in 0..200 {
            let anchor = (step * max_scroll) / 199;
            app.bench_set_scroll_anchor(Some(anchor));
            app.draw_test_frame(&mut terminal)
                .expect("scroll step frame");
        }
        let w_ms = wall_s.elapsed().as_secs_f64() * 1e3;
        let c_ms = read_proc_cpu_ms().saturating_sub(cpu_s);
        let pct = (c_ms as f64 / w_ms.max(0.001)) * 100.0;
        println!(
            "[bench] bench_c_cpu        | window={name:<18} | wall={w_ms:>7.1} ms | cpu={c_ms:>5} ms ({pct:>5.2}%) | frames=200 | max_scroll={max_scroll}"
        );
    }

    // 3. Streaming: 500 tiny TextDeltas processed + rendered.
    app.bench_clear_md_cache();
    app.bench_set_thread(gen_empty(&ws));
    let deltas = gen_streaming_deltas();
    let turn_id = start_active_stream(&mut app, AgentKind::Gemini);
    let cpu_st = read_proc_cpu_ms();
    let wall_st = Instant::now();
    for chunk in deltas.iter().take(500) {
        app.bench_handle_app_event(AppEvent::SingleBackend(
            turn_id,
            AgentKind::Gemini,
            BackendEvent::TextDelta(chunk.clone()),
        ));
        app.draw_test_frame(&mut terminal).expect("stream frame");
    }
    let w_st = wall_st.elapsed().as_secs_f64() * 1e3;
    let c_st = read_proc_cpu_ms().saturating_sub(cpu_st);
    let pct_st = (c_st as f64 / w_st.max(0.001)) * 100.0;
    assert!(app.bench_feed_blocks_len() > 0);
    println!(
        "[bench] bench_c_cpu        | window=stream_500_deltas  | wall={w_st:>7.1} ms | cpu={c_st:>5} ms ({pct_st:>5.2}%) | frames=500"
    );

    // 4. Modals open: 100 frames each.
    app.bench_set_thread(gen_chat_100(&ws));
    app.draw_test_frame(&mut terminal)
        .expect("modal base frame");

    let chat_items = gen_many_saved_chats(&paths, &ws, 200);
    app.bench_open_chat_list_items(chat_items);
    let cpu_m1 = read_proc_cpu_ms();
    let wall_m1 = Instant::now();
    for _ in 0..100 {
        app.draw_test_frame(&mut terminal).expect("chat_list frame");
    }
    let w_m1 = wall_m1.elapsed().as_secs_f64() * 1e3;
    let c_m1 = read_proc_cpu_ms().saturating_sub(cpu_m1);
    println!(
        "[bench] bench_c_cpu        | window=modal_chat_list_100| wall={w_m1:>7.1} ms | cpu={c_m1:>5} ms ({:>5.2}%) | items=200",
        (c_m1 as f64 / w_m1.max(0.001)) * 100.0
    );
    app.bench_close_all_modals();

    let diff_entries = gen_diff_entries_5000_lines();
    app.bench_open_diff_modal_entries(diff_entries);
    let cpu_m2 = read_proc_cpu_ms();
    let wall_m2 = Instant::now();
    for step in 0..100 {
        app.bench_set_diff_scroll(step * 45);
        app.draw_test_frame(&mut terminal)
            .expect("diff_modal frame");
    }
    let w_m2 = wall_m2.elapsed().as_secs_f64() * 1e3;
    let c_m2 = read_proc_cpu_ms().saturating_sub(cpu_m2);
    println!(
        "[bench] bench_c_cpu        | window=modal_diff_100     | wall={w_m2:>7.1} ms | cpu={c_m2:>5} ms ({:>5.2}%) | lines=5000",
        (c_m2 as f64 / w_m2.max(0.001)) * 100.0
    );
    app.bench_close_all_modals();

    app.bench_set_settings_open(true);
    let cpu_m3 = read_proc_cpu_ms();
    let wall_m3 = Instant::now();
    for _ in 0..100 {
        app.draw_test_frame(&mut terminal).expect("settings frame");
    }
    let w_m3 = wall_m3.elapsed().as_secs_f64() * 1e3;
    let c_m3 = read_proc_cpu_ms().saturating_sub(cpu_m3);
    println!(
        "[bench] bench_c_cpu        | window=modal_settings_100 | wall={w_m3:>7.1} ms | cpu={c_m3:>5} ms ({:>5.2}%)",
        (c_m3 as f64 / w_m3.max(0.001)) * 100.0
    );
    app.bench_close_all_modals();

    app.bench_set_usage_open(true);
    let cpu_m4 = read_proc_cpu_ms();
    let wall_m4 = Instant::now();
    for _ in 0..100 {
        app.draw_test_frame(&mut terminal).expect("usage frame");
    }
    let w_m4 = wall_m4.elapsed().as_secs_f64() * 1e3;
    let c_m4 = read_proc_cpu_ms().saturating_sub(cpu_m4);
    println!(
        "[bench] bench_c_cpu        | window=modal_usage_100    | wall={w_m4:>7.1} ms | cpu={c_m4:>5} ms ({:>5.2}%)",
        (c_m4 as f64 / w_m4.max(0.001)) * 100.0
    );
    app.bench_close_all_modals();

    // 5. Large Markdown blocks: 50 cold and 50 warm renders.
    for (label, thread) in [
        ("long_markdown", gen_long_markdown(&ws)),
        ("large_code_blocks", gen_large_code_blocks(&ws)),
    ] {
        app.bench_set_thread(thread);
        let cpu_cold = read_proc_cpu_ms();
        let wall_cold = Instant::now();
        for _ in 0..50 {
            app.bench_clear_md_cache();
            app.draw_test_frame(&mut terminal).expect("cold md frame");
        }
        let w_cold = wall_cold.elapsed().as_secs_f64() * 1e3;
        let c_cold = read_proc_cpu_ms().saturating_sub(cpu_cold);
        println!(
            "[bench] bench_c_cpu        | window={label}_cold_50   | wall={w_cold:>7.1} ms | cpu={c_cold:>5} ms ({:>5.2}%)",
            (c_cold as f64 / w_cold.max(0.001)) * 100.0
        );

        app.draw_test_frame(&mut terminal).expect("prime warm md");
        let cpu_warm = read_proc_cpu_ms();
        let wall_warm = Instant::now();
        for _ in 0..50 {
            app.draw_test_frame(&mut terminal).expect("warm md frame");
        }
        let w_warm = wall_warm.elapsed().as_secs_f64() * 1e3;
        let c_warm = read_proc_cpu_ms().saturating_sub(cpu_warm);
        println!(
            "[bench] bench_c_cpu        | window={label}_warm_50   | wall={w_warm:>7.1} ms | cpu={c_warm:>5} ms ({:>5.2}%)",
            (c_warm as f64 / w_warm.max(0.001)) * 100.0
        );
    }
}

#[tokio::test]
#[ignore]
async fn bench_d_tui_rendering() {
    let temp = TempBenchDir::new("tui");
    let ws = temp.path().to_string_lossy().to_string();
    let paths = StorePaths::in_dir(&temp.path().join("store"));
    let (mut app, _rx) =
        App::new_for_bench(AppConfig::default(), Theme::default(), ws.clone(), paths);
    let mut terminal = Terminal::new(TestBackend::new(140, 42)).expect("create terminal");

    println!("[bench] === bench_d_tui_rendering (140x42) ===");

    let datasets = [
        ("empty", gen_empty(&ws)),
        ("chat_100", gen_chat_100(&ws)),
        ("chat_1000", gen_chat_1000(&ws)),
        ("chat_10000", gen_chat_10000(&ws)),
        ("long_markdown", gen_long_markdown(&ws)),
        ("large_code_blocks", gen_large_code_blocks(&ws)),
        ("cyrillic_unicode", gen_cyrillic_unicode(&ws)),
        ("long_spaceless_lines", gen_long_spaceless_lines(&ws)),
    ];

    for (name, thread) in &datasets {
        app.bench_clear_md_cache();
        app.bench_set_thread(thread.clone());

        let t_cold = Instant::now();
        app.draw_test_frame(&mut terminal).expect("cold frame");
        let cold_us = t_cold.elapsed().as_secs_f64() * 1e6;

        let mut warm_samples = Vec::with_capacity(20);
        for _ in 0..20 {
            let t_w = Instant::now();
            app.draw_test_frame(&mut terminal).expect("warm frame");
            warm_samples.push(t_w.elapsed().as_secs_f64() * 1e6);
        }
        let blocks = app.bench_feed_blocks_len();
        let cache_len = app.bench_md_cache_len();
        if !thread.messages.is_empty() {
            assert!(blocks > 0);
        }
        print_latency_row(
            "bench_d_render",
            &format!("{name}_cold"),
            &[cold_us],
            &format!("blocks={blocks} cache={cache_len}"),
        );
        print_latency_row(
            "bench_d_render",
            &format!("{name}_warm"),
            &warm_samples,
            &format!("blocks={blocks} cache={cache_len}"),
        );
    }

    // Unchanged-message re-processing cost on chat_10000 (spinner / busy label updates).
    app.bench_set_thread(datasets[3].1.clone());
    app.draw_test_frame(&mut terminal)
        .expect("prime chat_10000");
    app.bench_set_busy(Some("Working"));
    let mut spinner_samples = Vec::with_capacity(20);
    for _ in 0..20 {
        app.bench_bump_spinner();
        let t = Instant::now();
        app.draw_test_frame(&mut terminal).expect("spinner frame");
        spinner_samples.push(t.elapsed().as_secs_f64() * 1e6);
    }
    app.bench_set_busy(None);
    print_latency_row(
        "bench_d_render",
        "chat_10000_spinner_warm",
        &spinner_samples,
        "busy_spinner_tick",
    );

    // Terminal resize sequence on chat_1000 and chat_10000.
    let sizes = [(140, 42), (100, 30), (180, 50), (80, 24)];
    for (name, idx) in [("chat_1000", 2usize), ("chat_10000", 3usize)] {
        app.bench_set_thread(datasets[idx].1.clone());
        let mut resize_samples = Vec::with_capacity(sizes.len());
        for &(w, h) in &sizes {
            let mut rterm = Terminal::new(TestBackend::new(w, h)).expect("resize terminal");
            let t = Instant::now();
            app.bench_handle_term_event(Event::Resize(w, h));
            app.draw_test_frame(&mut rterm).expect("resize frame");
            resize_samples.push(t.elapsed().as_secs_f64() * 1e6);
        }
        print_latency_row(
            "bench_d_render",
            &format!("{name}_resize_seq"),
            &resize_samples,
            "140x42->100x30->180x50->80x24",
        );
    }

    // 50 scroll steps on chat_1000 and chat_10000.
    for (name, idx) in [("chat_1000", 2usize), ("chat_10000", 3usize)] {
        app.bench_set_thread(datasets[idx].1.clone());
        app.draw_test_frame(&mut terminal).expect("prime scroll");
        let max_scroll = app.bench_scroll_max().max(1);
        let mut scroll_samples = Vec::with_capacity(50);
        for step in 0..50 {
            let pos = (step * max_scroll) / 49;
            app.bench_set_scroll_anchor(Some(pos));
            let t = Instant::now();
            app.draw_test_frame(&mut terminal).expect("scroll step");
            scroll_samples.push(t.elapsed().as_secs_f64() * 1e6);
        }
        print_latency_row(
            "bench_d_render",
            &format!("{name}_scroll_50"),
            &scroll_samples,
            &format!("max_scroll={max_scroll}"),
        );
    }

    // diff_modal 5,000-line diff render.
    app.bench_set_thread(datasets[1].1.clone());
    app.bench_open_diff_modal_entries(gen_diff_entries_5000_lines());
    let mut diff_samples = Vec::with_capacity(30);
    for step in 0..30 {
        app.bench_set_diff_scroll(step * 150);
        let t = Instant::now();
        app.draw_test_frame(&mut terminal).expect("diff frame");
        diff_samples.push(t.elapsed().as_secs_f64() * 1e6);
    }
    app.bench_close_all_modals();
    print_latency_row(
        "bench_d_render",
        "diff_modal_5000_lines",
        &diff_samples,
        "scroll_steps=30",
    );
}

#[tokio::test]
#[ignore]
async fn bench_e_history() {
    let temp = TempBenchDir::new("history");
    let ws = temp.path().to_string_lossy().to_string();
    let paths = StorePaths::in_dir(&temp.path().join("store"));
    let _entries = gen_many_saved_chats(&paths, &ws, 200);

    println!("[bench] === bench_e_history ===");

    let mut list_samples = Vec::with_capacity(5);
    for _ in 0..5 {
        let t = Instant::now();
        let res = list_all_chats_in(&paths, "__nonexistent_agy_bin__").await;
        assert!(res.items.len() >= 200);
        list_samples.push(t.elapsed().as_secs_f64() * 1e6);
    }
    print_latency_row(
        "bench_e_history",
        "list_all_chats_in (200)",
        &list_samples,
        "no_agy",
    );

    // 20 switches between 5 saved 500-message threads.
    let (mut app, _rx) = App::new_for_bench(
        AppConfig::default(),
        Theme::default(),
        ws.clone(),
        paths.clone(),
    );
    let mut terminal = Terminal::new(TestBackend::new(140, 42)).expect("create terminal");
    let mut switch_entries = Vec::with_capacity(5);
    for i in 0..5 {
        let id = format!("44444444-4444-4444-8444-{i:012}");
        let mut t = gen_chat_n(&ws, 500, &format!("hist_sw_{i}"));
        t.id = id.clone();
        t.title = format!("History Switch {i}");
        save_thread_to_dir(&paths.threads_dir, &t).expect("save switch thread");
        switch_entries.push(ChatListEntry {
            id: id.clone(),
            title: t.title,
            updated_at: "2026-01-15 10:00".to_string(),
            sort_ts: t.updated_at.timestamp(),
            kind: ThreadKind::Mix,
            agy_id: None,
            codex_id: None,
            duo_thread_id: Some(id),
            workspaces: vec![ws.clone()],
            pinned: false,
        });
    }
    let mut switch_samples = Vec::with_capacity(20);
    for step in 0..20 {
        let entry = switch_entries[step % switch_entries.len()].clone();
        let t = Instant::now();
        app.bench_open_chat_entry(entry);
        app.draw_test_frame(&mut terminal).expect("switch draw");
        switch_samples.push(t.elapsed().as_secs_f64() * 1e6);
    }
    print_latency_row(
        "bench_e_history",
        "chat_switch_500_msgs",
        &switch_samples,
        "20 switches / 5 threads",
    );

    // JSON write/read and DuoThread::clone for 100 / 1,000 / 10,000 msgs.
    let io_dir = temp.path().join("io_threads");
    fs::create_dir_all(&io_dir).expect("create io_dir");
    for (name, thread) in [
        ("100", gen_chat_100(&ws)),
        ("1000", gen_chat_1000(&ws)),
        ("10000", gen_chat_10000(&ws)),
    ] {
        let mut write_samples = Vec::with_capacity(5);
        let mut read_samples = Vec::with_capacity(5);
        for _ in 0..5 {
            let tw = Instant::now();
            save_thread_to_dir(&io_dir, &thread).expect("save thread json");
            write_samples.push(tw.elapsed().as_secs_f64() * 1e6);

            let tr = Instant::now();
            let loaded = load_duo_thread_from(&io_dir, &thread.id).expect("load thread json");
            assert_eq!(loaded.messages.len(), thread.messages.len());
            read_samples.push(tr.elapsed().as_secs_f64() * 1e6);
        }
        let json_bytes = fs::metadata(io_dir.join(format!("{}.json", thread.id)))
            .expect("json file metadata")
            .len();

        let mut clone_samples = Vec::with_capacity(20);
        for _ in 0..20 {
            let tc = Instant::now();
            let cloned = black_box(thread.clone());
            clone_samples.push(tc.elapsed().as_secs_f64() * 1e6);
            drop(cloned);
        }

        print_latency_row(
            "bench_e_history",
            &format!("json_write_{name}"),
            &write_samples,
            &format!("bytes={json_bytes}"),
        );
        print_latency_row(
            "bench_e_history",
            &format!("json_read_{name}"),
            &read_samples,
            &format!("bytes={json_bytes}"),
        );
        print_latency_row(
            "bench_e_history",
            &format!("thread_clone_{name}"),
            &clone_samples,
            &format!("msgs={}", thread.messages.len()),
        );
    }

    // HistoryStore 100 rapid save_thread(thread.clone()) calls on a 1,000-msg thread.
    let store_paths = StorePaths::in_dir(&temp.path().join("rapid_store"));
    let mut store = HistoryStore::new(store_paths.clone(), |err| {
        panic!("unexpected HistoryStore error: {err}");
    });
    let mut thread_1000 = gen_chat_1000(&ws);
    thread_1000.id = "55555555-5555-4555-8555-000000000001".to_string();

    let rss_before = read_proc_mem().rss_kib;
    let mut rss_peak = rss_before;
    let t_enqueue = Instant::now();
    for _ in 0..100 {
        store
            .save_thread(thread_1000.clone())
            .expect("enqueue save_thread");
        rss_peak = rss_peak.max(read_proc_mem().rss_kib);
    }
    let enqueue_us = t_enqueue.elapsed().as_secs_f64() * 1e6;

    let t_flush = Instant::now();
    store
        .flush_handle()
        .flush()
        .await
        .expect("flush rapid saves");
    let flush_us = t_flush.elapsed().as_secs_f64() * 1e6;
    let rss_after = read_proc_mem().rss_kib;
    rss_peak = rss_peak.max(rss_after);

    let saved =
        load_duo_thread_from(&store_paths.threads_dir, &thread_1000.id).expect("saved thread");
    assert_eq!(saved.messages.len(), 1000);
    println!(
        "[bench] bench_e_history    | rapid_100_saves_1000msg | enqueue={:.2} ms | flush={:.2} ms | rss_before={rss_before} KiB | rss_peak={rss_peak} KiB | rss_after={rss_after} KiB",
        enqueue_us / 1_000.0,
        flush_us / 1_000.0
    );
}

#[tokio::test]
#[ignore]
async fn bench_f_streaming() {
    let temp = TempBenchDir::new("streaming");
    let ws = temp.path().to_string_lossy().to_string();
    let paths = StorePaths::in_dir(&temp.path().join("store"));
    let mut terminal = Terminal::new(TestBackend::new(140, 42)).expect("create terminal");

    println!("[bench] === bench_f_streaming ===");
    println!(
        "[bench] note: 'e2e' measures handle_app_event + draw_test_frame; 'events_only' is a microbenchmark without rendering"
    );

    // 1. Single TextDelta -> handle_app_event -> draw_test_frame as reply grows to ~20 KB across 500 deltas.
    let (mut app_grow, _rx1) = App::new_for_bench(
        AppConfig::default(),
        Theme::default(),
        ws.clone(),
        paths.clone(),
    );
    app_grow.bench_set_thread(gen_empty(&ws));
    let turn_id = start_active_stream(&mut app_grow, AgentKind::Gemini);
    let mut grow_samples = Vec::with_capacity(500);
    for i in 0..500 {
        let delta = if i % 20 == 0 {
            format!("\n## Block {i:03}\n- item `k_{i}` value **ok**\n")
        } else {
            format!("token_{i:03} word_`c{}` alpha beta gamma. ", i % 9)
        };
        let t = Instant::now();
        app_grow.bench_handle_app_event(AppEvent::SingleBackend(
            turn_id,
            AgentKind::Gemini,
            BackendEvent::TextDelta(delta),
        ));
        app_grow
            .draw_test_frame(&mut terminal)
            .expect("grow stream frame");
        grow_samples.push(t.elapsed().as_secs_f64() * 1e6);
    }
    assert!(app_grow.bench_feed_blocks_len() > 0);
    print_latency_row(
        "bench_f_streaming",
        "e2e_grow_to_20KB_500",
        &grow_samples,
        "all_500",
    );
    print_latency_row(
        "bench_f_streaming",
        "e2e_grow_first_50",
        &grow_samples[..50],
        "early_reply",
    );
    print_latency_row(
        "bench_f_streaming",
        "e2e_grow_last_50",
        &grow_samples[450..],
        "~20KB_reply",
    );

    // 2. Burst comparison on 500 queued tiny deltas: per-event redraw vs batched redraw.
    let deltas = gen_streaming_deltas();
    let burst_500 = &deltas[..500];

    let (mut app_per_ev, _rx2) = App::new_for_bench(
        AppConfig::default(),
        Theme::default(),
        ws.clone(),
        paths.clone(),
    );
    app_per_ev.bench_set_thread(gen_empty(&ws));
    let t_per_ev_id = start_active_stream(&mut app_per_ev, AgentKind::Gemini);
    let wall_per_ev = Instant::now();
    for chunk in burst_500 {
        app_per_ev.bench_handle_app_event(AppEvent::SingleBackend(
            t_per_ev_id,
            AgentKind::Gemini,
            BackendEvent::TextDelta(chunk.clone()),
        ));
        app_per_ev
            .draw_test_frame(&mut terminal)
            .expect("burst per-event frame");
    }
    let per_ev_ms = wall_per_ev.elapsed().as_secs_f64() * 1e3;

    let (mut app_batch, _rx3) = App::new_for_bench(
        AppConfig::default(),
        Theme::default(),
        ws.clone(),
        paths.clone(),
    );
    app_batch.bench_set_thread(gen_empty(&ws));
    let t_batch_id = start_active_stream(&mut app_batch, AgentKind::Gemini);
    let wall_batch = Instant::now();
    for chunk in burst_500 {
        app_batch.bench_handle_app_event(AppEvent::SingleBackend(
            t_batch_id,
            AgentKind::Gemini,
            BackendEvent::TextDelta(chunk.clone()),
        ));
    }
    app_batch
        .draw_test_frame(&mut terminal)
        .expect("burst batched final frame");
    let batch_ms = wall_batch.elapsed().as_secs_f64() * 1e3;
    let speedup = per_ev_ms / batch_ms.max(0.001);
    println!(
        "[bench] bench_f_streaming  | burst_500_e2e_per_ev   | total={per_ev_ms:>8.2} ms | per_ev={:>7.1} us | redraws=500",
        (per_ev_ms * 1000.0) / 500.0
    );
    println!(
        "[bench] bench_f_streaming  | burst_500_e2e_batched  | total={batch_ms:>8.2} ms | per_ev={:>7.1} us | redraws=1   | speedup={speedup:.2}x",
        (batch_ms * 1000.0) / 500.0
    );

    // 3. Real end-to-end App::run_loop burst test (500 pre-enqueued deltas).
    let (mut app_loop, rx_loop) = App::new_for_bench(
        AppConfig::default(),
        Theme::default(),
        ws.clone(),
        paths.clone(),
    );
    app_loop.bench_set_thread(gen_empty(&ws));
    let t_loop_id = start_active_stream(&mut app_loop, AgentKind::Gemini);
    let expected_len: usize = burst_500.iter().map(|c| c.len()).sum();
    app_loop.bench_clear_redraw();
    let tx_loop = app_loop.bench_sender();
    for chunk in burst_500 {
        tx_loop
            .send(AppEvent::SingleBackend(
                t_loop_id,
                AgentKind::Gemini,
                BackendEvent::TextDelta(chunk.clone()),
            ))
            .expect("enqueue burst delta");
    }
    let mut pending_events = futures::stream::pending::<std::io::Result<crossterm::event::Event>>();
    let mut loop_redraws = 0usize;
    let wall_loop = Instant::now();
    app_loop
        .bench_run_loop(rx_loop, &mut pending_events, |a| {
            loop_redraws += 1;
            a.draw_test_frame(&mut terminal)?;
            if a.bench_last_msg_len() >= expected_len {
                a.bench_quit();
            }
            Ok(())
        })
        .await
        .expect("run_loop burst");
    let loop_ms = wall_loop.elapsed().as_secs_f64() * 1e3;
    println!(
        "[bench] bench_f_streaming  | run_loop_burst_500     | total={loop_ms:>8.2} ms | per_ev={:>7.1} us | redraws={loop_redraws}",
        (loop_ms * 1000.0) / 500.0
    );

    // 4. 2,000 tiny 4-byte deltas: event-processing-only microbenchmark + 1 final redraw.
    let (mut app_2k, _rx4) =
        App::new_for_bench(AppConfig::default(), Theme::default(), ws.clone(), paths);
    app_2k.bench_set_thread(gen_empty(&ws));
    let t_2k_id = start_active_stream(&mut app_2k, AgentKind::Gpt);
    let tiny_chunks: Vec<String> = (0..2000)
        .map(|i| match i % 4 {
            0 => "ab c".to_string(),
            1 => "de\nf".to_string(),
            2 => "`xy`".to_string(),
            _ => "1234".to_string(),
        })
        .collect();

    let t_events = Instant::now();
    for chunk in &tiny_chunks {
        app_2k.bench_handle_app_event(AppEvent::SingleBackend(
            t_2k_id,
            AgentKind::Gpt,
            BackendEvent::TextDelta(chunk.clone()),
        ));
    }
    let events_only_ms = t_events.elapsed().as_secs_f64() * 1e3;

    let t_final_draw = Instant::now();
    app_2k
        .draw_test_frame(&mut terminal)
        .expect("2k final frame");
    let final_draw_ms = t_final_draw.elapsed().as_secs_f64() * 1e3;
    assert!(app_2k.bench_feed_blocks_len() > 0);
    println!(
        "[bench] bench_f_streaming  | 2000x4B_events_only    | events={events_only_ms:>7.2} ms ({:.2} us/ev) | final_draw={final_draw_ms:>7.2} ms | total_batched={:.2} ms",
        (events_only_ms * 1000.0) / 2000.0,
        events_only_ms + final_draw_ms
    );
}
