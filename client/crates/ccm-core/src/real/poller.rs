//! The poller: probes which sessions were written lately and what outside processes holding Agy sessions do,
//! re-discovers when the roots' signature moves, reads the project registry again when its file does, sends the list
//! with each session's state laid over it (its host's, else core's verdict on the probe), follows a new session's view
//! once its file is listed, and publishes the status file when Settings ask for it. It wakes every
//! `RealConfig::poll_interval` and at once when a host's state changes or a window shows another session or takes
//! focus; it never sleeps.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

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
    pub(super) fn tick(&self) {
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
        self.name_workspaces(&rows, &self.sync_projects());
        self.publish(&rows);
    }

    /// Reads the sessions that could be running (see `store::ACTIVITY_SECS`) and every Agy session an outside process
    /// holds.
    fn probe(&self) {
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

    /// The sessions in `sessions` were looked at until now.
    pub(super) fn viewed(&self, sessions: &[SessionId]) {
        let now = self.now_ms();
        let mut status = lock(&self.status);
        let mut changed = false;
        for session in sessions {
            if status.last_viewed.get(session).is_none_or(|t| *t < now) {
                status.last_viewed.insert(session.clone(), now);
                changed = true;
            }
        }
        if changed {
            status.save();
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
    pub(super) fn publish(&self, rows: &[SessionRow]) {
        let publish = self.config().integrations.publish_status;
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
        // The session a focused window shows never turns unread under the user's eyes; one in a window nobody is
        // looking at (behind another app, on another Space) does.
        for session in read {
            let t = rows.iter().find(|r| r.id == session).map_or(now, |r| r.last_event_ms.unwrap_or(r.mtime_ms));
            if status.last_viewed.get(&session).is_none_or(|seen| *seen < t) {
                status.last_viewed.insert(session, now.max(t));
                status.save();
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
        let outside = self.outside(&mut status);
        let status = &mut *status;
        let inputs = StatusInputs {
            publish,
            rows,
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
