#[cfg(test)]
use super::commands::FlushMode;
use super::commands::{command_touches_thread, Envelope, HistoryCommand, ReplayOp};
#[cfg(test)]
use crate::types::DuoThread;
use std::collections::VecDeque;
#[cfg(test)]
use tokio::sync::oneshot;

pub(super) fn coalesce_batch(raw: Vec<Envelope>) -> Vec<Envelope> {
    let mut out: Vec<Envelope> = Vec::with_capacity(raw.len());
    let mut segment_start = 0usize;

    for env in raw {
        let Envelope { seq, cmd } = env;
        match cmd {
            HistoryCommand::Flush { .. } | HistoryCommand::Shutdown(_) => {
                out.push(Envelope { seq, cmd });
                segment_start = out.len();
            }
            HistoryCommand::SaveThread(new_t) => {
                let mut remove_idx = None;
                for idx in (segment_start..out.len()).rev() {
                    if !command_touches_thread(&out[idx].cmd, &new_t.id) {
                        continue;
                    }
                    if matches!(out[idx].cmd, HistoryCommand::SaveThread(_)) {
                        remove_idx = Some(idx);
                    }
                    break;
                }
                if let Some(idx) = remove_idx {
                    out.remove(idx);
                }
                out.push(Envelope {
                    seq,
                    cmd: HistoryCommand::SaveThread(new_t),
                });
            }
            HistoryCommand::DeleteChat {
                entry_key,
                duo_thread_id: Some(id),
                mut agy_id,
                mut codex_id,
            } => {
                let mut i = segment_start;
                while i < out.len() {
                    if matches!(&out[i].cmd, HistoryCommand::SaveThread(old) if old.id == id) {
                        if let HistoryCommand::SaveThread(old) = out.remove(i).cmd {
                            if agy_id.is_none() {
                                agy_id = old.agy_session_id;
                            }
                            if codex_id.is_none() {
                                codex_id = old.codex_session_id;
                            }
                        }
                    } else {
                        i += 1;
                    }
                }
                out.push(Envelope {
                    seq,
                    cmd: HistoryCommand::DeleteChat {
                        entry_key,
                        duo_thread_id: Some(id),
                        agy_id,
                        codex_id,
                    },
                });
            }
            HistoryCommand::SaveInputHistory { prompt, bash } => {
                let mut i = segment_start;
                while i < out.len() {
                    if matches!(out[i].cmd, HistoryCommand::SaveInputHistory { .. }) {
                        out.remove(i);
                    } else {
                        i += 1;
                    }
                }
                out.push(Envelope {
                    seq,
                    cmd: HistoryCommand::SaveInputHistory { prompt, bash },
                });
            }
            other => out.push(Envelope { seq, cmd: other }),
        }
    }

    out
}

pub(super) fn push_pending_op(pending: &mut VecDeque<(u64, ReplayOp)>, seq: u64, op: ReplayOp) {
    match op {
        ReplayOp::SaveThread(new_t) => {
            let mut remove_idx = None;
            for idx in (0..pending.len()).rev() {
                if !pending[idx].1.touches_thread(&new_t.id) {
                    continue;
                }
                if matches!(pending[idx].1, ReplayOp::SaveThread(_)) {
                    remove_idx = Some(idx);
                }
                break;
            }
            if let Some(idx) = remove_idx {
                pending.remove(idx);
            }
            pending.push_back((seq, ReplayOp::SaveThread(new_t)));
        }
        ReplayOp::DeleteChat {
            entry_key,
            duo_thread_id: Some(id),
            mut agy_id,
            mut codex_id,
        } => {
            pending.retain(|(_, existing)| {
                if let ReplayOp::SaveThread(old) = existing {
                    if old.id == id {
                        if agy_id.is_none() {
                            agy_id = old.agy_session_id.clone();
                        }
                        if codex_id.is_none() {
                            codex_id = old.codex_session_id.clone();
                        }
                        return false;
                    }
                }
                true
            });
            pending.push_back((
                seq,
                ReplayOp::DeleteChat {
                    entry_key,
                    duo_thread_id: Some(id),
                    agy_id,
                    codex_id,
                },
            ));
        }
        ReplayOp::SaveInputHistory { prompt, bash } => {
            pending.retain(|(_, existing)| !matches!(existing, ReplayOp::SaveInputHistory { .. }));
            pending.push_back((seq, ReplayOp::SaveInputHistory { prompt, bash }));
        }
        other => pending.push_back((seq, other)),
    }
}

#[cfg(test)]
pub(super) fn coalesce_for_test(ops: Vec<(u64, &str, Option<&str>)>) -> Vec<u64> {
    let envs: Vec<Envelope> = ops
        .into_iter()
        .map(|(seq, kind, id)| {
            let cmd = match kind {
                "save" => {
                    let mut t = DuoThread::new("/tmp".into());
                    t.id = id.unwrap().to_string();
                    HistoryCommand::SaveThread(t)
                }
                "delete" => HistoryCommand::DeleteChat {
                    entry_key: format!("duo:{}", id.unwrap()),
                    duo_thread_id: id.map(str::to_string),
                    agy_id: None,
                    codex_id: None,
                },
                "rename" => HistoryCommand::RenameChat {
                    entry_key: format!("duo:{}", id.unwrap()),
                    duo_thread_id: id.map(str::to_string),
                    new_title: "renamed".into(),
                },
                "pin" => HistoryCommand::SetPinned {
                    entry_key: format!("duo:{}", id.unwrap()),
                    duo_thread_id: id.map(str::to_string),
                    pinned: true,
                },
                "history" => HistoryCommand::SaveInputHistory {
                    prompt: vec!["p".into()],
                    bash: Vec::new(),
                },
                "flush" => {
                    let (tx, _rx) = oneshot::channel();
                    HistoryCommand::Flush {
                        reply: tx,
                        mode: FlushMode::Barrier,
                    }
                }
                _ => unreachable!(),
            };
            Envelope { seq, cmd }
        })
        .collect();
    coalesce_batch(envs).into_iter().map(|e| e.seq).collect()
}
