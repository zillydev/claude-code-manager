//! The process shell: `agy acp` in a `ChildGroup`, a writer thread owning its stdin, a reader thread feeding stdout
//! lines to the translator, a stderr tail, and an emitter thread that hands events to the sink in the order the
//! translator made them. `ChatEvent::Exit` follows the leader's exit once stdout has drained (or
//! `timing::PIPE_DRAIN` passed), and nothing follows it.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::process::{ChildStdin, Command, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak, mpsc};
use std::time::Instant;

use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatEvent, HostExit};

use super::probe::probe;
use super::reconcile::Reconciled;
use super::translate::{Output, Translator};
use super::{ACP_ARGS, ENV_REMOVE};
use crate::driver::{ChatDriver, DriverError, DriverFactory, DriverInput, DriverSpec, ProbeDone, Sink, answer_on_thread};
use crate::hosts::{Clock, wall_clock};
use crate::process::{ChildGroup, each_line, keep_tail};
use crate::timing;
use crate::util::{lock, thread};

/// Starts `AgyDriver`s; refuses any other provider.
#[derive(Clone, Copy, Debug, Default)]
pub struct AgyDriverFactory;

impl DriverFactory for AgyDriverFactory {
    fn start(&self, provider: Provider, spec: DriverSpec, sink: Sink) -> Result<Box<dyn ChatDriver>, DriverError> {
        match provider {
            Provider::Agy => AgyDriver::host(spec, sink, wall_clock()),
            Provider::Claude | Provider::Codex => Err(DriverError::Unsupported("AgyDriverFactory starts agy only".into())),
        }
    }

    fn probe(&self, provider: Provider, spec: DriverSpec, done: ProbeDone) {
        match provider {
            Provider::Agy => {
                answer_on_thread("ccm-agy-probe", move || probe(&spec, timing::INFO_PROBE), done, |why| Err(DriverError::Spawn(why)));
            }
            Provider::Claude | Provider::Codex => done(Err(DriverError::Unsupported("AgyDriverFactory asks agy only".into()))),
        }
    }
}

/// What the reader, the host's calls and the exit share; events are queued under its lock so they keep their order.
struct Shared {
    translator: Translator,
    events: mpsc::Sender<ChatEvent>,
    lines: Option<mpsc::Sender<String>>,
    closed: bool,
    exited: bool,
    /// What the translator stamps events with.
    clock: Clock,
}

impl Shared {
    fn dispatch(&mut self, out: Output) {
        for event in out.events {
            self.events.send(event).ok();
        }
        if let Some(lines) = &self.lines {
            for line in out.lines {
                lines.send(line).ok();
            }
        }
    }
}

/// One `agy acp` for one session.
pub struct AgyDriver {
    shared: Arc<Mutex<Shared>>,
    group: Arc<Mutex<ChildGroup>>,
    pgid: i32,
    running: Arc<AtomicBool>,
}

impl AgyDriver {
    /// Spawns `program program_args… acp --disable-telemetry` in `spec.cwd` with `spec.env`, and starts the handshake;
    /// prompts sent before the session opens are written once it has.
    pub fn start(spec: DriverSpec, sink: Sink) -> Result<AgyDriver, DriverError> {
        AgyDriver::start_on(spec, sink, wall_clock())
    }

    /// An Agy host: the driver on `spec`, its events stamped by `clock` and reconciled against its steps.
    pub fn host(spec: DriverSpec, sink: Sink, clock: Clock) -> Result<Box<dyn ChatDriver>, DriverError> {
        let start = |spec, sink| Ok(Box::new(AgyDriver::start_on(spec, sink, clock)?) as Box<dyn ChatDriver>);
        Ok(Box::new(Reconciled::wrap(spec, sink, start)?))
    }

