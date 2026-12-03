//! The fake drivers' in-memory "disk": per session, the settled turns its file would render to, grown line by line as
//! a scripted CLI writes them, so a fake tail sends the `TranscriptDelta`s the real store's tail would.

use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use ccm_domain::SessionId;
use ccm_domain::backend::transcript::{TranscriptDelta, Turn};

use crate::util::lock;

/// Shared by a factory, its drivers and any tail: clones see the same files.
#[derive(Clone, Default)]
pub struct Disk(Arc<Files>);

#[derive(Default)]
struct Files {
    turns: Mutex<BTreeMap<SessionId, Vec<Turn>>>,
    watchers: Mutex<Vec<Sender<SessionId>>>,
}

impl Disk {
    pub fn new() -> Disk {
        Disk::default()
    }

    /// Replaces `session`'s file with `turns` (a scenario's transcript), telling no watcher.
    pub fn seed(&self, session: SessionId, turns: Vec<Turn>) {
        lock(&self.0.turns).insert(session, turns);
    }

    /// Removes `session`'s file, telling no watcher.
    pub fn remove(&self, session: &SessionId) {
        lock(&self.0.turns).remove(session);
    }

    /// What `session`'s file renders to now (empty for a session never written).
    pub fn turns(&self, session: &SessionId) -> Vec<Turn> {
        lock(&self.0.turns).get(session).cloned().unwrap_or_default()
    }

    /// A receiver told the session of every later write, in write order.
    pub fn watch(&self) -> Receiver<SessionId> {
        let (tx, rx) = channel();
        lock(&self.0.watchers).push(tx);
        rx
    }

    /// Changes `session`'s turns as one write, then tells every watcher.
    pub(super) fn write(&self, session: &SessionId, change: impl FnOnce(&mut Vec<Turn>)) {
        change(lock(&self.0.turns).entry(session.clone()).or_default());
        lock(&self.0.watchers).retain(|w| w.send(session.clone()).is_ok());
    }
}

/// A live tail over one session's fake file, as `store::Tail` follows a real one.
pub struct DiskTail {
    session: SessionId,
    seen: Vec<Turn>,
}

impl DiskTail {
    /// Follows `session` from what its file holds now.
    pub fn new(disk: &Disk, session: SessionId) -> DiskTail {
        let seen = disk.turns(&session);
        DiskTail { session, seen }
    }

    /// The turns this tail has seen: what a view opened with it shows.
    pub fn turns(&self) -> &[Turn] {
        &self.seen
    }

    /// What changed since the last step: the turns from the first one that differs on (the last may have grown), or
    /// `None` when nothing did.
    pub fn step(&mut self, disk: &Disk) -> Option<TranscriptDelta> {
        let now = disk.turns(&self.session);
        let from = self.seen.iter().zip(&now).take_while(|(a, b)| a == b).count();
        if from == self.seen.len() && from == now.len() {
            return None;
        }
        let delta =
            TranscriptDelta { from: u32::try_from(from).unwrap_or(u32::MAX), turns: now[from..].to_vec(), ..TranscriptDelta::default() };
        self.seen = now;
        Some(delta)
    }
}

/// `turns` with `delta` applied, as a view applies it.
pub fn apply_delta(turns: &mut Vec<Turn>, delta: &TranscriptDelta) {
    turns.truncate(usize::try_from(delta.from).unwrap_or(usize::MAX));
    turns.extend(delta.turns.iter().cloned());
}
