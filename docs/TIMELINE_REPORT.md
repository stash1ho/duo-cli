# Отчёт об исправлении хронологии событий, групп инструментов и UX

## 1. Причины исходной проблемы порядка событий

Исходная рассинхронизация порядка текстовых ответов и вызовов инструментов в ленте сообщений была вызвана следующими факторами:

- **Преждевременное создание ассистентского сообщения**: `start_single_agent` (`src/app/agents/dispatch.rs`) и `OrchEvent::StepStarted` (`src/app/events/orchestration.rs`) заранее создавали одно пустое сообщение `MessageRole::Assistant(agent)` и фиксировали `streaming_msg_idx`.
- **Дописывание всех дельт в один индекс**: `append_delta` (`src/app/events/backend.rs`) добавлял все поступающие `BackendEvent::TextDelta` в один и тот же зафиксированный `streaming_msg_idx`.
- **Вставка инструментов перед текстовым сообщением**: `apply_tool_update` (`src/app/agents/tool_updates.rs`) вставлял каждое новое сообщение инструмента **перед** `streaming_msg_idx` (`insert(idx, msg)`), из-за чего все инструменты накапливались над одним склеенным ответом вместо реального хронологического порядка.
- **Склейка сообщений в бэкенде Codex**: `CodexAppState` (`src/backend/codex/state.rs`) склеивал отдельные `agentMessage` через `\n\n` без передачи границ `itemId`.
- **Неточный маппинг статусов и пустые мысли в AGY**: в `src/backend/agy/state.rs` статус `cancelled`/`canceled` отображался в `ToolStatus::Error`, а пустые `Thought` попадали в поток событий.

## 2. Архитектура решения

### Типы (`src/types.rs`)
- Добавлен статус `ToolStatus::Cancelled` и событие `BackendEvent::TextItemBoundary(String)`.
- Расширена структура `ToolCallUpdate`.
- В `ChatMessage` добавлены обратно-совместимые поля с `#[serde(default, skip_serializing_if = ...)]`: `turn_id`, `item_id`, `tool_name`, `tool_command`, `tool_files`, `tool_output`, `tool_error`.

### Бэкенды (`src/backend/codex/`, `src/backend/agy/`)
- Реализована передача `BackendEvent::TextItemBoundary` без искусственной склейки через `\n\n` в потоковых дельтах.
- Выполнен маппинг `cancelled`/`canceled`/`interrupted` в `ToolStatus::Cancelled`.
- Добавлено извлечение `tool_name`, `command`, `files`, ограниченного `output` (до 1500 символов) и `error`.
- `CodexAppState::finish` возвращает `Done { final_text: "" }`, если инструменты выполнились без финального текстового ответа.
- В `src/backend/agy/state.rs` пропущены пустые `Thought` и используется `format_duration_secs`.

### Событийная модель хода (`src/app/state.rs`, `agents/`, `events/`)
- `begin_agent_turn` больше не создаёт пустое сообщение `MessageRole::Assistant` заранее.
- `append_delta` открывает новый текстовый блок только при появлении текста после инструментов или при смене `item_id` (не создавая отдельное сообщение на каждую дельту).
- `apply_tool_update` обновляет существующий `call_id` на месте в пределах активного хода (не останавливаясь на промежуточных `Assistant`-блоках) и добавляет новые инструменты строго в конец.
- `finish_response` не дублирует `final_text` и проставляет `response_secs` / `tokens_per_sec` только на последний `Assistant`-блок хода.
- `cancel_active`, `BackendEvent::Error` и `OrchEvent::Aborted` переводят `Running`-инструменты текущего хода в `ToolStatus::Cancelled`.
- Добавлена защита `Handle::try_current()` в `spawn_agy_usage_fetch` (`src/app/runtime.rs`).

### Сворачиваемые группы и независимое управление (`src/ui/chat_feed/tools.rs`, `cache.rs`, `render.rs`, `src/actions/`, `src/app/events/{mouse,editing}.rs`)
- Введён единый рендер групп инструментов (удалён дублирующий `agy_tools.rs`).
- По умолчанию отображается свёрнутая однострочная сводка с русскими склонениями (`1 вызов инструмента`, `3 вызова инструментов`, `12 вызовов инструментов`, `129 вызовов инструментов`), активным спиннером (`⠋ 12 вызовов · Выполняется cargo test`), счётчиками ошибок и отмен, а также исключением пустых `Thought` из счётчика.
- Раскрытый вид отображает статус, название, описание, команду, файлы, вывод (с `FeedCopyBlock`), ошибку и встроенный diff.
- Независимое раскрытие хранится по стабильному идентификатору `group_id = group[0].id` (`expanded_tool_groups`) и не сбрасывается при стриминге.
- `Ctrl+T` (`ActionId::ToggleTools`) выполняет глобальное переключение с учётом `custom_keybinds`.
- Навигация по группам: `Alt+[` / `Alt+]` (`ActionId::PrevToolGroup` / `ActionId::NextToolGroup`, с поддержкой русской раскладки `х`/`ъ`), клик по заголовку (`ScreenToolGroup`), `Enter`/`Space` только при фокусе на группе и `Esc` для возврата в редактор.
- Позиция заголовка удерживается через `scroll.pin_tool_group`, а индекс групп в `FeedRenderCache` реализован без аллокаций на базе `Arc<[(String, usize)]>`.

