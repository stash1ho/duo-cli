use crate::app::state::{App, AppEvent};
use crate::quota::{fetch_agy_usage, load_disk_quotas};
use crate::store::is_empty_thread;
use crossterm::event::{Event, EventStream};
use futures::{Stream, StreamExt};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use std::io::Stdout;
use std::time::Duration;
use tokio::sync::mpsc;

fn combine_exit_errors(
    runtime_err: Option<std::io::Error>,
    shutdown_res: Result<(), Vec<String>>,
) -> std::io::Result<()> {
    match (runtime_err, shutdown_res) {
        (None, Ok(())) => Ok(()),
        (Some(err), Ok(())) => Err(err),
        (None, Err(errs)) => Err(std::io::Error::other(format!(
            "Ошибки сохранения при выходе:\n- {}",
            errs.join("\n- ")
        ))),
        (Some(err), Err(errs)) => Err(std::io::Error::new(
            err.kind(),
            format!(
                "Ошибка терминала/отрисовки: {err}\nОшибки сохранения при выходе:\n- {}",
                errs.join("\n- ")
            ),
        )),
    }
}

impl App {
    pub async fn run(
        &mut self,
        terminal: &mut Terminal<CrosstermBackend<Stdout>>,
        rx: mpsc::UnboundedReceiver<AppEvent>,
    ) -> std::io::Result<()> {
        let mut events = EventStream::new();
        self.run_loop(rx, &mut events, |app| app.draw(terminal))
            .await
    }

    pub(in crate::app) async fn run_loop<S, F>(
        &mut self,
        mut rx: mpsc::UnboundedReceiver<AppEvent>,
        events: &mut S,
        mut draw_fn: F,
    ) -> std::io::Result<()>
    where
        S: Stream<Item = std::io::Result<Event>> + Unpin,
        F: FnMut(&mut Self) -> std::io::Result<()>,
    {
        let mut ticker = tokio::time::interval(Duration::from_millis(120));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut scroll_ticker = tokio::time::interval(Duration::from_millis(16));
        scroll_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut spinner_ticker = tokio::time::interval(Duration::from_millis(45));
        spinner_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut tick_count: usize = 0;
        let mut runtime_err: Option<std::io::Error> = None;

        loop {
            if self.needs_redraw {
                if let Err(err) = draw_fn(self) {
                    runtime_err = Some(err);
                    break;
                }
                self.needs_redraw = false;
            }

            if self.should_quit {
                break;
            }

            tokio::select! {
                _ = scroll_ticker.tick(), if self.scroll.anim_target.is_some() => {
                    if self.step_smooth_scroll() {
                        self.needs_redraw = true;
                    }
                }
                _ = spinner_ticker.tick(), if self.agent.busy_label.is_some() => {
                    self.spinner_tick = self.spinner_tick.wrapping_add(1);
                    self.needs_redraw = true;
                }
                _ = ticker.tick() => {
                    tick_count = tick_count.wrapping_add(1);
                    if self.notice.expire_if_elapsed(Duration::from_secs(4)) {
                        self.needs_redraw = true;
                    }
                    if self
                        .ctrl_c_armed_at
                        .is_some_and(|t| t.elapsed() >= Duration::from_millis(2500))
                    {
                        self.ctrl_c_armed_at = None;
                    }
                    // Refresh Codex & AGY quotas asynchronously from session logs every ~5 seconds.
                    if tick_count.is_multiple_of(42) {
                        self.spawn_quota_refresh();
                    }
                }
                maybe_ev = rx.recv() => {
                    if let Some(ev) = maybe_ev {
                        self.handle_app_event(ev);
                        const MAX_APP_EVENTS_PER_FRAME: usize = 256;
                        for _ in 1..MAX_APP_EVENTS_PER_FRAME {
                            if self.should_quit {
                                break;
                            }
                            match rx.try_recv() {
                                Ok(next) => self.handle_app_event(next),
                                Err(_) => break,
                            }
                        }
                    }
                }
                maybe_term = events.next() => {
                    match maybe_term {
                        Some(Ok(ev)) => self.handle_term_event(ev),
                        Some(Err(err)) => {
                            runtime_err = Some(err);
                            break;
                        }
                        None => break,
                    }
                }
            }
        }

        self.cancel_active();
        self.shutdown_active_tasks().await;
        let shutdown_res = self.shutdown_persistence().await;
        combine_exit_errors(runtime_err, shutdown_res)
    }

    #[cfg(test)]
    pub(crate) async fn bench_run_loop<S, F>(
        &mut self,
        rx: mpsc::UnboundedReceiver<AppEvent>,
        events: &mut S,
        draw_fn: F,
    ) -> std::io::Result<()>
    where
        S: Stream<Item = std::io::Result<Event>> + Unpin,
        F: FnMut(&mut Self) -> std::io::Result<()>,
    {
        self.run_loop(rx, events, draw_fn).await
    }

    pub(in crate::app) async fn shutdown_active_tasks(&mut self) {
        self.agent.move_active_to_draining();
        let mut draining = std::mem::take(&mut self.agent.draining_tasks);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        for mut handle in draining.drain(..) {
            if !handle.is_finished() {
                if tokio::time::timeout_at(deadline, &mut handle)
                    .await
                    .is_err()
                {
                    handle.abort();
                    let _ = handle.await;
                }
            } else {
                let _ = handle.await;
            }
        }
        for handle in self.bg_tasks.drain(..) {
            if !handle.is_finished() {
                handle.abort();
            }
            let _ = handle.await;
        }
    }

    pub(in crate::app) async fn shutdown_persistence(&mut self) -> Result<(), Vec<String>> {
        self.cleanup_unsent_draft_attachments();
        let mut errors = Vec::new();
        if !is_empty_thread(&self.thread) {
            if let Err(e) = self.history.save_thread(self.thread.clone()) {
                errors.push(e);
            }
        }
        if self.config.persist_input_history {
            if let Err(e) = self.history.save_input_history(
                self.input.global_prompt_history.clone(),
                self.input.global_bash_history.clone(),
            ) {
                errors.push(e);
            }
        }
        if let Err(mut shut_errs) = self.history.shutdown().await {
            errors.append(&mut shut_errs);
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    pub(super) fn spawn_quota_refresh(&mut self) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let tx = self.tx.clone();
        let task = handle.spawn(async move {
            if let Ok(snap) = tokio::task::spawn_blocking(load_disk_quotas).await {
                let _ = tx.send(AppEvent::QuotasLoaded(Box::new(snap)));
            }
        });
        self.track_bg_task(task);
    }

    pub(super) fn spawn_save_thread(&mut self) {
        if is_empty_thread(&self.thread) {
            return;
        }
        if let Err(e) = self.history.save_thread(self.thread.clone()) {
            self.set_notice(e);
        }
    }

    pub(in crate::app) fn save_or_clear_current_thread(&mut self) {
        if let Err(e) = self.history.save_thread(self.thread.clone()) {
            self.set_notice(e);
        }
    }

    pub(super) fn spawn_agy_usage_fetch(&mut self) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let agy_bin = self.config.agy_bin.clone();
        let tx = self.tx.clone();
        let task = handle.spawn(async move {
            if let Some(snap) = fetch_agy_usage(&agy_bin).await {
                let _ = tx.send(AppEvent::AgyUsageLoaded(snap));
            }
        });
        self.track_bg_task(task);
    }
}
