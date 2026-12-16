//! The UI holds a connection independently of the machine running its sessions.
use crate::{Command, DataPaths, Event, RealBackend, Waker};
use ccm_domain::{CloseDecision, SessionId, backend::chat::PromptId};
use std::collections::BTreeMap;

pub trait Backend: Send + Sync {
    fn send(&self, command: Command);
    fn send_to(&self, machine: &ccm_domain::MachineId, command: Command) {
        if *machine == ccm_domain::MachineId::Local {
            self.send(command);
        }
    }
    fn drain(&self) -> Vec<Event>;
    fn add_waker(&self, waker: Waker);
    fn guard(&self, window: Option<&str>) -> CloseDecision;
    fn now_ms(&self) -> i64;
    fn utc_offset_min(&self, at_ms: i64) -> i32;
    fn paths(&self) -> &DataPaths;
    fn shutdown(&self);
    fn detach(&self);
    fn stop_sessions(&self, sessions: &[SessionId]) -> Result<(), String>;
    fn viewed(&self) -> BTreeMap<SessionId, i64>;
    fn initial_documents_queued(&self) -> bool {
        false
    }
    fn take_viewed_update(&self) -> Option<BTreeMap<SessionId, i64>> {
        None
    }
    fn ack_returned(&self, session: &SessionId, prompts: &[PromptId]);
    fn ack_returned_on(&self, machine: &ccm_domain::MachineId, session: &SessionId, prompts: &[PromptId]) {
        if *machine == ccm_domain::MachineId::Local {
            self.ack_returned(session, prompts);
        }
    }
    /// Read marks remote daemons reported since the last call, on this Mac's clock.
    fn take_remote_viewed(&self) -> Vec<(ccm_domain::MachineId, BTreeMap<SessionId, i64>)> {
        Vec::new()
    }
    /// Reconnect `machine` now rather than at its next backoff step.
    fn retry_machine(&self, _machine: &ccm_domain::MachineId) {}
}

impl Backend for RealBackend {
    fn send(&self, command: Command) {
        self.send(command)
    }
    fn drain(&self) -> Vec<Event> {
        self.drain()
    }
    fn add_waker(&self, waker: Waker) {
        self.add_waker(waker)
    }
    fn guard(&self, window: Option<&str>) -> CloseDecision {
        self.guard(window)
    }
    fn now_ms(&self) -> i64 {
        self.now_ms()
    }
    fn utc_offset_min(&self, at_ms: i64) -> i32 {
        self.utc_offset_min(at_ms)
    }
    fn paths(&self) -> &DataPaths {
        self.paths()
    }
    fn shutdown(&self) {
        self.shutdown()
    }
    fn detach(&self) {
        self.engine.detach_local()
    }
    fn stop_sessions(&self, sessions: &[SessionId]) -> Result<(), String> {
        self.engine.stop_sessions(sessions)
    }
    fn viewed(&self) -> BTreeMap<SessionId, i64> {
        self.engine.viewed()
    }
    fn ack_returned(&self, session: &SessionId, prompts: &[PromptId]) {
        self.ack_returned(session, prompts);
    }
}
