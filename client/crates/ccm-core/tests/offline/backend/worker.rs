//! The worker takes queued commands in order. A close reaches the router immediately for the close guard.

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
    fn open_zed(&self, _target: &str) -> Result<(), String> {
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

    // Both answers take the host event queue. A direct worker reply (Settings) can overtake a host event.
    rig.send(Command::NewSession { cwd: work.clone(), ask: 1 });
    rig.send(Command::NewSession { cwd: work, ask: 2 });
    let created = |e: &Event| matches!(e, Event::SessionCreated { .. });
    assert!(
        !rig.drain().iter().any(|e| created(e) || super::failed(e, "open in zed")),
        "both sends must return while the opener still holds the worker"
    );

    release.send(()).unwrap_or_else(|e| panic!("release: {e}"));
    for expected in [1, 2] {
        let Event::SessionCreated { ask, .. } = rig.until("a queued session", created) else { unreachable!() };
        assert_eq!(ask, expected, "the worker must dispatch queued session requests in send order");
    }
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

/// A folder listing runs off the worker and still answers with its `~` expanded, and a refusal names the path asked.
#[test]
fn a_folder_listing_answers_from_its_own_thread() {
    let mut rig = Rig::new();
    let work = rig.dirs().work;
    for child in ["repo/.git", "plain"] {
        std::fs::create_dir_all(work.join(child)).unwrap_or_else(|e| panic!("{child}: {e}"));
    }
    rig.send(Command::ListDirs { path: "~/work".into() });
    let Event::DirListing { path, listing } = rig.until("the listing", |e| matches!(e, Event::DirListing { .. })) else { unreachable!() };
    assert_eq!(path, "~/work");
    let listing = listing.unwrap_or_else(|e| panic!("listing: {e}"));
    assert_eq!(listing.path, work.display().to_string());
    let entries: Vec<_> = listing.entries.iter().map(|e| (e.name.as_str(), e.is_git)).collect();
    assert_eq!(entries, [("plain", false), ("repo", true)]);

    rig.send(Command::ListDirs { path: "relative".into() });
    let refused = rig.until("the refusal", |e| matches!(e, Event::DirListing { path, .. } if path == "relative"));
    assert!(matches!(&refused, Event::DirListing { listing: Err(e), .. } if e.starts_with("relative: ")), "{refused:?}");
}