    /// `start`, its events stamped by `clock` (the backend's).
    pub fn start_on(spec: DriverSpec, sink: Sink, clock: Clock) -> Result<AgyDriver, DriverError> {
        let command = command(&spec, &ACP_ARGS);
        let (exit_tx, exit_rx) = mpsc::channel::<ExitStatus>();
        let running = Arc::new(AtomicBool::new(true));
        let on_exit = {
            let running = Arc::clone(&running);
            move |status| {
                running.store(false, Ordering::SeqCst);
                exit_tx.send(status).ok();
            }
        };
        let spawned = ChildGroup::spawn(command, on_exit).map_err(|e| DriverError::Spawn(format!("{}: {e}", spec.program.display())))?;
        let pgid = spawned.group.pgid();
        let group = Arc::new(Mutex::new(spawned.group));
        let (event_tx, event_rx) = mpsc::channel();
        let (line_tx, line_rx) = mpsc::channel();
        let mut translator = Translator::new(spec);
        let first = translator.start();
        let shared =
            Arc::new(Mutex::new(Shared { translator, events: event_tx, lines: Some(line_tx), closed: false, exited: false, clock }));
        lock(&shared).dispatch(first);
        let tail = Arc::new(Mutex::new(VecDeque::new()));
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let threads = [
            thread("ccm-agy-emit", move || emit(event_rx, &sink)),
            thread("ccm-agy-write", move || write(spawned.stdin, line_rx)),
            thread("ccm-agy-read", {
                let (shared, group, done) = (Arc::clone(&shared), Arc::downgrade(&group), done_tx.clone());
                move || read(spawned.stdout, &shared, &group, &done)
            }),
            thread("ccm-agy-stderr", {
                let tail = Arc::clone(&tail);
                move || {
                    keep_tail(spawned.stderr, &tail);
                    done_tx.send(()).ok();
                }
            }),
            thread("ccm-agy-exit", {
                let shared = Arc::clone(&shared);
                move || exited(&exit_rx, &done_rx, &shared, &tail)
            }),
        ];
        if let Some(err) = threads.into_iter().find_map(Result::err) {
            lock(&group).terminate();
            return Err(DriverError::Spawn(format!("could not start the driver's threads: {err}")));
        }
        Ok(AgyDriver { shared, group, pgid, running })
    }
}

/// `spec`'s program with `args` after its own, in its folder and environment, never with `ENV_REMOVE`.
pub(super) fn command(spec: &DriverSpec, args: &[&str]) -> Command {
    let mut command = Command::new(&spec.program);
    command.args(&spec.program_args).args(args).current_dir(&spec.cwd);
    command.envs(spec.env.iter().map(|(k, v)| (k, v)));
    for key in spec.env_remove.iter().map(String::as_str).chain(ENV_REMOVE) {
        command.env_remove(key);
    }
    command
}

fn emit(events: mpsc::Receiver<ChatEvent>, sink: &Sink) {
    for event in events {
        let last = matches!(event, ChatEvent::Exit { .. });
        sink(event);
        if last {
            return;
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
fn read(stdout: impl Read, shared: &Mutex<Shared>, group: &Weak<Mutex<ChildGroup>>, done: &mpsc::Sender<()>) {
    each_line(stdout, |line| {
        let mut state = lock(shared);
        if state.exited {
            return;
        }
        let now = (state.clock)();
        let out = state.translator.on_line(line, now);
        let fail_start = out.fail_start;
        state.dispatch(out);
        drop(state);
        if let Some(group) = group.upgrade().filter(|_| fail_start) {
            thread("ccm-agy-fail-start", move || {
                lock(&group).terminate();
            })
            .ok();
        }
    });
    done.send(()).ok();
}

/// Waits for the CLI's exit, then for stdout and stderr to drain, and sends the last event.
fn exited(exit: &mpsc::Receiver<ExitStatus>, done: &mpsc::Receiver<()>, shared: &Mutex<Shared>, tail: &Mutex<VecDeque<String>>) {
    let status = exit.recv().ok();
    let deadline = Instant::now() + timing::PIPE_DRAIN;
    for _ in 0..2 {
        if done.recv_timeout(deadline.saturating_duration_since(Instant::now())).is_err() {
            break;
        }
    }
    let mut state = lock(shared);
    state.exited = true;
    state.lines = None;
    let exit = HostExit {
        code: status.and_then(|s| s.code()),
        stderr_tail: lock(tail).iter().cloned().collect(),
        closed: state.closed,
        at_start: !state.translator.live(),
        during_turn: state.translator.in_turn(),
        spawn_failed: false,
    };
    state.events.send(ChatEvent::Exit { exit }).ok();
}

impl ChatDriver for AgyDriver {
    fn provider(&self) -> Provider {
        Provider::Agy
    }

    fn input(&self, input: DriverInput) -> Result<(), DriverError> {
        let mut state = lock(&self.shared);
        if state.exited || state.lines.is_none() {
            return Err(DriverError::Gone);
        }
        let now = (state.clock)();
        let out = state.translator.input(input, now)?;
        state.dispatch(out);
        Ok(())
    }

    fn close(&self) {
        {
            let mut state = lock(&self.shared);
            state.closed = true;
            state.lines = None;
        }
        lock(&self.group).terminate();
    }

    fn pgid(&self) -> Option<i32> {
        self.running.load(Ordering::SeqCst).then_some(self.pgid)
    }
}

impl Drop for AgyDriver {
    /// Dropping the driver ends the CLI as `close` does, without the grace: `ChildGroup`'s drop SIGKILLs the group.
    fn drop(&mut self) {
        lock(&self.shared).closed = true;
    }
}
