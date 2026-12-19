use crate::app::state::{App, AppEvent};
use crate::quota::{fetch_agy_usage, load_disk_quotas};
use crate::store::{is_empty_thread, save_input_history, save_thread};
use crate::types::DuoThread;
use crossterm::event::EventStream;
use futures::StreamExt;
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use std::io::Stdout;
use std::time::Duration;
use tokio::sync::mpsc;

impl App {
    pub async fn run(
        &mut self,
        terminal: &mut Terminal<CrosstermBackend<Stdout>>,
        mut rx: mpsc::UnboundedReceiver<AppEvent>,
    ) -> std::io::Result<()> {
        let mut events = EventStream::new();
        let mut ticker = tokio::time::interval(Duration::from_millis(120));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut scroll_ticker = tokio::time::interval(Duration::from_millis(16));
        scroll_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut spinner_ticker = tokio::time::interval(Duration::from_millis(45));
        spinner_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut tick_count: usize = 0;

        loop {
            if self.needs_redraw {
                self.draw(terminal)?;
                self.needs_redraw = false;
            }

            if self.should_quit {
                self.cancel_active();
                if let Some(stx) = self.save_tx.take() {
                    if !is_empty_thread(&self.thread) {
                        let _ = stx.send(self.thread.clone());
                    }
                    drop(stx);
                    if let Some(task) = self.save_task.take() {
                        let _ = task.await;
                    }
                } else {
                    let _ = save_thread(&self.thread);
                }
                if self.config.persist_input_history {
                    save_input_history(
                        &self.input.global_prompt_history,
                        &self.input.global_bash_history,
                    );
                }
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
                    // Refresh Codex & AGY quotas asynchronously from session logs every ~5 seconds.
                    if tick_count.is_multiple_of(42) {
                        self.spawn_quota_refresh();
                    }
                }
                maybe_ev = rx.recv() => {
                    if let Some(ev) = maybe_ev {
                        self.handle_app_event(ev);
                    }
                }
                maybe_term = events.next() => {
                    match maybe_term {
                        Some(Ok(ev)) => self.handle_term_event(ev),
                        Some(Err(_)) | None => break,
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn spawn_quota_refresh(&self) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let tx = self.tx.clone();
        handle.spawn(async move {
            if let Ok(snap) = tokio::task::spawn_blocking(load_disk_quotas).await {
                let _ = tx.send(AppEvent::QuotasLoaded(Box::new(snap)));
            }
        });
    }

    pub(super) fn spawn_save_thread(&self) {
        if is_empty_thread(&self.thread) {
            return;
        }
        if let Some(ref stx) = self.save_tx {
            let _ = stx.send(self.thread.clone());
            return;
        }
        let thread = self.thread.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let tx = self.tx.clone();
            handle.spawn(async move {
                match tokio::task::spawn_blocking(move || save_thread(&thread)).await {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => {
                        let _ =
                            tx.send(AppEvent::SaveError(format!("Ошибка сохранения чата: {e}")));
                    }
                    Err(e) => {
                        let _ = tx.send(AppEvent::SaveError(format!(
                            "Сбой задачи сохранения чата: {e}"
                        )));
                    }
                }
            });
        } else {
            let _ = save_thread(&thread);
        }
    }

    pub(super) fn spawn_agy_usage_fetch(&self) {
        let agy_bin = self.config.agy_bin.clone();
        let tx = self.tx.clone();
        tokio::spawn(async move {
            if let Some(snap) = fetch_agy_usage(&agy_bin).await {
                let _ = tx.send(AppEvent::AgyUsageLoaded(snap));
            }
        });
    }
}

pub(super) async fn run_thread_saver(
    mut rx: mpsc::UnboundedReceiver<DuoThread>,
    app_tx: mpsc::UnboundedSender<AppEvent>,
) {
    while let Some(first) = rx.recv().await {
        let mut pending = vec![first];
        while let Ok(next) = rx.try_recv() {
            if let Some(slot) = pending.iter_mut().find(|t| t.id == next.id) {
                *slot = next;
            } else {
                pending.push(next);
            }
        }
        for thread in pending {
            let res = tokio::task::spawn_blocking(move || save_thread(&thread)).await;
            match res {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    let _ =
                        app_tx.send(AppEvent::SaveError(format!("Ошибка сохранения чата: {e}")));
                }
                Err(e) => {
                    let _ = app_tx.send(AppEvent::SaveError(format!(
                        "Сбой задачи сохранения чата: {e}"
                    )));
                }
            }
        }
    }
}
