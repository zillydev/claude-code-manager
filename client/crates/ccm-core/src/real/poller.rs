//! The poller: probes which sessions were written lately and what outside processes holding Agy sessions do,
//! re-discovers when the roots' signature moves, sends the list with each session's state laid over it (its host's,
//! else core's verdict on the probe), follows a new session's view once its file is listed, and publishes the status
//! file when Settings ask for it. It wakes every `RealConfig::poll_interval` and at once when a host's state changes
//! or a window shows another session or takes focus; it never sleeps.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use ccm_domain::{Provider, SessionId, SessionRow};

use crate::persist::{Holder, HostedSession, Outside, Probed, StatusInputs, StatusPublisher};
use crate::store::External;
use crate::util::lock;

use super::shared::Shared;
use super::watch::Wake;

/// The status file and what it is built from beside the hosts.
pub(super) struct Status {
    publisher: StatusPublisher,
    /// When the user last looked at each session, epoch ms: a reply newer than that is unread.
    last_viewed: BTreeMap<SessionId, i64>,
    /// When each hosted session was first seen hosted, epoch ms.
    started: BTreeMap<SessionId, i64>,
    /// What the last probe found of sessions no host here runs, and when hosts here ended.
    outside: Outside,
    /// When the probe first saw each session an outside agy holds at its prompt, while it stays so, epoch ms.
    parked_since: BTreeMap<SessionId, i64>,
    /// The quit removed the file: nothing publishes again.
    done: bool,
}

impl Status {
    pub(super) fn new(publisher: StatusPublisher) -> Status {
        Status {
            publisher,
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
    /// One poller pass.
    pub(super) fn tick(&self) {
        if self.stopping() {
            return;
        }
        self.probe();
        self.refresh(false);
        self.follow_listed();
        self.publish(&self.rows());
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

    /// The last probe with every host end recorded until now. Called after reading `hosts.activity()`: the host
    /// manager records an end before a list without that host can be read, so no unhosted session misses its end.
    pub(super) fn outside(&self, status: &mut Status) -> Outside {
        status.outside.exited = self.watch.exits();
        status.outside.clone()
    }

    /// The sessions in `sessions` were looked at until now.
    pub(super) fn viewed(&self, sessions: &[SessionId]) {
        let now = self.now_ms();
        let mut status = lock(&self.status);
        for session in sessions {
            status.last_viewed.insert(session.clone(), now);
        }
    }

    /// Writes the status file when publishing is on and what it says changed; removes this process's file when off.
    fn publish(&self, rows: &[SessionRow]) {
        let publish = self.config().integrations.publish_status;
        let activity = self.hosts.activity();
        // Asked ahead of the status lock: a hosted session no list holds yet runs on the provider `SetProvider` named.
        let providers: BTreeMap<SessionId, Provider> =
            activity.iter().filter_map(|a| Some((a.session.clone(), self.hosts.provider(&a.session)?))).collect();
        let (numbers, read) = {
            let windows = lock(&self.windows);
            (windows.numbers.clone(), windows.read().cloned())
        };
        let now = self.now_ms();
        let mut status = lock(&self.status);
        if status.done {
            return;
        }
        status.started.retain(|s, _| activity.iter().any(|a| &a.session == s));
        for a in &activity {
            status.started.entry(a.session.clone()).or_insert(now);
        }
        // The session a focused window shows never turns unread under the user's eyes; one in a window nobody is
        // looking at (behind another app, on another Space) does.
        if let Some(session) = read {
            status.last_viewed.insert(session, now);
        }
        let hosted: Vec<HostedSession> = activity
            .iter()
            .map(|a| {
                let row = rows.iter().find(|r| r.id == a.session);
                HostedSession {
                    session: a.session.clone(),
                    provider: row.map(|r| r.provider).or_else(|| providers.get(&a.session).copied()).unwrap_or(Provider::Claude),
                    cwd: row.and_then(|r| r.cwd.clone()).or_else(|| self.watch.created(&a.session)),
                    state: a.state,
                    window_number: a.window.as_ref().and_then(|w| numbers.get(w).copied()),
                    started_ms: status.started.get(&a.session).copied().unwrap_or(now),
                }
            })
            .collect();
        let outside = self.outside(&mut status);
        let status = &mut *status;
        let inputs = StatusInputs { publish, rows, hosted: &hosted, outside: &outside, last_viewed: &status.last_viewed, now_ms: now };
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
