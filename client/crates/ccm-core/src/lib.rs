//! Claude Code Manager's backend behind one coarse trait: `Command`s in, `Event`s out. `RealBackend`
//! reads sessions through claude-code-manager-core; `FakeBackend` answers from named in-memory
//! scenarios, so every view and binary walk runs without disk, network or a live CLI.

#![deny(clippy::unwrap_used, clippy::expect_used)]

pub mod fake;
mod outbox;
pub mod real;
pub mod timing;

use std::sync::Arc;

pub use ccm_domain::{Command, Event};
pub use fake::FakeBackend;
pub use real::RealBackend;

/// Called from any thread once events are queued; the UI passes its event loop's wake.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

pub trait Backend: Send + Sync {
    /// Adds a waker every later batch of events calls; each window registers its own.
    fn add_waker(&self, waker: Waker);
    /// Handles `command`, queueing the events that answer it.
    fn send(&self, command: Command);
    /// The events queued since the last drain, oldest first.
    fn drain(&self) -> Vec<Event>;
    /// Stops the backend's work before the process ends; blocks until what must survive is written. Every open
    /// window's quit hook calls it, so a second call finds nothing left to do.
    fn shutdown(&self);
}
