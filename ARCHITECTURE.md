# Архитектура duo-cli

Один исполняемый crate Rust 2021. Tokio обслуживает события и дочерние процессы, Crossterm управляет терминалом, Ratatui строит кадры. Стрелка показывает, кто вызывает подсистему или использует её типы. Обратные ответы идут через каналы.

```mermaid
flowchart TD
    main --> app
    main --> platform
    main --> config
    main --> theme
    main --> types
    app --> ui
    app --> platform
    app --> store
    app --> orchestrator
    app --> backend
    app --> quota
    app --> config
    app --> complete
    app --> theme
    app --> types
    orchestrator --> backend
    orchestrator --> config
    orchestrator --> store
    orchestrator --> types
    backend --> agy["agy / ACP"]
    backend --> codex["codex / app-server"]
    backend --> shared["backend/shared"]
    backend --> bash
    backend --> store
    backend --> types
    config --> store
    config --> types
    ui --> config
    ui --> markdown
    ui --> complete
    ui --> theme
    ui --> store
    ui --> types
    markdown --> sanitize
    markdown --> theme
    markdown --> types
    platform --> types
    store --> platform
    store --> types
    complete --> types
    quota --> platform
    quota --> types
```

## Карта исходников

| Путь в `src/` | Ответственность |
| --- | --- |
| `main.rs`, `platform/` | CLI, запуск Tokio (`ExitCode` для штатного drop runtime), вход и выход из TUI, ограниченный запуск внешних команд (`platform/proc.rs`: таймауты, лимиты stdout, изоляция PGID), буфер обмена, открытие ссылок, OSC 8 |
| `app/state.rs`, `runtime.rs`, `render.rs` | Состояние (`TrackedThread` с `rev` при `DerefMut`/`replace`), цикл событий (batch-дренирование до 256 `AppEvent` за кадр), подготовка `UiView` (с `thread_rev`) и приём геометрии кадра |
| `app/events/`, `app/modals/` | Маршрутизация клавиш, мыши и фоновых событий, реакции открытых окон (`modals/diff.rs`: асинхронный `git diff` через `AppEvent::DiffLoaded` с `diff_req_id`) |
| `app/input/`, `app/commands/`, `complete.rs` | Редактор, история, вложения, автодополнение, slash-команды и Bash |
| `app/agents/`, `app/chat/` | Запуск и отмена ходов, очередь, инструменты, чаты, поиск и прокрутка |
| `ui/layout.rs`, `ui/view.rs`, `ui/input/` | Геометрия, контракт кадра, ввод и преобразования координат |
| `ui/chat_feed/`, `ui/markdown/`, `ui/cache.rs` | Строки сообщений (O(1) fast-skip в `FeedRenderCache::sync`), Markdown (fast-path без аллокаций и O(1) слияние спанов), переносы, видимая область (`diff_modal` строит только видимое окно) и кеш |
| `backend/mod.rs`, `backend/bash.rs` | Общий вход для агентов, сборка handoff, отдельный запуск shell |
| `backend/agy/`, `backend/codex/`, `backend/shared/{process,rpc}.rs` | Протоколы, настройка сессии, поток, разрешения; общий `RpcProcess` (группа процессов Unix, `SignalOutcome`, `kill -<SIG> -- -<pgid>` с `LC_ALL=C`, удержание лидера без reaping до завершения `SIGTERM → grace → SIGKILL`, ожидание stdout EOF в `cancel_and_shutdown`, ограниченный `16 KiB` head+tail сбор stderr с непрерывным drain, `reaped`-guard), cancel-aware запись RPC с таймаутами, таймаут шагов инициализации и ожидание ответа UI |
| `orchestrator/` | Разбор делегации, роли, выполнение фаз и цикл ревью |
| `store/`, `config/`, `theme.rs` | Координатор сохранения истории (`store/coordinator/{mod,commands,coalesce,worker,recovery,reconcile}.rs`: `CoalescedSender`/`CoalescedReceiver` и `Arc<DuoThread>` с zero-clone записью без override), потоки, метаданные (`ChatMetaLoadError`), модели, пути, настройки и тема |
| `types.rs`, `quota.rs`, `sanitize/` | Общие типы, квоты (ограниченный `agy usage --json`) и очистка собранного текста (`Cow` + байтовый диспетчер триггеров) |
| `perf_bench.rs` (`#[cfg(test)]`, `#[ignore]`) | Повторяемые синтетические release-бенчмарки (категории A–F, без пороговых assertion в обычном CI) |

## Сообщение и ответ

