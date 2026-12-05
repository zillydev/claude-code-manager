//! `BackendHooks`: what an L3 or offline test reaches a `FakeBackend` through. The drivers' hooks pass through (hold a
//! point, release it, inject an event or an exit, wait until a driver parks), and the store takes injected listings and
//! file growth, which reach the windows as `Event::Sessions` and as each open view's `TranscriptDelta`.

use std::sync::Arc;
use std::time::Duration;

use ccm_domain::backend::chat::{ChatEvent, HostExit};
use ccm_domain::backend::transcript::TranscriptDelta;
use ccm_domain::{Provider, SessionId, SessionRow};

use super::driver::FakeProbes;
use super::hooks::FakeHooks;
use super::serve::Shared;
use crate::hosts::Hosts;

/// Cheap to clone; every clone reaches the same backend.
#[derive(Clone)]
pub struct BackendHooks {
    driver: FakeHooks,
    probes: FakeProbes,
    shared: Arc<Shared>,
    hosts: Hosts,
}

impl BackendHooks {
    pub(super) fn new(driver: FakeHooks, probes: FakeProbes, shared: Arc<Shared>, hosts: Hosts) -> BackendHooks {
        BackendHooks { driver, probes, shared, hosts }
    }

    /// The providers whose CLI was asked what it offers, oldest first.
    pub fn probes(&self) -> Vec<Provider> {
        self.probes.asked().into_iter().map(|(provider, _)| provider).collect()
    }

    /// Answers the probe `provider`'s CLI holds (`FakeProbe::Hold`) as it would; false when none is held.
    pub fn answer_probe(&self, provider: Provider) -> bool {
        self.probes.answer(provider)
    }

    /// Fails the probe `provider`'s CLI holds with `why`; false when none is held.
    pub fn fail_probe(&self, provider: Provider, why: &str) -> bool {
        self.probes.fail(provider, why)
    }

    /// The scripted drivers' own hooks.
    pub fn driver(&self) -> &FakeHooks {
        &self.driver
    }

    /// `FakeHooks::hold`: `session`'s driver stops at `point` until `release`.
    pub fn hold(&self, session: &SessionId, point: &str) {
        self.driver.hold(session, point);
    }

    pub fn release(&self, session: &SessionId, point: &str) {
        self.driver.release(session, point);
    }

    /// `FakeHooks::inject_event`: false when no driver runs for `session`.
    pub fn inject_event(&self, session: &SessionId, event: ChatEvent) -> bool {
        self.driver.inject_event(session, event)
    }

    /// `FakeHooks::inject_exit`: `session`'s CLI dies with `exit`.
    pub fn inject_exit(&self, session: &SessionId, exit: HostExit) -> bool {
        self.driver.inject_exit(session, exit)
    }

    pub fn parked(&self, session: &SessionId) -> Option<String> {
        self.driver.parked(session)
    }

    pub fn wait_parked(&self, session: &SessionId, point: &str, timeout: Duration) -> bool {
        self.driver.wait_parked(session, point, timeout)
    }

    pub fn wait_settled(&self, session: &SessionId, timeout: Duration) -> Option<String> {
        self.driver.wait_settled(session, timeout)
    }

    /// Lists `rows` as a discovery that found them would (one already listed under the same id is replaced), and the
    /// hosts learn where each starts.
    pub fn inject_sessions(&self, rows: Vec<SessionRow>) {
        self.hosts.learn(&rows);
        self.shared.with(|store, _| store.list(rows));
    }

    /// Grows `session`'s file by `delta`, as its CLI appending would: every view following it hears the change.
    pub fn inject_delta(&self, session: &SessionId, delta: &TranscriptDelta) {
        self.shared.with(|store, _| store.write(session, delta));
    }
}
