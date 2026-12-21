<div align="center">

# duo

**Минималистичный, быстрый Rust TUI-оркестратор для Gemini (`agy`) и GPT (`codex`)**

[English](README.md) · **Русский**

[![CI](https://github.com/stash1ho/duo-cli/actions/workflows/ci.yml/badge.svg)](https://github.com/stash1ho/duo-cli/actions/workflows/ci.yml)
![Rust](https://img.shields.io/badge/Rust-2021-orange?logo=rust&logoColor=white)
![Ratatui](https://img.shields.io/badge/TUI-Ratatui%200.29-1f6feb)
![Tests](https://img.shields.io/badge/tests-145%20passing-brightgreen)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

[Возможности](#ключевые-возможности) · [Быстрый старт](#быстрый-старт) · [Архитектура](#архитектура) · [Управление](#управление) · [Конфигурация](#конфигурация) · [Тесты](#тестирование-и-ci)

</div>

---

`duo` — лёгкий терминальный клиент на **Rust + Ratatui + Tokio** поверх официальных CLI `agy` (Gemini) и `codex` (GPT). Он не подменяет API и не дублирует настройки: сохраняет **100% ваших нативных подписок, скиллов, MCP-серверов и локальной истории** — и позволяет обеим моделям работать вместе в одном чате.

## Ключевые возможности

- **Нативная интеграция с CLI** — использует ваши авторизованные `agy` и `codex`, их скиллы, MCP-серверы и локальные чаты без лишних прокси.
- **Три режима в одном чате (`Shift+Tab`)** — переключение между `[Gemini]`, `[GPT]` и `[Orch]` прямо внутри диалога.
- **Двусторонняя оркестрация (`Ctrl+O`)** — `Gemini → GPT` или `GPT → Gemini` в цикле **План → Исполнение → Ревью** с лимитом итераций для защиты квот, опцией подтверждения плана и мгновенной отменой (`Esc`).
- **Бесшовная передача контекста (`[MIX]`)** — продолжайте старые чаты `[AGY]` и `[GPT]` и превращайте их в `[MIX]` с автоматической передачей `<handoff_context>` при смене модели.
- **Единая история и инструменты (`/chats`)** — общий список `[AGY]`, `[GPT]` и `[MIX]` с фильтрами по папке/модели, закреплением, переименованием, удалением, поиском по диалогу (`Ctrl+F`), `/fork` и экспортом в Markdown (`/export`).
- **Интерактивные настройки и `.duo.toml` (`/settings`)** — окно с 6 разделами, атомарным сохранением в `~/.config/duo/config.toml` и переопределением на уровне проекта через `.duo.toml`.
- **Удобство разработки** — цветной просмотрщик diff (`/diff`), встроенный `! bash`, выбор моделей и уровня `effort` (`Alt+M` / `F2`), мониторинг 5h/7d квот (`/usage`), режимы безопасности (`Plan` / `Safe` / `Auto`), темы (`theme.toml`) и плавная инерционная прокрутка (~60 FPS).

> [!TIP]
> Запускайте `duo -c` в папке любого проекта, чтобы сразу продолжить последний локальный диалог, либо положите `.duo.toml` в корень репозитория для проектных настроек по умолчанию.

## Быстрый старт

**Требования**
- Rust toolchain (edition 2021)
- Установленные и авторизованные CLI `agy` и/или `codex` в `PATH`

**Сборка и запуск**

```bash
git clone https://github.com/stash1ho/duo-cli.git
cd duo-cli
cargo build --release
./target/release/duo
```

Или установка бинарника в `~/.cargo/bin`:

```bash
cargo install --path .
```

### Флаги командной строки

| Флаг | Описание |
| --- | --- |
| `--dir <PATH>` | Рабочая директория агентов (по умолчанию: текущая) |
| `-c`, `--continue` | Открыть последний диалог (в текущей папке или недавний) |
| `-r`, `--resume [ID]` | Открыть историю (`/chats`) или возобновить чат по ID |
| `--mode <gemini\|gpt\|orch>` | Стартовый режим (перекрывает `~/.config/duo/config.toml`) |
| `-V`, `--version` | Показать версию |
| `-h`, `--help` | Показать справку |

## Архитектура

[Карта модулей и жизненный цикл сообщения](ARCHITECTURE.md)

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

| Модуль | Назначение |
| --- | --- |
| [`src/main.rs`](src/main.rs) | Разбор CLI-флагов, инициализация Tokio и запуск приложения |
| [`src/app/`](src/app/) | Состояние приложения, обработка ввода и диспетчеризация команд |
| [`src/orchestrator/`](src/orchestrator/) | Двусторонний цикл `План → Исполнение → Ревью` |
| [`src/platform/`](src/platform/) | Терминал, буфер обмена, ссылки и OSC 8 |
| [`src/backend/mod.rs`](src/backend/mod.rs) | Выбор адаптера и сборка `<handoff_context>` |
| [`src/backend/agy/`](src/backend/agy/) | Запуск, стриминг и парсинг ответов Gemini (`agy`) |
| [`src/backend/codex/`](src/backend/codex/) | Запуск, парсинг JSON-стрима и событий Codex (`codex`) |
| [`src/backend/bash.rs`](src/backend/bash.rs) | Выполнение встроенных команд `! bash` с лимитами вывода |
| [`src/store/`](src/store/) | Чтение/нормализация локальных чатов `agy`/`codex` и сохранение `[MIX]` |
| [`src/sanitize/`](src/sanitize/) | Потоковая очистка служебных тегов, скрытых рассуждений и цитат |
| [`src/quota.rs`](src/quota.rs) | Чтение 5h/7d квот Codex и статистики AGY |
| [`src/config/`](src/config/), [`src/theme.rs`](src/theme.rs) | Загрузка `config.toml`, проектного `.duo.toml` и тем `theme.toml` |
| [`src/ui/`](src/ui/) | Markdown/ссылки, список чатов, diff-вьюер, пикеры моделей/тем и модальные окна |

## Управление

### Горячие клавиши

| Клавиша | Действие |
| --- | --- |
| `Enter` | Отправить сообщение. Shift+Enter, Alt+Enter или Ctrl+J добавляют строку |
| `Tab` | Подставить команду / или путь @ |
| `Ctrl+P` / `Alt+P` | Палитра команд |
| `Ctrl+R` / `Alt+H` | История. F3 или правая кнопка мыши открывают меню чата |
| `Alt+M` / `F2` | Модель и уровень рассуждений |
| `Shift+Tab` / `F5` | Gemini → GPT → Orch |
| `Ctrl+O` / `Alt+O` | Направление оркестрации |
| `Alt+S` / `Ctrl+S` | Режим защиты Plan → Safe → Auto |
| `Alt+I` / `Alt+↑` | Режим отправки / вернуть запрос из очереди |
| `Ctrl+N` / `Alt+N` | Новый чат |
| `Ctrl+F` / `Ctrl+/` / `Alt+/` | Поиск. F3 и Shift+F3 переходят по совпадениям |
| `Ctrl+D` / `Alt+V` | Просмотреть diff, клавиша c копирует его |
| `Ctrl+G` / `Ctrl+T` | Панель задач / детали инструментов |
| `Ctrl+V` / `Ctrl+X` | Вставить / вырезать выделение или снять вложения |
| `Ctrl+Y` / `Ctrl+Shift+C` | Копировать последний ответ |
| `Alt+U` / `Alt+T` | Лимиты / тема |
| `F4` / `Alt+,` | Настройки. Ctrl+S сохраняет, Esc отменяет |
| `F1` / `?` | Редактор клавиш. Знак вопроса работает при пустом вводе |
| `Alt+Z` / `F8` | Standard → Minimal → Focus → Standard |
| `PageUp` / `PageDown` / `Ctrl+End` | Прокрутить ленту / перейти вниз. Работает и колесо мыши |
| `Esc` | Закрыть окно или остановить генерацию |
| `Ctrl+C` | Сначала копирует выделение, закрывает окно или останавливает генерацию. В ожидании два нажатия за 2,5 с завершают Duo |
| `F10` / `Ctrl+Q` | Завершить Duo |

Назначения приведены для Standard. [Все профили, скриншоты и проверки Astra](docs/UX_REDESIGN_ASTRA.md). В Readline для поиска используйте Alt+/, для diff — Alt+V.

В Standard видны обе панели. Minimal скрывает нижние подсказки, Focus также скрывает шапку. Строка модели, защиты и лимитов остаётся на экране. Duo запоминает выбор. Старое `compact_ui = true` включает Focus, `false` соответствует Standard. Для очистки чата и полного сброса назначений нужно подтверждение. По умолчанию выбрана отмена.

### Slash-команды

| Команда | Назначение |
| --- | --- |
| `/palette` | Палитра действий |
| `/compact`, `/compact standard`, `/compact minimal`, `/compact focus` | Следующий режим или прямой выбор |
| `/gemini`, `/gpt`, `/orch [gemini\|gpt]` | Переключить активный режим и направление оркестратора |
| `/mode [plan\|safe\|auto]` | Сменить режим безопасности |
| `/send-mode [queue\|immediate]`, `/immediate`, `/queue` | Настроить отправку во время активного ответа |
| `/plan-confirm` | Вкл/выкл подтверждение плана оркестратора |
| `/project-config [status\|init\|reload]` | Управление локальным `.duo.toml` |
| `/img [путь\|clear]` | Прикрепить или очистить изображения |
| `/chats` | Единая история (фильтры по папке/модели, pin/rename/delete) |
| `/model`, `/theme`, `/settings` | Выбор моделей, темы и интерактивные настройки (6 разделов) |
| `/diff`, `/find`, `/tasks` | Просмотр diff, поиск по чату, панель задач |
| `/usage`, `/keys`, `/help` | Квоты и статистика, справка по клавишам |
| `/fork [имя]`, `/export [путь]`, `/new`, `/clear`, `/quit` | Ветвление, экспорт в Markdown, сброс, новый чат или выход |
| `/bash` | Выполнение shell-команд (также через `! <cmd>`) |

## Конфигурация

<details>
<summary>Файлы настроек и переопределения на проект</summary>

- **Глобальный конфиг:** `~/.config/duo/config.toml` — управляется через `/settings` (действие при старте, дефолтный режим, защита, лимит итераций и handoff, плавная прокрутка, пути к бинарникам, уведомления).
- **Цветовая тема:** `~/.config/duo/theme.toml` — переключается через `/theme` или редактируется вручную.
- **Локальный конфиг проекта:** `.duo.toml` в корне репозитория — переопределяет режим, безопасность, модели и лимиты под конкретный проект.

</details>

> [!NOTE]
> Подробный список реализованных этапов 9–12 доступен в [ROADMAP.md](ROADMAP.md).

## Тестирование и CI

```bash
cargo test --all-targets
```

- **145 тестов на Unix** покрывают очистку вывода (`sanitize/`), парсинг сессий (`store/`), рендеринг markdown/ссылок (`ui/markdown/`), кеш ленты (`ui/cache.rs`, `ui/tests.rs`), фильтрацию списка чатов (`ui/chat_list.rs`), выбор моделей (`ui/model_picker/`), модалы и оверлеи (`app/tests/`), кадры Ratatui, сценарии steer/cancel/permission с локальными имитаторами CLI и полный цикл оркестрации.
- **GitHub Actions CI** ([`.github/workflows/ci.yml`](.github/workflows/ci.yml)) запускает `cargo fmt --all -- --check`, `cargo check --locked --all-targets`, `cargo test --locked --all-targets`, `cargo clippy --locked --all-targets -- -D warnings` и `cargo build --locked --release` на каждый push в `main` и pull request.

## Лицензия

Проект распространяется по лицензии [MIT](LICENSE).