1. `App::run` выбирает события терминала, сообщения канала и таймеры. `handle_key` последовательно проверяет глобальные комбинации, окна и поиск, пользовательские и функциональные клавиши, Alt, Ctrl и редактор. Первый обработавший событие останавливает цепочку.
2. `submit_input` разбирает ввод, команды и вложения. При занятом агенте действуют очередь или немедленная отправка. `dispatch_user_prompt` выбирает одиночный запуск либо оркестрацию. Контекст предыдущих сообщений формируется в `backend/mod.rs`.
3. `run_agent_turn` выбирает backend. В каждом адаптере `runner.rs` владеет `RpcProcess` (`backend/shared/process.rs`), `setup.rs` выполняет handshake и запуск запроса с таймаутами (`INIT_STEP_TIMEOUT`, `RPC_WRITE_TIMEOUT`) и поддержкой отмены. `state.rs` собирает поток, `permissions.rs` возвращает ответы UI серверу. Реализации различаются правилами resume и steer.
4. Канал доставляет `BackendEvent` в оболочке `AppEvent` или `OrchEvent`. Обработчики в `app/events/` отбрасывают старые идентификаторы хода до изменения состояния. Дельты дописываются в активное сообщение. Завершение обновляет статистику, запускает сохранение и при допустимом состоянии продвигает очередь. Активные и фоновые `JoinHandle` отслеживаются в `App` (`AgentRuntimeState`, `bg_tasks`) и дожидаются/отменяются в `shutdown_active_tasks` при любом выходе из `App::run_loop`.
5. При `needs_redraw` приложение передаёт заимствованный `UiView` в `render_app`. Лента вычисляет строки и переносы, поиск и окно прокрутки, рисует видимые строки и считывает чистый текст до подсветки. Затем учитывает перекрытия, координаты ссылок и кнопок, выделение и наведение. OSC 8 использует итоговые стили ячеек.

## Оркестрация

`OrchDirection` задаёт планировщика и исполнителя. Возможны оба направления между Gemini и GPT. План и ревью используют Plan, исполнитель получает режим запроса. Первый план и первое исполнение получают handoff и изображения. Для каждого агента сохраняется свой ID сессии.

`delegation.rs` распознаёт отдельные строки `<<<DELEGATE>>>` и `<<<END_DELEGATE>>>`. Без блока в плане используется исходное задание с планом. При включённом подтверждении можно одобрить план, вернуть его с правкой или отменить. Новая делегация на ревью повторяет исполнение в пределах 1–5 итераций. Ошибка завершает цикл через `Aborted`.

## Данные и инварианты

- В каталоге конфигурации ОС используются `duo/config.toml` и `duo/theme.toml`. Проектные переопределения ищутся в `.duo.toml` от рабочего каталога вверх.
- В локальном каталоге данных ОС лежат `duo/history.json`, `duo/chat_meta.json` и `duo/threads/<id>.json`. Все записи атомарны (`.<name>.<uuid>.tmp` с очисткой при ошибке), а удаление использует `remove_file_if_exists` (отделяя `NotFound` от остальных ошибок I/O без проверки `Path::exists()`). Операции сериализуются через `store::HistoryStore` (`store/coordinator/`): `commands.rs` (типы команд, `StorePaths`, `FlushMode`, `CoordinatorShared`), `coalesce.rs` (причинное объединение и перенос `agy_id`/`codex_id`), `worker.rs` (фоновый обработчик, скрытие unreferenced внешних сессий при удалении Duo-чата, `FlushMode::{Barrier, Acknowledge}`), `recovery.rs` (`generation` + `io_gate` fencing при отказе воркера, sync/async recovery), `reconcile.rs` (read-your-own-writes для `load_duo_thread` и `reconcile_chat_list`), `mod.rs` (`HistoryStore`, `HistoryFlushHandle`). Ошибки чтения/повреждения `chat_meta.json` (`ChatMetaLoadError`) не перезаписывают исходный файл пустым состоянием и передаются пользователю. `App::run` делегирует цикл в `run_loop` и гарантирует `cancel_active()` + `shutdown_persistence()` при ошибках отрисовки и терминала, сохраняя обе ошибки. Экспорт Markdown отделён от сериализации потоков.
- `store/native/` читает журналы AGY в `~/.gemini/antigravity-cli/brain` и Codex в `~/.codex/sessions`. `merge.rs` учитывает роли, позиции синхронизации и сообщения второго агента. Сохраняйте имена полей и значения по умолчанию Serde.
- Ввод индексируется в символах, срезы Rust требуют байтов, экран использует ширину ячеек. Сохраняйте `LineWrapMeta` вместе со строкой. Пустой якорь прокрутки означает следование за концом ленты.
- Добавляйте новое событие рядом с его типом и обработчиком. Для окна разделяйте состояние, маршрутизацию и рисование. Для протокола проверяйте JSON, порядок событий и отмену на синтетических данных. Команды проверок приведены в [AGENTS.md](AGENTS.md).
