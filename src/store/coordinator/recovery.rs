use super::commands::{CoordinatorShared, ReplayOp};
use super::worker::execute_sync_command;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) fn prune_completed(
    completed_seq: &AtomicU64,
    pending_ops: &mut VecDeque<(u64, ReplayOp)>,
) {
    let done = completed_seq.load(Ordering::Acquire);
    while pending_ops.front().is_some_and(|(seq, _)| *seq <= done) {
        pending_ops.pop_front();
    }
}

fn replay_ops_locked(
    shared: &CoordinatorShared,
    ops: Vec<(u64, ReplayOp)>,
    deleted_ids: &mut HashSet<String>,
    pin_overrides: &mut HashMap<String, bool>,
) -> Vec<String> {
    #[cfg(test)]
    if let Some(ref h) = shared.hook {
        h("recover:before_lock");
    }
    let _io_guard = shared.io_gate.lock().unwrap_or_else(|e| e.into_inner());
    let mut errors = Vec::new();
    for (seq, op) in ops {
        let errs = execute_sync_command(
            &shared.paths,
            deleted_ids,
            pin_overrides,
            op.to_command(),
            #[cfg(test)]
            shared.hook.as_ref(),
        );
        for err in errs {
            shared.emit_error(&err);
            errors.push(err);
        }
        shared.completed_seq.store(seq, Ordering::Release);
    }
    errors
}

pub(super) fn recover_pending_ops_sync(
    shared: &CoordinatorShared,
    pending_ops: &mut VecDeque<(u64, ReplayOp)>,
    deleted_ids: &mut HashSet<String>,
    pin_overrides: &mut HashMap<String, bool>,
    reason: Option<&str>,
) -> Vec<String> {
    prune_completed(&shared.completed_seq, pending_ops);
    let mut errors = Vec::new();
    if let Some(r) = reason {
        shared.emit_error(r);
        errors.push(r.to_string());
    }
    shared.generation.fetch_add(1, Ordering::AcqRel);
    let ops: Vec<(u64, ReplayOp)> = pending_ops.drain(..).collect();
    errors.extend(replay_ops_locked(shared, ops, deleted_ids, pin_overrides));
    errors
}

pub(super) async fn recover_pending_ops_async(
    shared: &CoordinatorShared,
    pending_ops: &mut VecDeque<(u64, ReplayOp)>,
    deleted_ids: &mut HashSet<String>,
    pin_overrides: &mut HashMap<String, bool>,
    reason: Option<&str>,
) -> Vec<String> {
    prune_completed(&shared.completed_seq, pending_ops);
    let mut errors = Vec::new();
    if let Some(r) = reason {
        shared.emit_error(r);
        errors.push(r.to_string());
    }
    shared.generation.fetch_add(1, Ordering::AcqRel);
    let ops: Vec<(u64, ReplayOp)> = pending_ops.drain(..).collect();
    let shared_bg = shared.clone();
    let mut deleted_bg = deleted_ids.clone();
    let mut pins_bg = pin_overrides.clone();
    match tokio::task::spawn_blocking(move || {
        let errs = replay_ops_locked(&shared_bg, ops, &mut deleted_bg, &mut pins_bg);
        (deleted_bg, pins_bg, errs)
    })
    .await
    {
        Ok((deleted_after, pins_after, errs)) => {
            *deleted_ids = deleted_after;
            *pin_overrides = pins_after;
            errors.extend(errs);
        }
        Err(join_err) => {
            let msg = format!("Сбой резервного восстановления истории: {join_err}");
            shared.emit_error(&msg);
            errors.push(msg);
        }
    }
    errors
}
