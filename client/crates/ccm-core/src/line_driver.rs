//! The process shell the JSON-RPC drivers share (`agy acp`, `codex app-server`): the CLI in a `ChildGroup`, a writer
//! thread owning its stdin, a reader thread feeding stdout lines to the driver's sans-IO `Wire`, a stderr tail, and an
//! emitter thread that hands events to the sink in the order the wire made them. `ChatEvent::Exit` follows the leader's
//! exit once stdout has drained (or `timing::PIPE_DRAIN` passed), and nothing follows it. A title the wire asks for is
//! asked on a thread of its own and handed back to the wire while the CLI still runs.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::process::{ChildStdin, Command, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak, mpsc};
use std::time::Instant;

use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatEvent, HostExit, PromptId};

use crate::driver::{ChatDriver, DriverError, DriverInput, Sink, TitleAsk, Titled};
use crate::hosts::Clock;
use crate::process::{ChildGroup, each_line, keep_tail};
use crate::timing;
use crate::util::{lock, thread, wait};

/// What one line or input produced.
#[derive(Debug, Default, PartialEq)]
pub struct Output {
    pub events: Vec<ChatEvent>,
    /// Lines for the CLI's stdin, in order.
    pub lines: Vec<String>,
    /// The session could not be opened: the driver ends the CLI.
    pub fail_start: bool,
    /// A title to ask Claude for, off the driver's threads; `Wire::titled` hears what it came to.
    pub title: Option<TitleAsk>,
}

impl Output {
    pub fn merge(&mut self, more: Output) {
        self.events.extend(more.events);
        self.lines.extend(more.lines);
        self.fail_start |= more.fail_start;
        self.title = more.title.or(self.title.take());
    }
}

/// A CLI's protocol with no process, clock or thread: lines and the host's inputs in, events and lines out.
pub trait Wire: Send + 'static {
    /// The first lines, written as the CLI starts.
    fn start(&mut self) -> Output;
    fn on_line(&mut self, line: &str, now_ms: i64) -> Output;
    fn input(&mut self, input: DriverInput, now_ms: i64) -> Result<Output, DriverError>;
    /// The session is open and takes prompts.
    fn live(&self) -> bool;
    /// A turn is running or parked on a card.
    fn in_turn(&self) -> bool;
    /// Lines the CLI must hear before the host ends it (Codex's queued rows, which outlive its process).
    fn closing(&mut self) -> Output {
        Output::default()
    }
    /// Whether the CLI answered everything `closing` wrote.
    fn closed_clean(&self) -> bool {
        true
    }
    /// `ChatDriver::returned_unsettled`.
    fn returned_unsettled(&self) -> Vec<PromptId> {
        Vec::new()
    }
    /// What the title `Output::title` asked for came to, heard only while the CLI runs and the host has not closed.
    fn titled(&mut self, titled: Titled, now_ms: i64) -> Output {
        drop((titled, now_ms));
        Output::default()
    }
}

/// What the reader, the host's calls and the exit share; events are queued under its lock so they keep their order.
struct Shared<W> {
    wire: W,
    events: mpsc::Sender<ChatEvent>,
    lines: Option<mpsc::Sender<String>>,
    closed: bool,
    exited: bool,
    /// What the wire stamps events with.
    clock: Clock,
    /// Itself, for a title's thread, which must never keep a dropped driver's state alive.
    me: Weak<Mutex<Shared<W>>>,
}

impl<W: Wire> Shared<W> {
    fn dispatch(&mut self, out: Output) {
        for event in out.events {
            self.events.send(event).ok();
        }
        if let Some(lines) = &self.lines {
            for line in out.lines {
                lines.send(line).ok();
            }
        }
        if let Some(ask) = out.title {
            let me = self.me.clone();
            if let Err(err) = thread("ccm-title-ask", move || answer_title(&me, &ask)) {
                let failed = Titled::Failed(ccm_domain::backend::TitleFailure::Failed(format!("could not start a thread: {err}")));
                let now = (self.clock)();
                let more = self.wire.titled(failed, now);
                self.dispatch(more);
            }
        }
    }
}

/// Asks `ask` and hands what it came to back to the wire, unless the host closed or the CLI ended meanwhile: a session
/// still untitled is asked again when a host next opens it.
fn answer_title<W: Wire>(shared: &Weak<Mutex<Shared<W>>>, ask: &TitleAsk) {
    let titled = crate::claude::title_for(ask);
    let Some(shared) = shared.upgrade() else { return };
    let mut state = lock(&shared);
    if state.closed || state.exited || state.lines.is_none() {
        eprintln!("ccm-core: the host of {} closed before its title came ({titled:?})", ask.asker.claude.session);
        return;
    }
    let now = (state.clock)();
    let out = state.wire.titled(titled, now);
    state.dispatch(out);
}

/// One CLI process for one session, speaking `W`.
pub struct LineDriver<W: Wire> {
    provider: Provider,
    shared: Arc<Mutex<Shared<W>>>,
    /// Notified after the wire heard each line.
    heard: Arc<Condvar>,
    group: Arc<Mutex<ChildGroup>>,
    pgid: i32,
    running: Arc<AtomicBool>,
}

