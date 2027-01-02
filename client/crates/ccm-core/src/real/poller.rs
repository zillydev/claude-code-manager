//! The poller: probes which sessions were written lately and what outside processes holding Agy sessions do,
//! re-discovers when the roots' signature moves, reads the project registry again when its file does, sends the list
//! with each session's state laid over it (its host's, else core's verdict on the probe), follows a new session's view
//! once its file is listed, and publishes the status file when Settings ask for it. It wakes every
//! `RealConfig::poll_interval` and at once when a host's state changes or a window shows another session, takes
//! focus or reaches or leaves its transcript's bottom; it never sleeps.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use ccm_domain::archive::archived;
use ccm_domain::backend::meta::{MetaDoc, SessionMeta};
use ccm_domain::workers::WorkerGraph;
use ccm_domain::{Provider, SessionId, SessionRow};

use crate::persist::{Holder, HostedSession, Outside, Probed, StatusInputs, StatusPublisher};
use crate::store::External;
use crate::util::lock;

use super::client::Shared;
use super::watch::Wake;

/// The status file and what it is built from beside the hosts.
pub(super) struct Status {
    publisher: StatusPublisher,
    /// When the user last looked at each session, epoch ms: a reply newer than that is unread.
    pub(super) dirty: bool,
    pub(super) last_viewed: BTreeMap<SessionId, i64>,
    path: std::path::PathBuf,
    /// When each hosted session was first seen hosted, epoch ms.
    started: BTreeMap<SessionId, i64>,
    /// What the last probe found of sessions no host here runs, and when hosts here ended.
    outside: Outside,
    /// When the probe first saw each session an outside agy holds at its prompt, while it stays so, epoch ms.
    parked_since: BTreeMap<SessionId, i64>,
    /// The quit removed the file: nothing publishes again.
    pub(super) done: bool,
}

impl Status {
    pub(super) fn load(&mut self) {
        if let Ok(bytes) = std::fs::read(&self.path) {
            match serde_json::from_slice(&bytes) {
                Ok(map) => self.last_viewed = map,
                Err(e) => eprintln!("ccm-core: reading {}: {e}", self.path.display()),
            }
        }
    }
    fn save(&mut self) {
        self.dirty = true;
        if let Err(e) = crate::persist::write_json(&self.path, &self.last_viewed) {
            eprintln!("ccm-core: writing {}: {e}", self.path.display());
        }
    }

    /// Marks `session` read up to `at_ms` and saves; false when it was already.
    fn advance(&mut self, session: SessionId, at_ms: i64) -> bool {
        if self.last_viewed.get(&session).is_some_and(|seen| *seen >= at_ms) {
            return false;
        }
        self.last_viewed.insert(session, at_ms);
        self.save();
        true
    }

    pub(super) fn new(publisher: StatusPublisher, path: std::path::PathBuf) -> Status {
        Status {
            publisher,
            path,
            dirty: false,
            last_viewed: BTreeMap::new(),
            started: BTreeMap::new(),
            outside: Outside::default(),
            parked_since: BTreeMap::new(),
            done: false,
        }
    }
}

