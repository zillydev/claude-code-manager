//! Background media snapshot worker: captures referenced local transcript images as turns settle (both tailed
//! deltas and background hosted turns), copies pins across forks, and sweeps orphan blobs on startup without blocking
//! `open_transcript` or the command worker.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};

use ccm_domain::SessionId;
use ccm_domain::backend::transcript::{TranscriptDelta, Turn, TurnImageKey};
use ccm_domain::rows::{row_key, row_keys};

use crate::shots::turn_paths;
use crate::store::{Generating, SessionFile};

use super::client::Shared;

pub(super) enum MediaJob {
    Sweep,
    CaptureKeys(Vec<TurnImageKey>),
    CaptureSession(SessionId),
    CopyFork { from: SessionId, to: SessionId },
    Stop,
}

/// Runs media capture and maintenance jobs until `MediaJob::Stop`, then signals `done`.
pub(super) fn run(shared: &Arc<Shared>, jobs: &Receiver<MediaJob>, done: &Sender<()>) {
    for job in jobs {
        if shared.stopping() {
            break;
        }
        match job {
            MediaJob::Sweep => {
                if let Err(err) = shared.media.sweep_orphans() {
                    eprintln!("ccm-core: sweeping media {}: {err}", shared.media.dir().display());
                }
            }
            MediaJob::CaptureKeys(keys) => capture_keys(shared, &keys),
            MediaJob::CaptureSession(session) => capture_session(shared, &session),
            MediaJob::CopyFork { from, to } => copy_fork(shared, &from, &to),
            MediaJob::Stop => break,
        }
    }
    done.send(()).ok();
}

/// Tracks the rendered turn keys of a tailed transcript so each delta's keys match `ccm_domain::rows::row_keys`.
pub(super) struct DeltaKeys {
    keys: Vec<String>,
}

impl DeltaKeys {
    pub(super) fn new(turns: &[Turn]) -> DeltaKeys {
        DeltaKeys { keys: row_keys(turns) }
    }

    /// Updates tracked keys with `delta` and returns every referenced local image key in `delta.turns`.
    pub(super) fn extract(&mut self, session: &SessionId, cwd: Option<&str>, delta: &TranscriptDelta) -> Vec<TurnImageKey> {
        let from = usize::try_from(delta.from).unwrap_or(self.keys.len()).min(self.keys.len());
        self.keys.truncate(from);
        let mut out = Vec::new();
        for (offset, turn) in delta.turns.iter().enumerate() {
            let idx = from + offset;
            let mut key = row_key(turn).map_or_else(|| format!("#{idx}"), str::to_owned);
            if self.keys.iter().any(|seen| seen == &key) {
                key = format!("{key}#{idx}");
            }
            self.keys.push(key.clone());
            for (block, path) in turn_paths(turn, cwd) {
                out.push(TurnImageKey { session: session.clone(), turn: key.clone(), block, path });
            }
        }
        out
    }
}

fn capture_keys(shared: &Shared, keys: &[TurnImageKey]) {
    let home = shared.programs.home.as_deref();
    let now_ms = shared.now_ms();
    for key in keys {
        if shared.stopping() {
            break;
        }
        if let Err(err) = shared.media.capture_if_unpinned(key, home, now_ms) {
            eprintln!("ccm-core: capturing media {}: {err}", key.path);
        }
    }
}

fn capture_session(shared: &Shared, session: &SessionId) {
    let Some(row) = shared.row(session) else { return };
    let Ok(opened) = shared.store.open(&SessionFile::from(&row), None, Generating::Draw) else { return };
    let keys = row_keys(&opened.transcript.turns);
    let cwd = row.cwd.as_deref();
    let mut wanted = Vec::new();
    for (turn, turn_key) in opened.transcript.turns.iter().zip(keys) {
        for (block, path) in turn_paths(turn, cwd) {
            wanted.push(TurnImageKey { session: session.clone(), turn: turn_key.clone(), block, path });
        }
    }
    capture_keys(shared, &wanted);
}

fn copy_fork(shared: &Shared, from: &SessionId, to: &SessionId) {
    let Some(row) = shared.row(to) else { return };
    let Ok(opened) = shared.store.open(&SessionFile::from(&row), None, Generating::Draw) else { return };
    let kept = row_keys(&opened.transcript.turns);
    if let Err(err) = shared.media.fork_session(from, to, &kept) {
        eprintln!("ccm-core: copying forked media {from} -> {to}: {err}");
    }
}
