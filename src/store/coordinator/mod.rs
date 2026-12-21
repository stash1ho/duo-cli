mod coalesce;
mod commands;
mod reconcile;
mod recovery;
#[cfg(test)]
mod tests;
mod worker;

pub(crate) use commands::StorePaths;
#[cfg(test)]
pub(crate) use commands::TestHook;

use crate::types::{ChatListEntry, DuoThread};
use coalesce::push_pending_op;
use commands::{
    coalesced_channel, CoalescedSender, CoordinatorShared, Envelope, ErrorCallback, FlushMode,
    HistoryCommand, ReplayOp,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;
use worker::{run_history_worker, WorkerState};

#[derive(Clone)]
enum FlushTarget {
    Worker(CoalescedSender),
    Sync,
}

/// Cloneable barrier handle allowing async chat-list loaders to flush pending ops before reading.
#[derive(Clone)]
pub(crate) struct HistoryFlushHandle {
    target: FlushTarget,
}

impl HistoryFlushHandle {
    pub(crate) async fn flush(&self) -> Result<(), Vec<String>> {
        let tx = match self.target {
            FlushTarget::Worker(ref tx) => tx,
            FlushTarget::Sync => return Ok(()),
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        if tx
            .send(Envelope {
                seq: 0,
                cmd: HistoryCommand::Flush {
                    reply: reply_tx,
                    mode: FlushMode::Barrier,
                },
            })
            .is_err()
        {
            return Err(vec![
                "Фоновый обработчик сохранения истории недоступен при синхронизации".into(),
            ]);
        }
        match reply_rx.await {
            Ok(res) => res,
            Err(_) => Err(vec![
                "Фоновый обработчик сохранения истории прервался до завершения Flush".into(),
            ]),
        }
    }
}

/// Single coordinated persistence handle guaranteeing causal order for threads, metadata, and history.
pub(crate) struct HistoryStore {
    shared: CoordinatorShared,
    tx: Option<CoalescedSender>,
    task: Option<tokio::task::JoinHandle<()>>,
    next_seq: u64,
    pending_ops: VecDeque<(u64, ReplayOp)>,
    deleted_ids: HashSet<String>,
    pin_overrides: HashMap<String, bool>,
}

impl HistoryStore {
    pub(crate) fn new(
        paths: StorePaths,
        on_error: impl Fn(String) + Send + Sync + 'static,
    ) -> Self {
        Self::build(
            paths,
            Some(Arc::new(on_error)),
            true,
            #[cfg(test)]
            None,
        )
    }

    #[cfg(test)]
    pub(crate) fn new_sync(paths: StorePaths) -> Self {
        Self::build(paths, None, false, None)
    }

    #[cfg(test)]
    pub(crate) fn new_with_hook(
        paths: StorePaths,
        hook: Option<TestHook>,
        on_error: impl Fn(String) + Send + Sync + 'static,
    ) -> Self {
        Self::build(paths, Some(Arc::new(on_error)), true, hook)
    }

    fn build(
        paths: StorePaths,
        on_error: Option<ErrorCallback>,
        spawn_worker: bool,
        #[cfg(test)] hook: Option<TestHook>,
    ) -> Self {
        let shared = CoordinatorShared {
            paths,
            completed_seq: Arc::new(AtomicU64::new(0)),
            io_gate: Arc::new(Mutex::new(())),
            generation: Arc::new(AtomicU64::new(1)),
            on_error,
            #[cfg(test)]
            hook,
        };
        let (tx, task) = if spawn_worker {
            if let Ok(rt) = tokio::runtime::Handle::try_current() {
                let (stx, srx) = coalesced_channel();
                let worker_state = WorkerState::new(shared.clone(), 1);
                let task = rt.spawn(run_history_worker(srx, worker_state));
                (Some(stx), Some(task))
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };
        Self {
            shared,
            tx,
            task,
            next_seq: 0,
            pending_ops: VecDeque::new(),
            deleted_ids: HashSet::new(),
            pin_overrides: HashMap::new(),
        }
    }

    pub(crate) fn paths(&self) -> &StorePaths {
        &self.shared.paths
    }

    pub(crate) fn flush_handle(&self) -> HistoryFlushHandle {
        let target = match self.tx {
            Some(ref tx) => FlushTarget::Worker(tx.clone()),
            None => FlushTarget::Sync,
        };
        HistoryFlushHandle { target }
    }

    fn next_seq(&mut self) -> u64 {
        self.next_seq = self.next_seq.wrapping_add(1).max(1);
        self.next_seq
    }

    fn prune_completed(&mut self) {
        recovery::prune_completed(&self.shared.completed_seq, &mut self.pending_ops);
    }

    fn recover_pending_ops_sync(&mut self, reason: Option<&str>) -> Vec<String> {
        self.tx = None;
        recovery::recover_pending_ops_sync(
            &self.shared,
            &mut self.pending_ops,
            &mut self.deleted_ids,
            &mut self.pin_overrides,
            reason,
        )
    }

    async fn recover_pending_ops_async(&mut self, reason: Option<&str>) -> Vec<String> {
        self.tx = None;
        recovery::recover_pending_ops_async(
            &self.shared,
            &mut self.pending_ops,
            &mut self.deleted_ids,
            &mut self.pin_overrides,
            reason,
        )
        .await
    }

    fn submit(&mut self, op: ReplayOp) -> Result<(), String> {
        self.prune_completed();
        match &op {
            ReplayOp::DeleteChat {
                duo_thread_id: Some(ref did),
                ..
            } => {
                self.deleted_ids.insert(did.clone());
                self.pin_overrides.remove(&format!("duo:{did}"));
            }
            ReplayOp::SetPinned {
                entry_key, pinned, ..
            } => {
                self.pin_overrides.insert(entry_key.clone(), *pinned);
            }
            _ => {}
        }
        let seq = self.next_seq();
        let cmd = op.to_command();
        push_pending_op(&mut self.pending_ops, seq, op);

        if let Some(ref tx) = self.tx {
            if tx.send(Envelope { seq, cmd }).is_err() {
                let errs = self.recover_pending_ops_sync(Some(
                    "Фоновый обработчик сохранения истории завершился неожиданно; выполнено резервное сохранение",
                ));
                return Err(errs.join("; "));
            }
            Ok(())
        } else {
            let errs = self.recover_pending_ops_sync(None);
            if errs.is_empty() {
                Ok(())
            } else {
                Err(errs.join("; "))
            }
        }
    }

    pub(crate) fn save_thread(&mut self, thread: DuoThread) -> Result<(), String> {
        self.submit(ReplayOp::SaveThread(Arc::new(thread)))
    }

    pub(crate) fn delete_chat(
        &mut self,
        entry_key: String,
        duo_thread_id: Option<String>,
        mut agy_id: Option<String>,
        mut codex_id: Option<String>,
    ) -> Result<(), String> {
        if let Some(ref did) = duo_thread_id {
            for (_, op) in self.pending_ops.iter().rev() {
                if let ReplayOp::SaveThread(ref t) = op {
                    if t.id == *did {
                        if agy_id.is_none() {
                            agy_id = t.agy_session_id.clone();
                        }
                        if codex_id.is_none() {
                            codex_id = t.codex_session_id.clone();
                        }
                        break;
                    }
                }
            }
        }
        self.submit(ReplayOp::DeleteChat {
            entry_key,
            duo_thread_id,
            agy_id,
            codex_id,
        })
    }

    pub(crate) fn rename_chat(
        &mut self,
        entry_key: String,
        duo_thread_id: Option<String>,
        new_title: String,
    ) -> Result<(), String> {
        self.submit(ReplayOp::RenameChat {
            entry_key,
            duo_thread_id,
            new_title,
        })
    }

    pub(crate) fn set_pinned(
        &mut self,
        entry_key: String,
        duo_thread_id: Option<String>,
        pinned: bool,
    ) -> Result<(), String> {
        self.submit(ReplayOp::SetPinned {
            entry_key,
            duo_thread_id,
            pinned,
        })
    }

    pub(crate) fn save_input_history(
        &mut self,
        prompt: Vec<String>,
        bash: Vec<String>,
    ) -> Result<(), String> {
        self.submit(ReplayOp::SaveInputHistory { prompt, bash })
    }

    /// Read-your-own-writes load: returns pending snapshot + metadata overlays without blocking on disk flush.
    pub(crate) fn load_duo_thread(&mut self, id: &str) -> Option<DuoThread> {
        reconcile::load_duo_thread(
            &self.shared,
            &mut self.pending_ops,
            &self.deleted_ids,
            &self.pin_overrides,
            id,
        )
    }

    pub(crate) fn reconcile_chat_list(&mut self, items: &mut Vec<ChatListEntry>) {
        reconcile::reconcile_chat_list(
            &self.shared.completed_seq,
            &mut self.pending_ops,
            &self.deleted_ids,
            items,
        );
    }

    #[cfg(test)]
    pub(crate) async fn flush(&mut self) -> Result<(), Vec<String>> {
        let Some(ref tx) = self.tx else {
            let errs = self.recover_pending_ops_async(None).await;
            return if errs.is_empty() { Ok(()) } else { Err(errs) };
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        if tx
            .send(Envelope {
                seq: 0,
                cmd: HistoryCommand::Flush {
                    reply: reply_tx,
                    mode: FlushMode::Acknowledge,
                },
            })
            .is_err()
        {
            let errs = self
                .recover_pending_ops_async(Some(
                    "Фоновый обработчик сохранения истории завершился неожиданно; выполнено резервное сохранение",
                ))
                .await;
            return Err(errs);
        }
        match reply_rx.await {
            Ok(res) => {
                self.prune_completed();
                res
            }
            Err(_) => {
                let errs = self
                    .recover_pending_ops_async(Some(
                        "Фоновый обработчик сохранения истории прервался до Flush; выполнено резервное сохранение",
                    ))
                    .await;
                Err(errs)
            }
        }
    }

    pub(crate) async fn shutdown(&mut self) -> Result<(), Vec<String>> {
        let tx = self.tx.take();
        let task = self.task.take();
        let Some(tx) = tx else {
            if let Some(handle) = task {
                let _ = handle.await;
            }
            let errs = if self.pending_ops.is_empty() {
                Vec::new()
            } else {
                self.recover_pending_ops_async(None).await
            };
            return if errs.is_empty() { Ok(()) } else { Err(errs) };
        };

        let mut errors = Vec::new();
        let (reply_tx, reply_rx) = oneshot::channel();
        let send_ok = tx
            .send(Envelope {
                seq: 0,
                cmd: HistoryCommand::Shutdown(reply_tx),
            })
            .is_ok();
        drop(tx);

        let reply_res = if send_ok { Some(reply_rx.await) } else { None };
        let join_res = match task {
            Some(handle) => Some(handle.await),
            None => None,
        };

        let worker_failed =
            !send_ok || !matches!(reply_res, Some(Ok(_))) || matches!(join_res, Some(Err(_)));
        if let Some(Ok(Err(worker_errs))) = reply_res {
            errors.extend(worker_errs);
        }
        if worker_failed {
            let mut detail = String::from(
                "Фоновый обработчик сохранения истории завершился с ошибкой при выходе",
            );
            if let Some(Err(je)) = join_res {
                detail.push_str(&format!(": {je}"));
            }
            let recovered = self.recover_pending_ops_async(Some(&detail)).await;
            errors.extend(recovered);
        } else {
            self.prune_completed();
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    #[cfg(test)]
    pub(crate) async fn abort_worker_for_test(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
            let _ = task.await;
        }
    }

    #[cfg(test)]
    pub(crate) fn pending_channel_len_for_test(&self) -> usize {
        self.tx.as_ref().map_or(0, |tx| tx.len())
    }

    #[cfg(test)]
    pub(crate) fn coalesce_for_test(ops: Vec<(u64, &str, Option<&str>)>) -> Vec<u64> {
        coalesce::coalesce_for_test(ops)
    }
}
