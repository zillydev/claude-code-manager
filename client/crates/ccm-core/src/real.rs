//! `RealBackend`: the user's sessions through `store` (both providers' roots, one discovery cache), their own data
//! through `persist` (settings, session meta, returned prompts, the status file, Zed), and every live CLI through
//! `hosts`, whose drivers a provider-dispatching factory starts from the programs it finds.
//!
//! `send` only queues: a worker thread takes the commands in order and does the disk and process work, a poller thread
//! re-discovers and republishes as things change, and a follower per open transcript sends its deltas. Every answer
//! goes through the outbox, whose wakers tell the windows.

mod catalog;
mod config;
mod delete;
mod executable;
mod find;
pub mod live_log;
mod poller;
mod programs;
pub mod scratch;
mod shared;
mod views;
mod watch;
mod worker;
mod zone;

use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

use ccm_domain::{CloseDecision, SessionId};

pub use crate::hosts::wall_clock;
pub use config::{AGY_HOME_REFUSAL, EnvRoots, RealConfig, agy_store};
pub use delete::BUSY;
pub use executable::{FALLBACK_DIRS, Found, find_program, is_runnable};
pub use programs::{LoginEnv, scrubbed};
pub use shared::{APP_OWNER, HostKit, host_kit};
pub use zone::{OffsetAt, offset_at, os_offset_at};

use crate::util::lock;
use crate::{Command, DataPaths, Event, Waker, timing};
use live_log::LiveLog;
use shared::Shared;
use watch::Wake;
use worker::Job;

pub struct RealBackend {
    shared: Arc<Shared>,
    paths: DataPaths,
    jobs: Sender<Job>,
    threads: Mutex<Vec<Thread>>,
    live_log: Option<LiveLog>,
}

/// A thread the quit stops, and how it says it has.
struct Thread {
    handle: JoinHandle<()>,
    done: Receiver<()>,
}

impl RealBackend {
    /// A backend over exactly what `config` names; its threads start now, and nothing is read until the worker's
    /// first job.
    pub fn new(config: RealConfig) -> Result<RealBackend, String> {
        let paths =
            DataPaths { config_dir: config.config_dir.path().to_path_buf(), status_file: config.config_dir.status_json(config.dev_build) };
        let (wake, wakes) = mpsc::channel();
        let interval = config.poll_interval;
        let live_log = config.live.is_some().then(LiveLog::default);
        let shared = Arc::new(Shared::new(config, wake));
        let (jobs, queue) = mpsc::channel();
        let worker = spawn("ccm-worker", &shared, move |shared, done| worker::run(shared, &queue, done))?;
        let poller = spawn("ccm-poller", &shared, move |shared, done| poller::run(shared, &wakes, interval, done));
        let poller = match poller {
            Ok(poller) => poller,
            Err(err) => {
                jobs.send(Job::Stop).ok();
                return Err(err);
            }
        };
        Ok(RealBackend { shared, paths, jobs, threads: Mutex::new(vec![worker, poller]), live_log })
    }

    /// The app's backend: the user's own roots, config dir and discovery cache, as the environment names them.
    pub fn from_env() -> Result<RealBackend, String> {
        RealBackend::new(RealConfig::from_env()?)
    }

    /// The process group of `session`'s CLI while it runs.
    pub fn pgid(&self, session: &SessionId) -> Option<i32> {
        self.shared.hosts.pgid(session)
    }

    /// One poller pass on the caller's thread: re-discovers if the roots changed, sends what changed, republishes the
    /// status file. It blocks on disk, so never call it from a UI thread.
    pub fn poll_now(&self) {
        self.shared.tick();
    }

    /// Adds a waker every later batch of events calls, for as long as the backend lives: the app registers one that
    /// wakes whichever windows are open.
    pub fn add_waker(&self, waker: Waker) {
        self.shared.outbox.add_waker(waker);
    }

    /// Queues `command` for the worker and never waits on it. A `WindowClosed` reaches the hosts' router at once, on
    /// the caller's thread, so the next window's close guard counts it gone even while the worker is busy (a long find);
    /// the worker still applies it to the read tracking in order. Once the quit began, what writes the user's own data (a
    /// later window's draft flush, the composer, meta and settings) is written at once on the caller's thread, the
    /// worker being done or going; anything else is dropped.
    pub fn send(&self, command: Command) {
        if !self.shared.stopping() {
            if let Command::WindowClosed { key } = &command {
                self.shared.hosts.handle(Command::WindowClosed { key: key.clone() });
            }
            self.jobs.send(Job::Command(Box::new(command))).ok();
        } else if matches!(command, Command::Meta(_) | Command::Composer(_) | Command::SaveSettings(_)) {
            self.shared.handle(command);
        }
    }

    /// Whether window `window` (a `label#nonce` key) may close, or with `None` whether the app may quit: never while a
    /// host the close would end is running or waits for the user, by the driver's run state. Only the last open window's
    /// close (or the quit) ends hosts.
    pub fn guard(&self, window: Option<&str>) -> CloseDecision {
        self.shared.hosts.guard(window)
    }

    /// The events queued since the last drain, oldest first.
    pub fn drain(&self) -> Vec<Event> {
        let events = self.shared.outbox.drain();
        if let Some(log) = &self.live_log {
            for event in &events {
                log.observe(event, |session| self.pgid(session));
            }
        }
        events
    }

    /// The configured clock, epoch milliseconds: views measure "3h ago" and time filters from it.
    pub fn now_ms(&self) -> i64 {
        self.shared.now_ms()
    }

    /// The local zone's offset from UTC at `at_ms` (minutes, local minus UTC), so a view can name today's date.
    pub fn utc_offset_min(&self, at_ms: i64) -> i32 {
        zone::offset_at_instant(at_ms.div_euclid(1000), &*self.shared.offset_at)
    }

    /// The config folder and status file on disk, for Settings to name.
    pub fn paths(&self) -> &DataPaths {
        &self.paths
    }

    /// Stops the poller and the followers, closes every host (unread prompts go back to their open window or into
    /// `returned.json` before this returns), lets the worker finish the commands sent before it, removes the status
    /// file, and joins what ended, all within `timing::EXIT_AFTER_FLUSH` plus the hosts' own end. A second call does
    /// nothing.
    pub fn shutdown(&self) {
        if self.shared.stopping.swap(true, Ordering::SeqCst) {
            return;
        }
        let deadline = Instant::now() + timing::EXIT_AFTER_FLUSH;
        self.jobs.send(Job::Stop).ok();
        self.shared.watch.wake(Wake::Stop);
        self.shared.views.close_all();
        self.shared.hosts.shutdown();
        let threads = std::mem::take(&mut *lock(&self.threads));
        for thread in threads {
            // One still busy past the deadline (a long find) is left to end with the process.
            if thread.done.recv_timeout(deadline.saturating_duration_since(Instant::now())).is_ok() {
                thread.handle.join().ok();
            }
        }
        self.shared.unpublish();
        if self.live_log.is_some() {
            eprintln!("{}", live_log::SHUT_DOWN);
        }
    }
}

fn spawn(name: &str, shared: &Arc<Shared>, run: impl FnOnce(&Arc<Shared>, &Sender<()>) + Send + 'static) -> Result<Thread, String> {
    let (done, said) = mpsc::channel();
    let shared = Arc::clone(shared);
    let handle = std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || run(&shared, &done))
        .map_err(|e| format!("could not start the backend's {name} thread: {e}"))?;
    Ok(Thread { handle, done: said })
}

impl Drop for RealBackend {
    fn drop(&mut self) {
        self.shutdown();
    }
}