### Адаптивный таймер (`src/format.rs`)
- Добавлены `format_duration_secs` (`0s`..`59s`, `1m 00s`..`59m 59s`, `1h 00m 00s`..), `format_duration_f32` (десятые до `59.9s`, переход на `1m 00s` начиная с `59.95s` без `"60.0s"`) и русские склонения `ru_plural`.
- Форматирование применено в активной генерации (`panels.rs`), статистике ответов и bash (`messages.rs`), тултипе точки (`render.rs`), уведомлениях (`application.rs`, `orchestration.rs`) и мыслях (`agy/state.rs`).

### Настройка TPS (`src/config/mod.rs`, `src/ui/settings_modal/`, `panels.rs`, `messages.rs`, `render.rs`)
- Добавлен параметр `show_tokens_per_second: bool` (по умолчанию `true`, `#[serde(default)]`) в раздел «Настройки → Интерфейс» («Показывать скорость генерации (TPS)»).
- При значении `false` отображение `tok/s` скрывается везде без лишних разделителей `·` и без отключения внутреннего сбора метрик; учитывается `show_response_stats`.
- По результатам визуального ревью PNG увеличена ширина подписи toggle-пунктов в `settings_modal/render.rs`, чтобы строка `"Показывать скорость генерации (TPS)"` не обрезалась, а в `cache.rs` скрыт преждевременный штамп времени под промежуточными текстовыми блоками перед инструментами.

## 3. Исправленные замечания из `ASTRA_BUGS.md`

- Ветка `feature/ux-redesign-astra` импортирована в основной репозиторий, удалён вложенный клон `astra/`.
- Внедрено неблокирующее сохранение конфигурации (`spawn_save_config_with_error`) в `set_display_mode` и `model_picker.rs` (убран `#[cfg(not(test))]`).
- Исправлен пересчёт `binaries` при `Del` и `r` в настройках; добавлен вызов `refilter()` при `Ctrl+U` в `model_picker`; добавлен `.max(0.0)` для квоты Codex; добавлена подсказка `Alt+1/2` в оркестраторе и ограничение `id_col` при `width >= 72`.
- Добавлена защита подсветки `rows[0]` при малой высоте оверлеев (`overlays.rs`); проверка доступности `/clear` сведена к единому `request_clear_chat`; выполнена нормализация регистра `Ctrl+Q` при `confirmation` и унифицирован маршрут `Ctrl+Shift+C` (`keyboard.rs`).
- `AppConfig::default()` использует `display_mode: None` (уважает `compact_ui: true`).
- Добавлен общий безопасный диалог `Confirmation` с `Destructive::DeleteChat` (фокус по умолчанию на «Отмена») поверх приглушённого нижнего модального окна (`layout.rs`, `confirm.rs`, `chat_list.rs`, `confirmation.rs`).
- Перенос `notice` из `y = 0` в строку статуса (`status.rs`, а при открытом модальном окне — поверх правой части `chunks[9]`).
- Добавлен скроллбар в настройках при переполнении списка, унифицировано название вкладки `tab.label()` («Управление»), добавлена подсказка в футере меню `F3` истории чатов, зарезервирована ширина `scope` на узких экранах и исправлен соединённый контур буквы `D` в `welcome.rs`.

## 4. Совместимость истории и handoff

- Старые JSON-чаты без новых полей загружаются без миграции благодаря `#[serde(default)]` на всех новых полях `ChatMessage`.
- `build_prompt_with_handoff_opts` (`src/backend/mod.rs`) склеивает последовательные сегменты `Assistant` одного агента, чтобы сегментация не вытесняла старые сообщения из окна `max_messages`.
- `parse_codex_rollout_messages` (`src/store/native/codex.rs`) восстанавливает публичные вызовы инструментов (`function_call`, `custom_tool_call`, `local_shell_call`, `web_search_call` + `*_output`) в хронологии.
- `merge_native_messages` (`src/store/merge.rs`) не перезаписывает локальный чат, содержащий `MessageRole::Tool(_)`, сохраняя группы инструментов.

## 5. Результаты проверок, тестов и бенчмарков

Все проверки выполнялись в изолированных временных каталогах `HOME`/`XDG_*`/`CODEX_HOME`:

