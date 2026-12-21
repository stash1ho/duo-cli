<div align="center">

# duo

**Minimalist, blazing-fast Rust TUI orchestrator for Gemini (`agy`) and GPT (`codex`)**

**English** · [Русский](README.ru.md)

[![CI](https://github.com/stash1ho/duo-cli/actions/workflows/ci.yml/badge.svg)](https://github.com/stash1ho/duo-cli/actions/workflows/ci.yml)
![Rust](https://img.shields.io/badge/Rust-2021-orange?logo=rust&logoColor=white)
![Ratatui](https://img.shields.io/badge/TUI-Ratatui%200.29-1f6feb)
![Tests](https://img.shields.io/badge/tests-145%20passing-brightgreen)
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
- **Interactive Settings & Per-Project Overrides (`/settings`)** — six settings sections backed by atomic saves to `~/.config/duo/config.toml` plus optional project-local `.duo.toml`.
- **Developer Ergonomics** — colorized diff viewer (`/diff`), built-in `! bash` runner, model & reasoning effort picker (`Alt+M` / `F2`), 5h/7d quota monitor (`/usage`), safety modes (`Plan` / `Safe` / `Auto`), customizable themes (`theme.toml`), and smooth ~60 FPS kinetic scrolling.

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

[Module map and message lifecycle](ARCHITECTURE.md)

```mermaid
flowchart TB
  Main["main.rs"] --> App["app/"]
  App --> UI["ui/"]
  UI --> Markdown["ui/markdown/"]
  Markdown --> San["sanitize/"]
  App --> Platform["platform/"]
  App --> Store["store/"]
  App --> Orchestrator["orchestrator/"]
  Orchestrator --> Backend["backend/mod.rs"]
  App --> Backend
  Backend --> Agy["backend/agy/ (Gemini CLI)"]
  Backend --> Codex["backend/codex/ (Codex CLI)"]
  App --> Bash["backend/bash.rs"]
```

| Module | Responsibility |
| --- | --- |
| [`src/main.rs`](src/main.rs) | CLI flag parsing, Tokio runtime setup and application startup |
| [`src/app/`](src/app/) | Application state machine, input handling, and command dispatch |
| [`src/orchestrator/`](src/orchestrator/) | Bidirectional `Plan → Execute → Review` loop |
| [`src/platform/`](src/platform/) | Terminal lifecycle, clipboard, links and OSC 8 |
| [`src/backend/mod.rs`](src/backend/mod.rs) | Backend selection and `<handoff_context>` construction |
| [`src/backend/agy/`](src/backend/agy/) | Subprocess spawning, streaming, and event parsing for Gemini (`agy`) |
| [`src/backend/codex/`](src/backend/codex/) | Subprocess spawning, JSON-stream parsing, and event handling for Codex (`codex`) |
| [`src/backend/bash.rs`](src/backend/bash.rs) | Integrated `! bash` command execution with output limits |
| [`src/store/`](src/store/) | Discovery and normalization of local `agy`/`codex` chats plus `[MIX]` persistence |
| [`src/sanitize/`](src/sanitize/) | Streaming cleanup of internal tags, hidden reasoning, and citation markers |
| [`src/quota.rs`](src/quota.rs) | 5h/7d Codex quota reader and AGY usage statistics |
| [`src/config/`](src/config/), [`src/theme.rs`](src/theme.rs) | Global (`config.toml`), per-project (`.duo.toml`), and theme (`theme.toml`) loaders |
| [`src/ui/`](src/ui/) | Markdown/link renderer, chat list, diff viewer, model/theme pickers, and modals |

## Controls

### Keybindings

| Key | Action |
| --- | --- |
| `Enter` | Send a message. Shift+Enter, Alt+Enter or Ctrl+J insert a newline |
| `Tab` | Complete a / command or @ path |
| `Ctrl+P` / `Alt+P` | Command palette |
| `Ctrl+R` / `Alt+H` | History. F3 or right-click opens chat actions |
| `Alt+M` / `F2` | Model and reasoning effort |
| `Shift+Tab` / `F5` | Gemini → GPT → Orch |
| `Ctrl+O` / `Alt+O` | Orchestration direction |
| `Alt+S` / `Ctrl+S` | Safety mode Plan → Safe → Auto |
| `Alt+I` / `Alt+↑` | Toggle send mode / recall last queued prompt |
| `Ctrl+N` / `Alt+N` | New chat |
| `Ctrl+F` / `Ctrl+/` / `Alt+/` | Search. F3 and Shift+F3 move between matches |
| `Ctrl+D` / `Alt+V` | View diff, press c to copy it |
| `Ctrl+G` / `Ctrl+T` | Task panel / tool details |
| `Ctrl+V` / `Ctrl+X` | Paste / cut selection or clear attachments |
| `Ctrl+Y` / `Ctrl+Shift+C` | Copy the last reply |
| `Alt+U` / `Alt+T` | Usage / theme |
| `F4` / `Alt+,` | Settings. Ctrl+S saves, Esc cancels |
| `F1` / `?` | Shortcut editor. The question mark works on empty input |
| `Alt+Z` / `F8` | Standard → Minimal → Focus → Standard |
| `PageUp` / `PageDown` / `Ctrl+End` | Scroll the feed / jump to bottom. Mouse wheel also works |
| `Esc` | Close a dialog or stop generation |
| `Ctrl+C` | Copies a selection, dismisses a dialog or stops generation first. When idle, press twice within 2.5 seconds to quit |
| `F10` / `Ctrl+Q` | Quit Duo |

These are the Standard defaults. See [all profiles, previews and Astra checks](docs/UX_REDESIGN_ASTRA.md). In Readline use Alt+/ for search and Alt+V for diff.

Standard shows both panels. Minimal hides shortcut hints. Focus also hides the header. Model, safety and quota information stays visible. Duo remembers your selection. Legacy `compact_ui = true` maps to Focus, `false` maps to Standard. Clearing a chat and resetting all shortcuts require confirmation with Cancel selected by default.

### Slash Commands

| Command | Purpose |
| --- | --- |
| `/palette` | Command palette |
| `/compact`, `/compact standard`, `/compact minimal`, `/compact focus` | Cycle or select a layout |
| `/gemini`, `/gpt`, `/orch [gemini\|gpt]` | Switch active agent mode and orchestrator direction |
| `/mode [plan\|safe\|auto]` | Switch safety mode |
| `/send-mode [queue\|immediate]`, `/immediate`, `/queue` | Control busy send behavior |
| `/plan-confirm` | Toggle orchestrator plan confirmation |
| `/project-config [status\|init\|reload]` | Manage project-local `.duo.toml` |
| `/img [path\|clear]` | Attach or clear pending images |
| `/chats` | Open unified history (scope & model filters, pin/rename/delete) |
| `/model`, `/theme`, `/settings` | Pick models, switch theme, or configure six settings sections |
| `/diff`, `/find`, `/tasks` | View edited-file diffs, search conversation, toggle task panel |
| `/usage`, `/keys`, `/help` | Inspect quotas & stats, open keybinding cheatsheet |
| `/fork [name]`, `/export [path]`, `/new`, `/clear`, `/quit` | Branch chat, export to Markdown, reset, start new session, or quit |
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

- **145 tests on Unix** covering output sanitization (`sanitize/`), session store parsing (`store/`), markdown & link rendering (`ui/markdown/`), chat-feed caching (`ui/cache.rs`, `ui/tests.rs`), chat list filters (`ui/chat_list.rs`), model picker (`ui/model_picker/`), modals & overlays (`app/tests/`), Ratatui frames, local CLI steer/cancel/permission fixtures, and full orchestration runs.
- **GitHub Actions CI** ([`.github/workflows/ci.yml`](.github/workflows/ci.yml)) runs `cargo fmt --all -- --check`, `cargo check --locked --all-targets`, `cargo test --locked --all-targets`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo build --locked --release` on every push to `main` and pull request.

## License

Released under the [MIT License](LICENSE).
