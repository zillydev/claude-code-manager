//! L2: the real daemon on a real Unix socket in a temp dir, its CLIs scripted by the test and its time virtual, so every
//! verb, timer and refusal runs end to end through the socket, the machine and ccm-core's `Hosts` with no wall-clock
//! wait. One binary, so `cargo test -p claude-code-manager-orch` links once.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod archive;
mod attach;
mod automation;
mod fork;
mod handshake;
mod locks;
mod multi;
mod opencode;
mod orphan;
mod rekey;
mod reload;
mod script;
mod stand_in;
mod verbs;

use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use claude_code_manager_orch::client;
use claude_code_manager_orch::clock::VirtualClock;
use claude_code_manager_orch::config::OrchConfig;
use claude_code_manager_orch::daemon::{self, Handle};
use claude_code_manager_orch::protocol::{Request, Response};

use script::{Factory, Scripted};

/// Bounds every blocking read here: only a hung daemon reaches it; a passing read takes milliseconds.
pub const NEVER: Duration = Duration::from_secs(20);

/// Longer than the daemon goes between looks at its socket, and shorter than its idle exit.
pub const LOOK: u64 = 10_000;

pub struct Rig {
    pub cfg: OrchConfig,
    pub clock: VirtualClock,
    pub factory: Arc<Factory>,
    pub started: mpsc::Receiver<Scripted>,
    pub daemon: Option<Handle>,
    pub dir: tempfile::TempDir,
}

impl Drop for Rig {
    fn drop(&mut self) {
        // Each embedded daemon owns sockets and locks until its loop exits, even after the test drops its clients.
        if let Some(daemon) = self.daemon.take() {
            daemon.shutdown().unwrap();
        }
    }
}

impl Rig {
    pub fn start() -> Rig {
        Rig::start_in(tempfile::tempdir().unwrap())
    }

    pub fn start_in(dir: tempfile::TempDir) -> Rig {
        let cfg = OrchConfig::in_dir(dir.path());
        std::fs::create_dir_all(dir.path().join("work")).unwrap();
        let clock = VirtualClock::new();
        let (factory, started) = Factory::new();
        let daemon =
            daemon::start(cfg.clone(), Arc::new(clock.clone()), Some(factory.clone())).unwrap();
        Rig {
            cfg,
            clock,
            factory,
            started,
            daemon: Some(daemon),
            dir,
        }
    }

    /// The daemon ends and another starts on the same folders.
    pub fn restart(mut self) -> Rig {
        self.daemon.take().unwrap().shutdown().unwrap();
        let dir = std::mem::replace(&mut self.dir, tempfile::tempdir().unwrap());
        Rig::start_in(dir)
    }

    pub fn work(&self) -> String {
        self.dir
            .path()
            .join("work")
            .canonicalize()
            .unwrap()
            .display()
            .to_string()
    }

    /// Sends `request` and reads every response line until the daemon ends the connection.
    pub fn call(&self, request: Request) -> Vec<Response> {
        self.open(request).map(Result::unwrap).collect()
    }

    pub fn one(&self, request: Request) -> Response {
        let mut all = self.call(request);
        assert_eq!(all.len(), 1, "{all:?}");
        all.remove(0)
    }

    pub fn open(&self, request: Request) -> client::Responses {
        client::request(&self.cfg, &request, None)
            .unwrap()
            .deadline(NEVER)
    }

    /// Spawns a session on `provider`; its CLI shakes hands (naming `native`) and its first turn runs.
    pub fn spawn(
        &self,
        provider: ccm_domain::Provider,
        native: Option<&str>,
    ) -> (String, Scripted) {
        let mut pending = self.open(Request::Spawn {
            automation: None,
            provider,
            cwd: self.work(),
            prompt: "go".into(),
            model: None,
            effort: None,
            parent: None,
        });
        let host = script::next(&self.started);
        host.handshake(native);
        let spawned = match pending.next() {
            Some(Ok(Response::Spawned { session, .. })) => (session, host),
            other => panic!("no spawn reply: {other:?}"),
        };
        self.sync();
        spawned
    }

    /// Returns once the daemon has taken in everything the scripted CLIs said before it: their events reach its loop
    /// ahead of this request, and it handles them first.
    pub fn sync(&self) {
        assert!(matches!(self.one(Request::Hello), Response::Hello { .. }));
    }

    /// Moves virtual time on, once the daemon has heard everything said before.
    pub fn advance(&self, ms: u64) {
        self.sync();
        self.clock.advance(ms);
    }

    /// Waits for the daemon to exit on its own.
    pub fn exited(&mut self) {
        let daemon = self.daemon.take().unwrap();
        daemon.join().unwrap();
    }

    pub fn socket(&self) -> PathBuf {
        self.cfg.socket()
    }
}

pub fn wait(sessions: &[&str]) -> Request {
    Request::Wait(claude_code_manager_orch::protocol::WaitSpec {
        sessions: sessions.iter().map(|s| (*s).into()).collect(),
        ..Default::default()
    })
}

pub fn send(session: &str, prompt: &str, now: bool) -> Request {
    Request::Send {
        session: session.into(),
        prompt: prompt.into(),
        now,
        model: None,
        effort: None,
    }
}
