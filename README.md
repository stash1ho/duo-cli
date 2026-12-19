# duo — Minimalist Rust TUI for Gemini (`agy`) & GPT (`codex`)

Лёгкий, быстрый TUI-оркестратор на Rust + Ratatui поверх официальных CLI `agy` и `codex`.

## Возможности
- **100% нативные подписки, скилы, MCP и локальные чаты** (`agy` и `codex`).
- **3 режима в одном чате (`Shift+Tab` или `/gemini`, `/gpt`, `/orch`):** `[Gemini]`, `[GPT]`, `[Orch]`.
- **Двусторонняя оркестрация (`Ctrl+O`):** `Gemini → GPT` или `GPT → Gemini`, умный цикл `План → Исполнение → Ревью` (лимит итераций для защиты квот, опция подтверждения плана, мгновенная отмена по `Esc`).
- **Бесшовный свап с передачей контекста:** старые чаты `[AGY]` и `[GPT]` можно продолжить и превратить в `[MIX]` при смене модели.
- **Единая история (`Ctrl+H` / `/chats`)** и **выбор моделей + effort (`Ctrl+P` / `F2` / `/model`)**.
- **Лимиты и безопасность (`Ctrl+S`):** 5h/7d квоты Codex + статистика AGY, режимы `[Plan]` / `[Safe]` / `[Auto]`.
- **Кастомизируемое оформление:** `~/.config/duo/theme.toml`.

## Сборка и запуск

**Требования:**
- Rust toolchain (edition 2021)
- Установленные и авторизованные CLI `agy` и/или `codex` в `PATH`

```bash
git clone https://github.com/stash1ho/duo-cli.git
cd duo-cli
cargo build --release
./target/release/duo
```

Для установки бинарника в `~/.cargo/bin`:

```bash
cargo install --path .
```

## Архитектура

```text
┌──────────────────────────────────────────────────────────┐
│                 TUI (Ratatui + Crossterm)                │
│     markdown · chat_list · model_picker · modals · ui    │
└────────────────────────────┬─────────────────────────────┘
                             │ events / state
┌────────────────────────────▼─────────────────────────────┐
│                    App & Orchestrator                    │
│     app.rs · orchestrator.rs · quota.rs · config.rs      │
└───────┬────────────────────┼────────────────────┬────────┘
        │                    │                    │
┌───────▼───────┐   ┌────────▼────────┐   ┌───────▼────────┐
│  backend/agy  │   │  backend/codex  │   │  backend/bash  │
│  (Gemini CLI) │   │   (Codex CLI)   │   │ (shell runner) │
└───────┬───────┘   └────────┬────────┘   └────────────────┘
        └─────────┬──────────┘
        ┌─────────▼──────────┐
        │ sanitize.rs ·      │
        │ store.rs (unified  │
        │ [AGY]/[GPT]/[MIX]) │
        └────────────────────┘
```

| Модуль | Назначение |
| --- | --- |
| `src/main.rs` | Точка входа, инициализация терминала и Tokio runtime |
| `src/app.rs` | Главное состояние приложения, обработка событий и команд |
| `src/orchestrator.rs` | Двусторонний цикл `План → Исполнение → Ревью`, передача контекста (`<handoff_context>`) |
| `src/backend/agy.rs`, `codex.rs`, `bash.rs` | Адаптеры запуска, стриминга и парсинга ответов CLI-агентов и shell-команд |
| `src/store.rs` | Чтение и нормализация локальных чатов `agy`/`codex`, сохранение смешанных `[MIX]`-сессий |
| `src/sanitize.rs` | Очистка служебных тегов и цитирований в потоковом выводе агентов |
| `src/quota.rs` | Чтение 5h/7d квот Codex и статистики использования |
| `src/config.rs`, `src/theme.rs`, `src/complete.rs`, `src/types.rs` | Конфигурация, темы (`theme.toml`), автоподстановка `/` и `@`, общие типы |
| `src/ui/` | Отрисовка чата, markdown/ссылок, списка чатов, пикера моделей, тем и модальных окон |

## Горячие клавиши
- `Enter` — отправить сообщение (`Shift+Enter` / `Alt+Enter` — новая строка)
- `Shift+Tab` — переключить режим (`Gemini` → `GPT` → `Orch`)
- `Tab` — автоподстановка команды `/` или файла `@`
- `Ctrl+O` — сменить направление оркестратора (`Gemini → GPT` ↔ `GPT → Gemini`)
- `Ctrl+S` — сменить режим безопасности (`Plan` → `Safe` → `Auto`)
- `Ctrl+H` — открыть единый список чатов (`[AGY]`, `[GPT]`, `[MIX]`)
- `Ctrl+P` / `F2` / `Alt+M` — выбор моделей и уровня `effort`
- `Ctrl+N` — новый чат
- `Esc` — остановить текущий ответ / оркестрацию или закрыть окно
- `Ctrl+C` / `Ctrl+Q` — выход
- `PageUp` / `PageDown` / колесо мыши — прокрутка чата

## Тестирование

```bash
cargo test --all-targets
```

Проект содержит **97 unit-тестов**, покрывающих очистку вывода агентов (`sanitize.rs`), парсинг локальных сессий (`store.rs`), рендеринг markdown и ссылок (`ui/markdown.rs`), фильтрацию списка чатов (`ui/chat_list.rs`), выбор моделей (`ui/model_picker.rs`) и логику оркестратора.

CI (`.github/workflows/ci.yml`) на каждый push в `main` и pull request запускает `cargo check`, `cargo test` и `cargo clippy`.

## Лицензия

[MIT](LICENSE)