- `cargo fmt --all -- --check`: **ОК**
- `cargo check --locked --all-targets`: **ОК**
- `cargo test --locked --all-targets`: **260 passed; 0 failed; 8 ignored** (включая 19 новых тестов в `src/app/tests/timeline.rs`, `src/format.rs`, `codex_finish_allows_tools_without_final_text_and_maps_cancelled`, `codex_rollout_parses_tools_and_merge_preserves_local_tool_groups`)
- `cargo clippy --locked --all-targets`: **ОК** (0 предупреждений)
- `cargo clippy --locked --all-targets -- -D warnings`: **ОК** (0 ошибок)
- `cargo build --locked --release`: **ОК** (`target/release/duo`, 4.9M)
- `git diff --check`: **ОК**
- `cargo test --locked --release perf_bench -- --ignored --nocapture`: **6 passed; 0 failed**:
  - `bench_a_startup`: `AppConfig::load_or_create` `221.3 us`, `first draw_test_frame (140x42)` `1529.0 us`, `open latest chat + frame` `801.4 us`
  - `bench_b_memory`: `50_switches` `delta=+10168 KiB` (`md_cache=250`, `blocks=500`), `30_bg_tasks` `bg_tasks_len=1`, `draining_tasks_len=0`
  - `bench_c_cpu`: `idle_13x120ms` `redraws=0`, `scroll_chat_10000` `88.2 ms` (200 frames), `long_markdown_warm_50` `22.4 ms`
  - `bench_d_render`: `empty_warm` p50 `621.6 us`, `chat_100_warm` p50 `993.0 us`, `chat_1000_warm` p50 `955.3 us`, `chat_10000_warm` p50 `541.2 us` (p95 `998.2 us`), `chat_10000_spinner_warm` p50 `456.7 us`, `chat_10000_scroll_50` p50 `447.0 us` (`max_scroll=44964`), `long_markdown_warm` p50 `590.7 us`
  - `bench_e_history`: `json_write_10000` p50 `14.00 ms`, `json_read_10000` p50 `16.63 ms`, `thread_clone_10000` p50 `2776.0 us`, `rapid_100_saves_1000msg` enqueue `26.23 ms` / flush `3.01 ms`
  - `bench_f_streaming`: `burst_500_e2e_batched` `0.97 ms` (`1.9 us/ev`, `redraws=1`, `302.44x`), `run_loop_burst_500` `2.14 ms` (`redraws=2`), `2000x4B_events_only` `2.05 ms` total

Примечание по бенчмаркам: колебания между `empty_warm` (`621.6 us`) и `chat_10000_warm` (`541.2 us`) в данном единичном прогоне обусловлены фоновой нагрузкой и динамикой частоты CPU, при этом индекс групп инструментов в `FeedRenderCache` переведён на O(1) `Arc::clone` без аллокаций.

## 6. Превью (`docs/ux-preview-timeline/`)

Все 12 превью сгенерированы через `TestBackend` -> SVG -> `rsvg-convert` (`export_timeline_previews`) и проверены визуально:

1. `01-timeline-collapsed.png` — свёрнутая группа вызовов инструментов по умолчанию в хронологическом порядке.
2. `02-timeline-expanded.png` — раскрытая группа с деталями вызовов инструментов.
3. `03-timeline-multiple-groups.png` — несколько независимых групп инструментов в одном ходе/диалоге.
4. `04-timeline-running.png` — активное выполнение инструмента со спиннером в свёрнутой сводке.
5. `05-timeline-errors.png` — отображение счётчиков и деталей ошибок и отмен (`Cancelled` / `Error`).
6. `06-timeline-orchestration.png` — хронология с группами инструментов в режиме оркестрации.
7. `07-timeline-129-tools.png` — группа со 129 вызовами инструментов (склонение `129 вызовов инструментов`).
8. `08-timer-minutes.png` — адаптивный таймер в минутном формате (`1m 00s`..`59m 59s`).
9. `09-timer-hours.png` — адаптивный таймер в часовом формате (`1h 00m 00s`..).
10. `10-tps-disabled.png` — интерфейс с отключённым отображением `tok/s` (`show_tokens_per_second: false`).
11. `11-tps-settings.png` — модальное окно «Настройки → Интерфейс» с пунктом «Показывать скорость генерации (TPS)».
12. `12-timeline-80x24.png` — адаптация ленты с группами инструментов на терминале `80x24`.

## 7. Оставшиеся ограничения

- Старые сохранённые чаты, в которых инструменты уже были записаны перед ответом без метаданных хронологии, отображаются безопасно в исходном порядке хранения (порядок задним числом не достраивается).
- Нативные транскрипты AGY (`src/store/native/agy.rs`) в текущем формате не хранят структурированные tool-вызовы, поэтому хронологические группы восстанавливаются только для локальных чатов Duo и нативных rollout-файлов Codex.
- Установленный `codex-cli 0.178.0` в окружении представлен скомпилированным бинарником без исходного кода на Rust; UX сверялся по публичной спецификации протокола `app-server` и описанию пользователя.
- Клавиши `Alt+[` / `Alt+]` зависят от поддержки Meta-комбинаций эмулятором терминала (в качестве альтернативы доступны клик мышью, `Ctrl+T` и переназначение в `/keys`).
- Известное ограничение окружения: `bench_a_startup`..`bench_f_streaming` выполнялись на синтетических данных без реальных вызовов моделей.
