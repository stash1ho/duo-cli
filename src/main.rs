mod actions;
mod app;
mod backend;
mod complete;
mod config;
mod format;
mod orchestrator;
#[cfg(test)]
mod perf_bench;
mod platform;
mod quota;
mod sanitize;
mod store;
mod theme;
mod types;
mod ui;

use app::{App, AppEvent};
use config::AppConfig;
use platform::{enter_terminal, restore_terminal};
use std::env;
use std::path::PathBuf;
use std::process::ExitCode;
use theme::Theme;
use tokio::sync::mpsc;
use types::ChatMode;

struct CliArgs {
    dir: Option<String>,
    resume: Option<String>,
    continue_last: bool,
    open_history: bool,
    mode: Option<ChatMode>,
}

fn parse_args() -> Result<CliArgs, i32> {
    parse_args_from(env::args().skip(1))
}

fn parse_args_from<I, S>(iter: I) -> Result<CliArgs, i32>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut args = iter.into_iter().map(Into::into).peekable();
    let mut out = CliArgs {
        dir: None,
        resume: None,
        continue_last: false,
        open_history: false,
        mode: None,
    };

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!(
                    "duo — minimalist Rust TUI orchestrator for Gemini (agy) and GPT (codex)\n\n\
USAGE:\n  duo [OPTIONS]\n\n\
OPTIONS:\n  --dir <PATH>               Working directory for agents (default: current dir)\n  -c, --continue             Open the latest conversation (in current dir or recent)\n  -r, --resume [ID]          Open chat history (/chats), or resume conversation by ID\n  --mode <gemini|gpt|orch>   Initial mode (default from ~/.config/duo/config.toml)\n  -V, --version              Print version\n  -h, --help                 Print this help"
                );
                return Err(0);
            }
            "-V" | "--version" => {
                println!("duo {}", env!("CARGO_PKG_VERSION"));
                return Err(0);
            }
            "--dir" => match args.next() {
                Some(d) => out.dir = Some(d),
                None => {
                    eprintln!("Missing value for --dir. Use --help.");
                    return Err(1);
                }
            },
            "-c" | "--continue" => {
                out.continue_last = true;
            }
            "--resume" | "-r" => {
                if args.peek().is_some_and(|next| !next.starts_with('-')) {
                    out.resume = args.next();
                } else {
                    out.open_history = true;
                }
            }
            "--mode" => match args.next() {
                Some(m) => {
                    out.mode = Some(match m.to_ascii_lowercase().as_str() {
                        "gemini" | "agy" => ChatMode::Gemini,
                        "gpt" | "codex" => ChatMode::Gpt,
                        "orch" | "orchestrator" => ChatMode::Orch,
                        other => {
                            eprintln!(
                                "Unknown --mode value: {other}. Expected gemini, gpt, or orch."
                            );
                            return Err(1);
                        }
                    });
                }
                None => {
                    eprintln!("Missing value for --mode. Expected gemini, gpt, or orch.");
                    return Err(1);
                }
            },
            other => {
                eprintln!("Unknown argument: {other}. Use --help.");
                return Err(1);
            }
        }
    }
    Ok(out)
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = match parse_args() {
        Ok(c) => c,
        Err(code) => return ExitCode::from(code as u8),
    };

    let workspace_raw = cli
        .dir
        .map(PathBuf::from)
        .or_else(|| env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let workspace = std::fs::canonicalize(&workspace_raw)
        .unwrap_or(workspace_raw)
        .to_string_lossy()
        .to_string();

    let config = AppConfig::load_or_create();
    let theme = Theme::load_or_create();

    // Ensure terminal is always restored on panic.
    let orig_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal();
        orig_hook(info);
    }));

    let mut terminal = match enter_terminal() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("duo: {e}");
            return ExitCode::FAILURE;
        }
    };
    let (tx, rx) = mpsc::unbounded_channel::<AppEvent>();
    let mut app = App::new(
        config,
        theme,
        workspace,
        app::StartupOptions {
            mode: cli.mode,
            resume: cli.resume,
            continue_last: cli.continue_last,
            open_history: cli.open_history,
        },
        tx,
    );
    let run_res = app.run(&mut terminal, rx).await;

    restore_terminal();
    let _ = terminal.show_cursor();

    if let Err(e) = run_res {
        eprintln!("duo: {}", sanitize::redact_diagnostic(&e.to_string()));
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_cli_continue_and_resume_flags() {
        let c = parse_args_from(["-c"]).unwrap();
        assert!(c.continue_last);
        assert!(!c.open_history);
        assert!(c.resume.is_none());

        let r_hist = parse_args_from(["-r"]).unwrap();
        assert!(r_hist.open_history);
        assert!(r_hist.resume.is_none());

        let r_id = parse_args_from(["-r", "abc123"]).unwrap();
        assert!(!r_id.open_history);
        assert_eq!(r_id.resume.as_deref(), Some("abc123"));

        let r_mode = parse_args_from(["-r", "--mode", "gpt"]).unwrap();
        assert!(r_mode.open_history);
        assert!(r_mode.resume.is_none());
        assert_eq!(r_mode.mode, Some(ChatMode::Gpt));
    }

    #[test]
    fn test_parse_cli_rejects_invalid_or_missing_mode_and_dir() {
        assert_eq!(parse_args_from(["--mode", "invalid"]).err(), Some(1));
        assert_eq!(parse_args_from(["--mode"]).err(), Some(1));
        assert_eq!(parse_args_from(["--dir"]).err(), Some(1));
    }
}
