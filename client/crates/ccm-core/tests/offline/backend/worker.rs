//! `send` only queues: while the worker is held inside a slow command, later sends return at once and their answers
//! follow it in order.

use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};

use ccm_core::persist::Opener;
use ccm_domain::{Command, Event, Provider};

use super::Rig;
use crate::NEVER;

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

#[test]
fn a_held_worker_never_holds_up_send_and_answers_in_order_after() {
    let (entered, asked) = mpsc::channel();
    let (release, held) = mpsc::channel();
    let gate = Arc::new(Gate { entered: Mutex::new(entered), release: Mutex::new(held) });
    let mut rig = Rig::with(|_, config| config.opener = gate);
    let work = rig.dirs().work.display().to_string();
    rig.send(Command::OpenInZed { dir: work.clone() });
    asked.recv_timeout(NEVER).unwrap_or_else(|e| panic!("the worker never reached the opener: {e}"));

    rig.send(Command::NewSession { provider: Provider::Claude, cwd: work.clone(), ask: 1 });
    rig.send(Command::LoadSettings);
    assert!(!rig.drain().iter().any(|e| matches!(e, Event::SessionCreated { .. } | Event::Settings(_))), "both wait behind the open");

    release.send(()).unwrap_or_else(|e| panic!("release: {e}"));
    rig.until("the new session", |e| matches!(e, Event::SessionCreated { .. }));
    rig.until("the settings after it", |e| matches!(e, Event::Settings(_)));
}