/// Runs until `Wake::Stop`, then says so on `done`; with no `interval` it passes only when woken.
pub(super) fn run(shared: &Arc<Shared>, wakes: &Receiver<Wake>, interval: Option<Duration>, done: &Sender<()>) {
    loop {
        shared.tick();
        let woke = match interval {
            Some(interval) => wakes.recv_timeout(interval),
            None => wakes.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match woke {
            Ok(Wake::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(Wake::Poke) | Err(RecvTimeoutError::Timeout) => {}
        }
        // A burst of wakes needs one pass.
        if wakes.try_iter().any(|w| matches!(w, Wake::Stop)) {
            break;
        }
    }
    done.send(()).ok();
}

impl Shared {
    pub(super) fn tick(self: &Arc<Self>) {
        // An older background probe must never overwrite the status published by poll_now().
        let _tick = lock(&self.tick_lock);
        if self.stopping() {
            return;
        }
        self.probe();
        self.refresh(false);
        self.follow_listed();
        for client in self.attached() {
            client.follow_listed();
        }
        let rows = self.rows();
        self.poll_todos();
        self.name_workspaces(&rows, &self.sync_projects());
        self.serve_logs();
        self.publish(&rows, &self.resurface());
    }

    /// Reads the sessions that could be running (see `store::ACTIVITY_SECS`) and every Agy session an outside process
    /// holds.
    pub(super) fn probe(&self) {
        let found = self.store.activity();
        let now = self.now_ms();
        let mut status = lock(&self.status);
        let before = std::mem::take(&mut status.parked_since);
        let mut parked = BTreeMap::new();
        let probed = found
            .into_iter()
            .map(|a| {
                let holder = a.external.map(|e| match e {
                    External::Running => Holder::Running,
                    External::Free => Holder::Free,
                    External::Parked => {
                        let since_ms = before.get(&a.session).copied().unwrap_or(now);
                        parked.insert(a.session.clone(), since_ms);
                        Holder::Parked { since_ms }
                    }
                });
                (a.session, Probed { last_event_ms: a.last_event_ms, awaiting_input: a.awaiting_input, holder })
            })
            .collect();
        status.parked_since = parked;
        status.outside.probed = probed;
    }

    /// The last probe with every host end recorded until now. Called after reading `hosts.activity_numbered()`: the host
    /// manager records an end before a list without that host can be read, so no unhosted session misses its end.
    pub(super) fn outside(&self, status: &mut Status) -> Outside {
        status.outside.exited = self.watch.exits();
        status.outside.clone()
    }

    /// The user has read `session` up to `at_ms`.
    pub(super) fn viewed(&self, session: SessionId, at_ms: i64) {
        if lock(&self.status).advance(session, at_ms) {
            (self.wake)();
        }
    }

    /// A prompt goes to `session`: one no list holds yet and no window showed counts as read until now, so its first
    /// reply has a mark to be newer than.
    pub(super) fn prompted(&self, session: &SessionId) {
        if self.listed(session).is_none() && !lock(&self.status).last_viewed.contains_key(session) {
            self.viewed(session.clone(), self.now_ms());
        }
    }

    pub(super) fn rekey_read(&self, from: &SessionId, to: &SessionId) {
        let mut status = lock(&self.status);
        if let Some(t) = status.last_viewed.remove(from) {
            let seen = status.last_viewed.entry(to.clone()).or_insert(t);
            *seen = (*seen).max(t);
            status.save();
        }
        drop(status);
        lock(&self.windows).rekey(from, to);
        for client in self.attached() {
            lock(&client.windows).rekey(from, to);
        }
    }

    /// Writes the status file when publishing is on and what it says changed; removes this process's file when off.
    pub(super) fn publish(&self, rows: &[SessionRow], meta: &MetaDoc) {
        let publish = self.config().integrations.publish_status;
        let (workers, asking) = if publish && rows.iter().any(|r| r.spawned_by.is_some() || !r.open_asks.is_empty()) {
            let asks = |r: &&SessionRow| SessionMeta::open_asks(meta.sessions.get(r.id.as_str()), r).next().is_some();
            (WorkerGraph::new(rows, meta), rows.iter().filter(asks).map(|r| r.id.clone()).collect())
        } else {
            (WorkerGraph::default(), BTreeSet::new())
        };
        let put_away = |r: &&SessionRow| archived(meta.sessions.get(r.id.as_str()), r);
        let archived = rows.iter().filter(put_away).map(|r| r.id.clone()).collect();
        let snapshot = self.hosts.status_snapshot();
        let (activity, numbers): (Vec<_>, Vec<_>) = snapshot.hosted.into_iter().unzip();
        let windows = snapshot.unhosted_windows;
        // Asked ahead of the status lock: a hosted session no list holds yet runs on the provider `SetProvider` named.
        let hosted_info: BTreeMap<_, _> = activity
            .iter()
            .filter_map(|a| {
                let (provider, cwd, _) = self.hosts.admission(&a.session)?;
                let start = self.hosts.shim_identity(&a.session).map(|(_, started)| started);
                Some((a.session.clone(), (provider, cwd, start)))
            })
            .collect();
        let mut read: Vec<_> = lock(&self.windows).read().cloned().into_iter().collect();
        read.extend(self.attached().iter().filter_map(|client| lock(&client.windows).read().cloned()));
        let now = self.now_ms();
        let mut status = lock(&self.status);
        if status.done {
            return;
        }
        status.started.retain(|s, _| activity.iter().any(|a| &a.session == s));
        for a in &activity {
            let start = hosted_info.get(&a.session).and_then(|(_, _, start)| *start).unwrap_or(now);
            status.started.entry(a.session.clone()).or_insert(start);
        }
        let outside = self.outside(&mut status);
        // Marked before the file is written, so a turn ending under the user's eyes is never published as unread; and only
        // up to that turn, so one written since stays unread if the user leaves first.
        for session in read {
            let row = rows.iter().find(|r| r.id == session);
            let seen = row.map(|r| outside.seen_ms(r)).or_else(|| status.started.get(&session).copied());
            if seen.is_some_and(|at| status.advance(session, at)) {
                (self.wake)();
            }
        }
        let hosted: Vec<HostedSession> = activity
            .iter()
            .zip(numbers)
            .map(|(a, window_number)| {
                let row = rows.iter().find(|r| r.id == a.session);
                HostedSession {
                    session: a.session.clone(),
                    provider: row
                        .map(|r| r.provider)
                        .or_else(|| hosted_info.get(&a.session).map(|info| info.0))
                        .unwrap_or(Provider::Claude),
                    cwd: row
                        .and_then(|r| r.cwd.clone())
                        .or_else(|| self.watch.created(&a.session))
                        .or_else(|| hosted_info.get(&a.session).map(|info| info.1.clone())),
                    state: a.state,
                    window_number,
                    started_ms: status.started.get(&a.session).copied().unwrap_or(now),
                }
            })
            .collect();
        let status = &mut *status;
        let inputs = StatusInputs {
            publish,
            rows,
            workers: &workers,
            asking: &asking,
            archived: &archived,
            hosted: &hosted,
            outside: &outside,
            windows: &windows,
            last_viewed: &status.last_viewed,
            now_ms: now,
        };
        if let Err(err) = status.publisher.tick(&inputs) {
            eprintln!("ccm-core: publishing {}: {err}", status.publisher.path().display());
        }
    }

    /// The quit: removes the status file this process published, and publishes nothing after.
    pub(super) fn unpublish(&self) {
        let mut status = lock(&self.status);
        status.done = true;
        if let Err(err) = status.publisher.unpublish() {
            eprintln!("ccm-core: removing {}: {err}", status.publisher.path().display());
        }
    }
}
