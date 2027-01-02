//! `RealBackend`: the user's sessions through `store` (both providers' roots, one discovery cache), their own data
//! through `persist` (settings, session meta, returned prompts, the status file, Zed), and every live CLI through
//! `hosts`, whose drivers a provider-dispatching factory starts from the programs it finds.
//!
//! `send` only queues: a worker thread takes the commands in order and does the disk and process work, a poller thread
//! re-discovers and republishes as things change, and a follower per open transcript sends its deltas. Every answer
//! goes through the outbox, whose wakers tell the windows.

mod archive;
mod automations;
mod catalog;
mod client;
mod config;
mod delete;
mod dirs;
mod engine;
mod executable;
mod find;
mod fork;
pub mod live_log;
mod media;
mod poller;
mod programs;
mod projects;
pub mod scratch;
mod shared;
mod signature;
mod todos;
mod usage;
mod views;
mod watch;
mod worker;
mod zone;

use ccm_domain::{CloseDecision, SessionId};

pub use crate::hosts::wall_clock;
pub use automations::{AutomationReply, AutomationRunner};
pub use config::{AGY_HOME_REFUSAL, EnvRoots, RealConfig, agy_store};
pub use delete::BUSY;
pub use executable::{installed, is_runnable};
pub use programs::{LoginEnv, scrubbed};
pub use shared::{APP_OWNER, HostKit, host_kit};
pub use zone::{OffsetAt, offset_at, os_offset_at};

pub use client::EngineClient;
pub use engine::HostEngine;
pub use fork::{ForkAsk, Forker, Made};
pub use zone::offset_at_instant;

use crate::{Command, DataPaths, Event, Waker};
use live_log::LiveLog;
use worker::Job;

pub struct RealBackend {
    pub(crate) engine: HostEngine,
    live_log: Option<LiveLog>,
}

impl RealBackend {
    pub fn new(config: RealConfig) -> Result<Self, String> {
        let live_log = config.live.is_some().then(LiveLog::default);
        let engine = HostEngine::start(config, None, APP_OWNER, None)?;
        Ok(Self { engine, live_log })
    }

    /// The app's backend: the user's own roots, config dir and discovery cache, as the environment names them.
    pub fn from_env() -> Result<RealBackend, String> {
        RealBackend::new(RealConfig::from_env()?)
    }

    /// The process group of `session`'s CLI while it runs.
    pub fn pgid(&self, session: &SessionId) -> Option<i32> {
        self.engine.shared.hosts.pgid(session)
    }

    /// One poller pass on the caller's thread: re-discovers if the roots changed, sends what changed, republishes the
    /// status file. It blocks on disk, so never call it from a UI thread.
    pub fn poll_now(&self) {
        self.engine.shared.tick();
    }

    /// Adds a waker every later batch of events calls, for as long as the backend lives: the app registers one that
    /// wakes whichever windows are open.
    pub fn add_waker(&self, waker: Waker) {
        self.engine.shared.outbox.add_waker(waker);
    }

    /// Queues `command` for the worker and never waits on it. A `WindowClosed` reaches the hosts' router at once, on
    /// the caller's thread, so the next window's close guard counts it gone even while the worker is busy (a long find);
    /// the worker still applies it to the read tracking in order. Once the quit began, what writes the user's own data (a
    /// later window's draft flush, the composer, meta and settings) is written at once on the caller's thread, the
    /// worker being done or going; anything else is dropped.
    pub fn send(&self, command: Command) {
        if !self.engine.shared.stopping() {
            if let Command::WindowClosed { key } = &command {
                self.engine.shared.hosts.handle(Command::WindowClosed { key: key.clone() });
            }
            self.engine.jobs.send(Job::Command(Box::new(command))).ok();
        } else if matches!(
            command,
            Command::Meta(_) | Command::Composer(_) | Command::SaveSettings(_) | Command::SaveSessions(_) | Command::SaveDevice(_)
        ) {
            self.engine.shared.handle(command);
        }
    }

    /// The in-process app checks the router before discarding its backend on quit.
    pub fn guard(&self, window: Option<&str>) -> CloseDecision {
        self.engine.shared.hosts.guard(window)
    }

    /// The events queued since the last drain, oldest first.
    pub fn drain(&self) -> Vec<Event> {
        let events = self.engine.shared.outbox.drain();
        if let Some(log) = &self.live_log {
            for event in &events {
                log.observe(event, |session| self.pgid(session));
            }
        }
        events
    }

    pub(crate) fn ack_returned(&self, session: &SessionId, prompts: &[ccm_domain::backend::chat::PromptId]) {
        self.engine.jobs.send(Job::Ack(session.clone(), prompts.to_vec())).ok();
    }

    /// The configured clock, epoch milliseconds: views measure "3h ago" and time filters from it.
    pub fn now_ms(&self) -> i64 {
        self.engine.shared.now_ms()
    }

    /// The local zone's offset from UTC at `at_ms` (minutes, local minus UTC), so a view can name today's date.
    pub fn utc_offset_min(&self, at_ms: i64) -> i32 {
        zone::offset_at_instant(at_ms.div_euclid(1000), &*self.engine.shared.offset_at)
    }

    /// The config folder and status file on disk, for Settings to name.
    pub fn paths(&self) -> &DataPaths {
        self.engine.paths()
    }

    pub fn shutdown(&self) {
        if self.engine.shutdown() && self.live_log.is_some() {
            eprintln!("{}", live_log::SHUT_DOWN);
        }
    }
}

impl Drop for RealBackend {
    fn drop(&mut self) {
        self.shutdown();
    }
}