impl<W: Wire> LineDriver<W> {
    /// Spawns `command` and writes `wire`'s first lines; `name` (`agy`, `codex`) names the driver's threads.
    pub fn spawn(provider: Provider, name: &str, command: Command, mut wire: W, sink: Sink, clock: Clock) -> Result<Self, DriverError> {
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
        let group = Arc::new(Mutex::new(spawned.group));
        let (event_tx, event_rx) = mpsc::channel();
        let (line_tx, line_rx) = mpsc::channel();
        let first = wire.start();
        let shared = Arc::new_cyclic(|me| {
            Mutex::new(Shared { wire, events: event_tx, lines: Some(line_tx), closed: false, exited: false, clock, me: me.clone() })
        });
        lock(&shared).dispatch(first);
        let tail = Arc::new(Mutex::new(VecDeque::new()));
        let heard = Arc::new(Condvar::new());
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let threads = [
            thread(&format!("ccm-{name}-emit"), move || emit(event_rx, &sink)),
            thread(&format!("ccm-{name}-write"), move || write(spawned.stdin, line_rx)),
            thread(&format!("ccm-{name}-read"), {
                let (shared, heard, group, done) = (Arc::clone(&shared), Arc::clone(&heard), Arc::downgrade(&group), done_tx.clone());
                let name = name.to_owned();
                move || read(spawned.stdout, &shared, &heard, &group, &done, &name)
            }),
            thread(&format!("ccm-{name}-stderr"), {
                let tail = Arc::clone(&tail);
                move || {
                    keep_tail(spawned.stderr, &tail);
                    done_tx.send(()).ok();
                }
            }),
            thread(&format!("ccm-{name}-exit"), {
                let shared = Arc::clone(&shared);
                move || exited(&exit_rx, &done_rx, &shared, &tail)
            }),
        ];
        if let Some(err) = threads.into_iter().find_map(Result::err) {
            lock(&group).terminate();
            return Err(DriverError::Spawn(format!("could not start the driver's threads: {err}")));
        }
        Ok(LineDriver { provider, shared, heard, group, pgid, running })
    }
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
fn read<W: Wire>(
    stdout: impl Read,
    shared: &Mutex<Shared<W>>,
    heard: &Condvar,
    group: &Weak<Mutex<ChildGroup>>,
    done: &mpsc::Sender<()>,
    name: &str,
) {
    each_line(stdout, |line| {
        let mut state = lock(shared);
        if state.exited {
            return;
        }
        let now = (state.clock)();
        let out = state.wire.on_line(line, now);
        let fail_start = out.fail_start;
        state.dispatch(out);
        drop(state);
        heard.notify_all();
        if let Some(group) = group.upgrade().filter(|_| fail_start) {
            thread(&format!("ccm-{name}-fail-start"), move || {
                lock(&group).terminate();
            })
            .ok();
        }
    });
    done.send(()).ok();
    heard.notify_all();
}

/// Waits for the CLI's exit, then for stdout and stderr to drain, and sends the last event.
fn exited<W: Wire>(
    exit: &mpsc::Receiver<ExitStatus>,
    done: &mpsc::Receiver<()>,
    shared: &Mutex<Shared<W>>,
    tail: &Mutex<VecDeque<String>>,
) {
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
        at_start: !state.wire.live(),
        during_turn: state.wire.in_turn(),
        spawn_failed: false,
    };
    state.events.send(ChatEvent::Exit { exit }).ok();
}

impl<W: Wire> ChatDriver for LineDriver<W> {
    fn provider(&self) -> Provider {
        self.provider
    }

    fn input(&self, input: DriverInput) -> Result<(), DriverError> {
        let mut state = lock(&self.shared);
        if state.exited || state.lines.is_none() {
            return Err(DriverError::Gone);
        }
        let now = (state.clock)();
        let out = state.wire.input(input, now)?;
        state.dispatch(out);
        Ok(())
    }

    /// Writes the wire's `closing` lines and gives the CLI up to `timing::CLOSE_FLUSH` to answer them, then ends it.
    fn close(&self) {
        let mut state = lock(&self.shared);
        state.closed = true;
        let last = state.wire.closing();
        state.dispatch(Output { events: Vec::new(), title: None, ..last });
        let deadline = Instant::now() + timing::CLOSE_FLUSH;
        while !state.wire.closed_clean() && !state.exited && self.running.load(Ordering::SeqCst) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            state = wait(&self.heard, state, left);
        }
        state.lines = None;
        drop(state);
        lock(&self.group).terminate();
    }

    fn pgid(&self) -> Option<i32> {
        self.running.load(Ordering::SeqCst).then_some(self.pgid)
    }

    fn returned_unsettled(&self) -> Vec<PromptId> {
        lock(&self.shared).wire.returned_unsettled()
    }
}

impl<W: Wire> Drop for LineDriver<W> {
    /// Dropping the driver ends the CLI as `close` does, without the grace: `ChildGroup`'s drop SIGKILLs the group.
    fn drop(&mut self) {
        lock(&self.shared).closed = true;
    }
}
