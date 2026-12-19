<div align="center">

# duo

**Minimalist, blazing-fast Rust TUI orchestrator for Gemini (`agy`) and GPT (`codex`)**

**English** · [Русский](README.ru.md)

[![CI](https://github.com/stash1ho/duo-cli/actions/workflows/ci.yml/badge.svg)](https://github.com/stash1ho/duo-cli/actions/workflows/ci.yml)
![Rust](https://img.shields.io/badge/Rust-2021-orange?logo=rust&logoColor=white)
![Ratatui](https://img.shields.io/badge/TUI-Ratatui%200.29-1f6feb)
![Tests](https://img.shields.io/badge/tests-97%20passing-brightgreen)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

[Features](#key-features) · [Quick Start](#quick-start) · [Architecture](#architecture) · [Controls](#controls) · [Configuration](#configuration) · [Testing](#testing--ci)

</div>

---

`duo` is a lightweight terminal interface written in **Rust + Ratatui + Tokio** that sits directly on top of your official `agy` (Gemini) and `codex` (GPT) CLIs. Instead of wrapping APIs or duplicating configs, it keeps **100% of your native subscriptions, skills, MCP servers, and local conversation histories** — and lets both agents collaborate in a single chat session.

## Key Features

- **Native CLI Integration** — preserves official `agy` and `codex` auth, skills, MCP servers, and local chat storage with zero extra proxy layer.
- **Three Modes in One Chat (`Shift+Tab`)** — switch seamlessly between `[Gemini]`, `[GPT]`, and `[Orch]` inside the same thread.
- **Bidirectional Orchestration (`Ctrl+O`)** — run `Gemini → GPT` or `GPT → Gemini` in a structured **Plan → Execute → Review** loop with configurable iteration caps, optional plan confirmation, and instant cancellation (`Esc`).
- **Seamless Model Handoff (`[MIX]`)** — continue existing `[AGY]` or `[GPT]` sessions and hand off context (`<handoff_context>`) when switching models.
- **Unified History & Session Tools (`/chats`)** — browse `[AGY]`, `[GPT]`, and `[MIX]` threads in one list with workspace filters, pin/rename/delete, in-chat search (`Ctrl+F`), `/fork`, and Markdown `/export`.
- **Interactive Settings & Per-Project Overrides (`/settings`)** — 4-tab modal backed by atomic saves to `~/.config/duo/config.toml` plus optional project-local `.duo.toml`.
- **Developer Ergonomics** — colorized diff viewer (`/diff`), built-in `! bash` runner, model & reasoning effort picker (`Ctrl+P`), 5h/7d quota monitor (`/usage`), safety modes (`Plan` / `Safe` / `Auto`), customizable themes (`theme.toml`), and smooth ~60 FPS kinetic scrolling.

> [!TIP]
> Start `duo` inside any project directory with `duo -c` to jump straight back into your latest local conversation, or drop a `.duo.toml` in the repo root to pin project defaults.

## Quick Start

**Prerequisites**
- Rust toolchain (edition 2021)
- Installed and authenticated `agy` and/or `codex` CLI in `PATH`

**Build & Run**

```bash
git clone https://github.com/stash1ho/duo-cli.git
cd duo-cli
cargo build --release
./target/release/duo
```

Or install directly into `~/.cargo/bin`:

```bash
cargo install --path .
```

### CLI Options

| Flag | Description |
| --- | --- |
| `--dir <PATH>` | Working directory for agents (default: current directory) |
| `-c`, `--continue` | Resume the latest conversation (current workspace or most recent) |
| `-r`, `--resume [ID]` | Open chat history (`/chats`), or resume a specific conversation by ID |
| `--mode <gemini\|gpt\|orch>` | Initial chat mode (overrides `~/.config/duo/config.toml`) |
| `-V`, `--version` | Print version |
| `-h`, `--help` | Print CLI help |

## Architecture

```mermaid
flowchart TB
  TUI["TUI Layer (Ratatui + Crossterm)"] <-->|"events & state"| Core["App & Orchestrator"]
  Core --> Agy["backend/agy.rs (Gemini CLI)"]
  Core --> Codex["backend/codex.rs (Codex CLI)"]
  Core --> Bash["backend/bash.rs (Shell runner)"]
  Agy --> San["sanitize.rs & store.rs"]
  Codex --> San
  San --> Store["Unified History: [AGY] / [GPT] / [MIX]"]
```

| Module | Responsibility |
| --- | --- |
| `src/main.rs` | CLI flag parsing, terminal lifecycle, and Tokio runtime setup |
| `src/app.rs` | Application state machine, input handling, and command dispatch |
| `src/orchestrator.rs` | Bidirectional `Plan → Execute → Review` loop and `<handoff_context>` builder |
| `src/backend/agy.rs` | Subprocess spawning, streaming, and event parsing for Gemini (`agy`) |
| `src/backend/codex.rs` | Subprocess spawning, JSON-stream parsing, and event handling for Codex (`codex`) |
| `src/backend/bash.rs` | Integrated `! bash` command execution with output limits |
| `src/store.rs` | Discovery and normalization of local `agy`/`codex` chats plus `[MIX]` persistence |
| `src/sanitize.rs` | Streaming cleanup of internal tags, hidden reasoning, and citation markers |
| `src/quota.rs` | 5h/7d Codex quota reader and AGY usage statistics |
| `src/config.rs`, `src/theme.rs` | Global (`config.toml`), per-project (`.duo.toml`), and theme (`theme.toml`) loaders |
| `src/ui/` | Markdown/link renderer, chat list, diff viewer, model/theme pickers, and modals |

## Controls

### Keybindings

| Key | Action |
| --- | --- |
| `Enter` | Send message (`Shift+Enter` / `Alt+Enter` for newline) |
| `Shift+Tab` | Cycle mode (`Gemini` → `GPT` → `Orch`) |
| `Tab` | Autocomplete `/` commands or `@` file references |
| `Ctrl+O` | Flip orchestrator direction (`Gemini → GPT` ↔ `GPT → Gemini`) |
| `Ctrl+S` | Cycle safety mode (`Plan` → `Safe` → `Auto`) |
| `Ctrl+H` | Open unified chat history (`[AGY]`, `[GPT]`, `[MIX]`) |
| `Ctrl+P` / `F2` / `Alt+M` | Open model & reasoning effort picker |
| `Ctrl+F` (`n` / `N`) | Search inside current chat and jump between matches |
| `Ctrl+T` | Toggle collapsed/expanded tool call blocks |
| `Ctrl+N` | Start a new conversation |
| `?` | Open interactive keybindings & commands reference |
| `Esc` | Stop active generation/orchestration or close modal |
| `Ctrl+C` / `Ctrl+Q` | Quit `duo` |
| `PageUp` / `PageDown` / Mouse | Smooth-scroll chat history |

### Slash Commands

| Command | Purpose |
| --- | --- |
| `/gemini`, `/gpt`, `/orch` | Switch active agent mode |
| `/chats` | Open unified history (scope & model filters, pin/rename/delete) |
| `/model`, `/theme`, `/settings` | Pick models, switch theme, or configure all 4 settings tabs |
| `/diff`, `/find`, `/tasks` | View edited-file diffs, search conversation, toggle task panel |
| `/usage`, `/keys`, `/help` | Inspect quotas & stats, open keybinding cheatsheet |
| `/fork`, `/export [path]`, `/new`, `/clear` | Branch chat, export to Markdown, reset or start new session |
| `/bash` | Run shell commands inline (also available via `! <cmd>`) |

## Configuration

<details>
<summary>Config files & per-project overrides</summary>

- **Global settings:** `~/.config/duo/config.toml` — managed interactively via `/settings` (startup action, default mode, safety mode, orchestration iteration cap, handoff limit, smooth scroll, binary paths, notifications).
- **Color theme:** `~/.config/duo/theme.toml` — managed via `/theme` or edited directly.
- **Project override:** `.duo.toml` in a repository root — override default mode, safety level, model, or orchestration limits for a specific project.

</details>

> [!NOTE]
> See [ROADMAP.md](ROADMAP.md) for the completed Stage 9–12 design checklist (interactive settings, search/fork/export, `.duo.toml`, diff viewer, kinetic scrolling, and keybinding profiles).

## Testing & CI

```bash
cargo test --all-targets
```

- **97 unit tests** covering output sanitization (`sanitize.rs`), session store parsing (`store.rs`), markdown & link rendering (`ui/markdown.rs`), chat list filters (`ui/chat_list.rs`), model picker (`ui/model_picker.rs`), and orchestration helpers.
- **GitHub Actions CI** ([`.github/workflows/ci.yml`](.github/workflows/ci.yml)) runs `cargo check --all-targets`, `cargo test --all-targets`, and `cargo clippy --all-targets` on every push to `main` and pull request.

## License

Released under the [MIT License](LICENSE).
