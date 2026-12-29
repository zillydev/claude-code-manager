//! The transport of the drivers that own a CLI process (`agy acp`, `codex app-server`): a `ChildGroup`, a writer thread
//! owning its stdin, a reader thread feeding stdout lines to the wire, and a stderr tail for the exit.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::process::{ChildStdin, Command, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak, mpsc};
use std::time::Instant;

use ccm_domain::Provider;

use crate::driver::{DriverError, Sink};
use crate::hosts::Clock;
use crate::process::{ChildGroup, each_line, keep_tail};
use crate::timing;
use crate::util::{lock, thread};
pub use crate::wire::{Output, Wire};
use crate::wire_driver::{Core, Transport, WireDriver, unstarted};

/// One CLI process for one session, speaking `W` in lines.
pub type LineDriver<W> = WireDriver<W, Child>;

/// The CLI's process group; dropping it SIGKILLs the group.
pub struct Child {
    group: Arc<Mutex<ChildGroup>>,
    pgid: i32,
    running: Arc<AtomicBool>,
}

impl Transport for Child {
    fn pgid(&self) -> Option<i32> {
        (!self.ended()).then_some(self.pgid)
    }

    fn ended(&self) -> bool {
        !self.running.load(Ordering::SeqCst)
    }

    fn end(&self) {
        lock(&self.group).terminate();
    }
}

impl<W: Wire<Say = String, Heard = str>> WireDriver<W, Child> {
    /// Spawns `command` and writes `wire`'s first lines; `name` (`agy`, `codex`) names the driver's threads.
    pub fn spawn(provider: Provider, name: &str, command: Command, wire: W, sink: Sink, clock: Clock) -> Result<Self, DriverError> {
        let program = command.get_program().to_string_lossy().into_owned();
        let (exit_tx, exit_rx) = mpsc::channel::<ExitStatus>();
        let running = Arc::new(AtomicBool::new(true));
        let on_exit = {
            let running = Arc::clone(&running);
            move |status| {
                running.store(false, Ordering::SeqCst);
                exit_tx.send(status).ok();
            }
        };
        let spawned = ChildGroup::spawn(command, on_exit).map_err(|e| DriverError::Spawn(format!("{program}: {e}")))?;
        let pgid = spawned.group.pgid();
        let transport = Child { group: Arc::new(Mutex::new(spawned.group)), pgid, running };
        let started = Core::start(wire, name, sink, clock).and_then(|(core, lines)| {
            let tail = Arc::new(Mutex::new(VecDeque::new()));
            let (done_tx, done_rx) = mpsc::channel::<()>();
            let threads = [
                thread(&format!("ccm-{name}-write"), move || write(spawned.stdin, lines)),
                thread(&format!("ccm-{name}-read"), {
                    let (core, group, done) = (Arc::clone(&core), Arc::downgrade(&transport.group), done_tx.clone());
                    let name = name.to_owned();
                    move || read(spawned.stdout, &core, &group, &done, &name)
                }),
                thread(&format!("ccm-{name}-stderr"), {
                    let tail = Arc::clone(&tail);
                    move || {
                        keep_tail(spawned.stderr, &tail);
                        done_tx.send(()).ok();
                    }
                }),
                thread(&format!("ccm-{name}-exit"), {
                    let core = Arc::clone(&core);
                    move || exited(&exit_rx, &done_rx, &core, &tail)
                }),
            ];
            match threads.into_iter().find_map(Result::err) {
                Some(err) => Err(unstarted(err)),
                None => Ok(core),
            }
        });
        match started {
            Ok(core) => Ok(WireDriver { provider, core, transport }),
            Err(err) => {
                transport.end();
                Err(err)
            }
        }
    }
}

fn write(mut stdin: ChildStdin, lines: mpsc::Receiver<String>) {
    for line in lines {
        if stdin.write_all(line.as_bytes()).and_then(|()| stdin.write_all(b"\n")).and_then(|()| stdin.flush()).is_err() {
            return;
        }
    }
}

/// Holds the group weakly: dropping the driver must drop the group, whose drop kills it. Reads to the end even after
/// the exit, so the pipe stays open while the group lives.
fn read<W: Wire<Say = String, Heard = str>>(
    stdout: impl Read,
    core: &Core<W>,
    group: &Weak<Mutex<ChildGroup>>,
    done: &mpsc::Sender<()>,
    name: &str,
) {
    each_line(stdout, |line| {
        let failed = core.hear(line);
        if let Some(group) = group.upgrade().filter(|_| failed) {
            thread(&format!("ccm-{name}-fail-start"), move || {
                lock(&group).terminate();
            })
            .ok();
        }
    });
    done.send(()).ok();
}

/// Waits for the CLI's exit, then for stdout and stderr to drain, at most `timing::PIPE_DRAIN`: a descendant that left
/// the group can hold them open for good.
fn exited<W: Wire>(exit: &mpsc::Receiver<ExitStatus>, done: &mpsc::Receiver<()>, core: &Core<W>, tail: &Mutex<VecDeque<String>>) {
    let status = exit.recv().ok();
    let deadline = Instant::now() + timing::PIPE_DRAIN;
    for _ in 0..2 {
        if done.recv_timeout(deadline.saturating_duration_since(Instant::now())).is_err() {
            break;
        }
    }
    let tail = lock(tail).iter().cloned().collect();
    core.exit(status.and_then(|s| s.code()), tail);
}
