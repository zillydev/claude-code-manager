//! `send` only queues: while the worker is held inside a slow command, later sends return at once and their answers
//! follow it in order. A window's close alone reaches the hosts' router at once, so the close guard never waits on it.

use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};

use ccm_core::persist::Opener;
use ccm_domain::{CloseDecision, Command, Event, Provider, SessionState};

use super::{Rig, claude};
use crate::{MAIN, NEVER};

/// A Zed that says it was asked, then holds the worker until the test lets go.
struct Gate {
    entered: Mutex<Sender<()>>,
    release: Mutex<Receiver<()>>,
}

impl Opener for Gate {
    fn open_zed(&self, _dir: &Path) -> Result<(), String> {
        self.entered.lock().unwrap_or_else(PoisonError::into_inner).send(()).ok();
        let release = self.release.lock().unwrap_or_else(PoisonError::into_inner);
        release.recv_timeout(NEVER).map_err(|e| format!("never released: {e}"))
    }
}

/// A gate, the opener holding the worker in it, and the channels that say it entered and let it go.
fn gate() -> (Arc<Gate>, Receiver<()>, Sender<()>) {
    let (entered, asked) = mpsc::channel();
    let (release, held) = mpsc::channel();
    (Arc::new(Gate { entered: Mutex::new(entered), release: Mutex::new(held) }), asked, release)
}

#[test]
fn a_held_worker_never_holds_up_send_and_answers_in_order_after() {
    let (gate, asked, release) = gate();
    let mut rig = Rig::with(|_, config| config.opener = gate);
    let work = rig.dirs().work.display().to_string();
    rig.send(Command::OpenInZed { dir: work.clone() });
    asked.recv_timeout(NEVER).unwrap_or_else(|e| panic!("the worker never reached the opener: {e}"));

    rig.send(Command::NewSession { cwd: work.clone(), ask: 1 });
    rig.send(Command::LoadSettings);
    assert!(!rig.drain().iter().any(|e| matches!(e, Event::SessionCreated { .. } | Event::Settings(_))), "both wait behind the open");

    release.send(()).unwrap_or_else(|e| panic!("release: {e}"));
    rig.until("the new session", |e| matches!(e, Event::SessionCreated { .. }));
    rig.until("the settings after it", |e| matches!(e, Event::Settings(_)));
}

/// ⌘W on one window and then on the last while the worker is held in a slow command: the second close still asks
/// about the running host, since the first close reached the router without waiting behind the worker.
#[test]
fn a_held_worker_never_lets_the_last_windows_close_skip_its_guard() {
    const OTHER: &str = "window#2";
    let (gate, asked, release) = gate();
    let mut rig = Rig::with(|dirs, config| {
        config.opener = gate;
        config.claude_binary = Some(claude(dirs, "turn-interrupt-text", &[]));
    });
    rig.window(MAIN);
    rig.window(OTHER);
    let s = rig.new_session(Provider::Claude);
    rig.prompt(&s, "rivers");
    rig.host_state(&s, SessionState::Running);
    assert_eq!(rig.backend.guard(Some(OTHER)), CloseDecision::Allow, "main stays open to take the host");

    rig.send(Command::OpenInZed { dir: rig.dirs().work.display().to_string() });
    asked.recv_timeout(NEVER).unwrap_or_else(|e| panic!("the worker never reached the opener: {e}"));
    rig.send(Command::WindowClosed { key: OTHER.into() });
    let guard = rig.backend.guard(Some(MAIN));
    assert!(matches!(&guard, CloseDecision::Block(r) if r.running == [s.clone()]), "main is the last window: {guard:?}");

    release.send(()).unwrap_or_else(|e| panic!("release: {e}"));
    rig.backend.shutdown();
}
