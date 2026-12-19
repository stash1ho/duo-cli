mod app;
mod backend;
mod complete;
mod config;
mod orchestrator;
mod platform;
mod quota;
mod sanitize;
mod store;
mod theme;
mod types;
mod ui;

use app::{App, AppEvent};
use config::AppConfig;
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use std::env;
use std::io;
use std::path::PathBuf;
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
            "--dir" => {
                out.dir = args.next();
            }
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
            "--mode" => {
                if let Some(m) = args.next() {
                    out.mode = match m.to_ascii_lowercase().as_str() {
                        "gemini" | "agy" => Some(ChatMode::Gemini),
                        "gpt" | "codex" => Some(ChatMode::Gpt),
                        "orch" | "orchestrator" => Some(ChatMode::Orch),
                        _ => None,
                    };
                }
            }
            other => {
                eprintln!("Unknown argument: {other}. Use --help.");
                return Err(1);
            }
        }
    }
    Ok(out)
}

fn restore_terminal() {
    use std::io::Write;
    let mut stdout = io::stdout();
    let _ = stdout.write_all(b"\x1b]8;;\x1b\\\x1b]22;\x1b\\");
    let _ = stdout.flush();
    let _ = disable_raw_mode();
    let _ = execute!(
        stdout,
        LeaveAlternateScreen,
        DisableMouseCapture,
        DisableBracketedPaste
    );
}

#[tokio::main]
async fn main() -> io::Result<()> {
    let cli = match parse_args() {
        Ok(c) => c,
        Err(code) => std::process::exit(code),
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

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(
        stdout,
        EnterAlternateScreen,
        EnableMouseCapture,
        EnableBracketedPaste
    )?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let (tx, rx) = mpsc::unbounded_channel::<AppEvent>();
    let mut app = App::new(
        config,
        theme,
        workspace,
        cli.mode,
        cli.resume,
        cli.continue_last,
        cli.open_history,
        tx,
    );
    let run_res = app.run(&mut terminal, rx).await;

    restore_terminal();
    let _ = terminal.show_cursor();

    run_res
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
}
