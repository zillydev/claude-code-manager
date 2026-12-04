//! The `LiveLanes` decorator: the real backend as a live run sees it. It refuses what could reach past the lanes and
//! logs the `ccm-live:` lines the harness checks and cleans up after.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ccm_core::real::lanes::{Lanes, inside};
use ccm_core::{Backend, Command, DataPaths, Event, Waker};
use ccm_domain::SessionId;
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, HostPhase};

use super::{OUTSIDE, REFUSED, SHUT_DOWN, group_line, live_line};

/// The process group `session`'s CLI runs in while it runs.
pub type PgidOf = Box<dyn Fn(&SessionId) -> Option<i32> + Send + Sync>;

/// A backend whose sessions start only inside their CLI's lane and whose hosts start only on sessions this run made.
pub struct LiveLanes {
    inner: Arc<dyn Backend>,
    lanes: Lanes,
    pgid: PgidOf,
    refused: Mutex<Vec<Event>>,
    wakers: Mutex<Vec<Waker>>,
    /// The sessions this run created, or that a CLI or a fork made from one; only these may start a host.
    ours: Mutex<HashSet<SessionId>>,
    /// The hosts whose process group is already logged, by session and generation.
    grouped: Mutex<HashSet<(SessionId, u64)>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl LiveLanes {
    pub fn new(inner: Arc<dyn Backend>, lanes: Lanes, pgid: PgidOf) -> LiveLanes {
        LiveLanes {
            inner,
            lanes,
            pgid,
            refused: Mutex::new(Vec::new()),
            wakers: Mutex::new(Vec::new()),
            ours: Mutex::new(HashSet::new()),
            grouped: Mutex::new(HashSet::new()),
        }
    }

    /// Why `command` must not reach the real backend, if it must not.
    fn refusal(&self, command: &Command) -> Option<&'static str> {
        match command {
            Command::NewSession { provider, cwd } => (!inside(self.lanes.of(*provider), cwd.as_ref())).then_some(OUTSIDE),
            Command::Delete { .. } | Command::OpenInZed { .. } => Some(REFUSED),
            // A discovered session may name a folder outside the lane, and its CLI would start there.
            Command::Chat { session, command: ChatCommand::Send { .. }, .. } => (!lock(&self.ours).contains(session)).then_some(OUTSIDE),
            _ => None,
        }
    }

    /// Notes what `event` says of this run's sessions and hosts, logging the lines the harness follows.
    fn observe(&self, event: &Event) {
        if let Some(line) = live_line(event) {
            eprintln!("{line}");
        }
        let mut ours = lock(&self.ours);
        match event {
            Event::SessionCreated { session, .. } => {
                ours.insert(session.clone());
            }
            Event::SessionRekeyed { from, to } if ours.contains(from) => {
                ours.insert(to.clone());
            }
            // A fork keeps its source's folder, so it is this run's only when the source is.
            Event::Forked { from, made: Ok(made), .. } if ours.contains(from) => {
                ours.insert(made.clone());
            }
            Event::Chat(env) if matches!(env.event, ChatEvent::Phase { phase: HostPhase::Live }) => {
                drop(ours);
                if let Some(pgid) = (self.pgid)(&env.session)
                    && lock(&self.grouped).insert((env.session.clone(), env.host))
                {
                    eprintln!("{}", group_line(pgid, &env.session));
                }
            }
            _ => {}
        }
    }
}

impl Backend for LiveLanes {
    fn add_waker(&self, waker: Waker) {
        lock(&self.wakers).push(Arc::clone(&waker));
        self.inner.add_waker(waker);
    }

    fn send(&self, command: Command) {
        let Some(why) = self.refusal(&command) else {
            return self.inner.send(command);
        };
        lock(&self.refused).push(Event::Failed { what: "live run".into(), error: why.into() });
        let wakers = lock(&self.wakers).clone();
        for wake in wakers {
            wake();
        }
    }

    fn drain(&self) -> Vec<Event> {
        let mut events = std::mem::take(&mut *lock(&self.refused));
        let inner = self.inner.drain();
        for event in &inner {
            self.observe(event);
        }
        events.extend(inner);
        events
    }

    fn guard(&self, window: Option<&str>) -> ccm_domain::CloseDecision {
        self.inner.guard(window)
    }

    fn now_ms(&self) -> i64 {
        self.inner.now_ms()
    }

    fn frame_clock(&self, now_s: f64) {
        self.inner.frame_clock(now_s);
    }

    fn utc_offset_min(&self, at_ms: i64) -> i32 {
        self.inner.utc_offset_min(at_ms)
    }

    fn paths(&self) -> Option<DataPaths> {
        self.inner.paths()
    }

    fn shutdown(&self) {
        self.inner.shutdown();
        eprintln!("{SHUT_DOWN}");
    }
}

#[cfg(test)]
mod tests;
