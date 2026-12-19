use crate::app::state::{App, AppEvent};
use crate::quota::{fetch_agy_usage, load_all_quotas};
use crate::store::{is_empty_thread, save_input_history, save_thread};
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
        let mut tick_count: usize = 0;

        loop {
            if self.needs_redraw {
                self.draw(terminal)?;
                self.needs_redraw = false;
            }

            if self.should_quit {
                self.cancel_active();
                let _ = save_thread(&self.thread);
                if self.config.persist_input_history {
                    save_input_history(
                        &self.input.global_prompt_history,
                        &self.input.global_bash_history,
                    );
                }
                break;
            }

            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(16)), if self.scroll.anim_target.is_some() => {
                    if self.step_smooth_scroll() {
                        self.needs_redraw = true;
                    }
                }
                _ = tokio::time::sleep(Duration::from_millis(45)), if self.agent.busy_label.is_some() => {
                    self.spinner_tick = self.spinner_tick.wrapping_add(1);
                    self.needs_redraw = true;
                }
                _ = ticker.tick() => {
                    tick_count = tick_count.wrapping_add(1);
                    if self
                        .notice_at
                        .is_some_and(|t| t.elapsed() >= Duration::from_secs(4))
                    {
                        self.clear_notice();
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
        let prev = self.quota.clone();
        let tx = self.tx.clone();
        handle.spawn(async move {
            if let Ok(q) = tokio::task::spawn_blocking(move || load_all_quotas(&prev)).await {
                let _ = tx.send(AppEvent::QuotasLoaded(Box::new(q)));
            }
        });
    }

    pub(super) fn spawn_save_thread(&self) {
        if is_empty_thread(&self.thread) {
            return;
        }
        let thread = self.thread.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let _ = tokio::task::spawn_blocking(move || save_thread(&thread)).await;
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
