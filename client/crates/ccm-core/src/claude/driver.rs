//! `ClaudeDriver`, the process shell around the `Translator`: the CLI runs in a `ChildGroup`; a writer thread owns its
//! stdin (a large prompt never blocks the caller, and nothing is written under a lock), a reader thread feeds stdout
//! to the translator and writes its replies back before the sink hears the line's events, and the exit is reported
//! once stdout has drained (bounded by `timing::PIPE_DRAIN`).

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::process::{ChildStdin, Command, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatEvent, HostExit, RunState};

use super::probe::probe;
use super::retitle::regenerate_title;
use super::translator::Translator;
use super::usage::usage;
use super::{ENV, title, wire};
use crate::driver::{
    ChatDriver, DriverError, DriverFactory, DriverInput, DriverSpec, ProbeDone, Sink, TitleDone, UsageDone, UsageFailure, answer_on_thread,
};
use crate::hosts::{Clock, wall_clock};
use crate::process::{ChildGroup, STDERR_TAIL, Spawned, each_line, keep_tail};
use crate::timing;
use crate::util::{lock, thread};

/// One `claude -p` host for one session; dropping it ends the CLI's group as `close` does.
pub struct ClaudeDriver {
    group: ChildGroup,
    lines: Sender<String>,
    translator: Arc<Mutex<Translator>>,
    closed: Arc<AtomicBool>,
}

/// What the reader threads and the exit share.
#[derive(Clone)]
struct Shared {
    translator: Arc<Mutex<Translator>>,
    sink: Sink,
    closed: Arc<AtomicBool>,
    /// Set once `Exit` is out (or the start failed): no event may follow it.
    reported: Arc<Mutex<bool>>,
    tail: Arc<Mutex<VecDeque<String>>>,
    /// What the translator stamps events with (a retry's deadline, the activity's step).
    clock: Clock,
}

impl ClaudeDriver {
    /// Spawns `spec`'s CLI and writes the init burst; every later event, `Exit` last, goes to `sink`.
    pub fn start(spec: DriverSpec, sink: Sink) -> Result<ClaudeDriver, DriverError> {
        ClaudeDriver::start_on(spec, sink, wall_clock())
    }

    /// `start`, its events stamped by `clock` (the backend's, so a retry's deadline and the UI's clock agree).
    pub fn start_on(spec: DriverSpec, sink: Sink, clock: Clock) -> Result<ClaudeDriver, DriverError> {
        let session = spec.session.as_str();
        if session.starts_with('-') {
            return Err(DriverError::Spawn(format!("session id {session:?} would read as a flag")));
        }
        let command = command(&spec, wire::args(session, spec.resume, spec.model.as_deref(), spec.effort.as_deref(), spec.ultracode));

        let mut translator = Translator::new(&spec.session, spec.mode.clone());
        if spec.model.as_deref().is_some_and(wire::safe_model) {
            translator = translator.with_model_flag();
        }
        if spec.permissions.auto_approve {
            translator = translator.skips_protected_prompts();
        }
        if let Some(hint) = spec.title.as_ref().filter(|_| !title::titles_opted_out(&spec)) {
            translator = translator.titles_session(hint.first_prompt.clone());
        }
        let shared = Shared {
            translator: Arc::new(Mutex::new(translator)),
            sink,
            closed: Arc::new(AtomicBool::new(false)),
            reported: Arc::new(Mutex::new(false)),
            tail: Arc::new(Mutex::new(VecDeque::with_capacity(STDERR_TAIL))),
            clock,
        };
        let (out_done, out_ended) = mpsc::channel::<()>();
        let (err_done, err_ended) = mpsc::channel::<()>();
        let on_exit = {
            let shared = shared.clone();
            move |status| report_exit(&shared, status, &out_ended, &err_ended)
        };
        let Spawned { group, stdin, stdout, stderr } =
            ChildGroup::spawn(command, on_exit).map_err(|e| DriverError::Spawn(format!("{}: {e}", spec.program.display())))?;
        let (lines, queue) = mpsc::channel::<String>();
        let threads = thread("ccm-claude-stdin", move || write_lines(stdin, queue))
            .and_then(|()| {
                let tail = Arc::clone(&shared.tail);
                thread("ccm-claude-stderr", move || {
                    keep_tail(stderr, &tail);
                    drop(err_done);
                })
            })
            .and_then(|()| {
                let (shared, replies) = (shared.clone(), lines.clone());
                thread("ccm-claude-stdout", move || read_lines(stdout, &shared, &replies, out_done))
            });
        if let Err(e) = threads {
            *lock(&shared.reported) = true;
            group.terminate();
            return Err(DriverError::Spawn(format!("could not start the CLI's threads: {e}")));
        }
        for line in lock(&shared.translator).start() {
            lines.send(line).ok();
        }
        Ok(ClaudeDriver { group, lines, translator: shared.translator, closed: shared.closed })
    }
}

/// `spec`'s program with `args` after its own, in its folder and environment, beside `ENV`.
pub(super) fn command(spec: &DriverSpec, args: Vec<String>) -> Command {
    let mut command = spec.command_with_defaults(ENV);
    command.args(args);
    command
}

impl ChatDriver for ClaudeDriver {
    fn provider(&self) -> Provider {
        Provider::Claude
    }

    fn input(&self, input: DriverInput) -> Result<(), DriverError> {
        if self.group.status().is_some() {
            return Err(DriverError::Gone);
        }
        // Written under the translator's lock, as the reader writes its replies: a prompt held until Claude is ready
        // is never overtaken by one sent after it.
        let mut translator = lock(&self.translator);
        for line in translator.input(input)? {
            self.lines.send(line).map_err(|_| DriverError::Gone)?;
        }
        drop(translator);
        Ok(())
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.group.terminate();
    }

    fn pgid(&self) -> Option<i32> {
        self.group.status().is_none().then(|| self.group.pgid())
    }
}

impl Drop for ClaudeDriver {
    /// The owner let go of the host: its `Exit` reads as closed, and the group's own drop kills it.
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
    }
}

/// Starts Claude hosts; any other provider is refused.
#[derive(Clone, Copy, Debug, Default)]
pub struct ClaudeDriverFactory;

impl DriverFactory for ClaudeDriverFactory {
    fn start(&self, provider: Provider, spec: DriverSpec, sink: Sink) -> Result<Box<dyn ChatDriver>, DriverError> {
        match provider {
            Provider::Claude => Ok(Box::new(ClaudeDriver::start(spec, sink)?)),
            other => Err(DriverError::Unsupported(format!("a {} session (this factory starts Claude)", other.as_str()))),
        }
    }

    fn probe(&self, provider: Provider, spec: DriverSpec, done: ProbeDone) {
        match provider {
            Provider::Claude => {
                answer_on_thread("ccm-claude-probe", move || probe(&spec, timing::INFO_PROBE), done, |why| Err(DriverError::Spawn(why)));
            }
            other => done(Err(DriverError::Unsupported(format!("asking {} (this factory asks Claude)", other.as_str())))),
        }
    }

    fn regenerate_title(&self, spec: DriverSpec, description: String, done: TitleDone) {
        let ask = move || regenerate_title(&spec, &description, timing::TITLE_REGENERATE);
        answer_on_thread("ccm-claude-title", ask, done, |why| Err(ccm_domain::backend::TitleFailure::Failed(why)));
    }

    fn usage(&self, provider: Provider, spec: DriverSpec, done: UsageDone) {
        match provider {
            Provider::Claude => {
                answer_on_thread("ccm-claude-usage", move || usage(&spec, timing::USAGE), done, |why| Err(UsageFailure::Failed(why)))
            }
            other => done(Err(UsageFailure::Failed(format!("asking {} (this factory asks Claude)", other.as_str())))),
        }
    }
}

/// Runs on `ChildGroup`'s waiter once the CLI is reaped: waits for stdout (then stderr) to drain, so every line the
/// CLI wrote is reported first, settles the blocks whose lines Claude wrote, then sends `Exit`.
fn report_exit(shared: &Shared, status: ExitStatus, out_ended: &Receiver<()>, err_ended: &Receiver<()>) {
    let deadline = Instant::now() + timing::PIPE_DRAIN;
    out_ended.recv_timeout(timing::PIPE_DRAIN).ok();
    err_ended.recv_timeout(deadline.saturating_duration_since(Instant::now())).ok();
    let (settled, at_start, during_turn) = {
        let mut t = lock(&shared.translator);
        (t.finish(), !t.live(), t.run() != RunState::Idle)
    };
    let stderr_tail = lock(&shared.tail).iter().cloned().collect();
    let exit = HostExit {
        code: status.code(),
        stderr_tail,
        closed: shared.closed.load(Ordering::SeqCst),
        at_start,
        during_turn,
        spawn_failed: false,
    };
    let mut reported = lock(&shared.reported);
    if !std::mem::replace(&mut *reported, true) {
        settled.into_iter().for_each(|e| (shared.sink)(e));
        (shared.sink)(ChatEvent::Exit { exit });
    }
}

fn write_lines(mut stdin: ChildStdin, queue: Receiver<String>) {
    for line in queue {
        if stdin.write_all(format!("{line}\n").as_bytes()).and_then(|()| stdin.flush()).is_err() {
            return;
        }
    }
}

/// Each stdout line: its replies go to the writer first, then its events to the sink (never after `Exit`).
fn read_lines(stdout: impl Read, shared: &Shared, replies: &Sender<String>, _done: Sender<()>) {
    each_line(stdout, |line| {
        let mut translator = lock(&shared.translator);
        let fed = translator.feed(line, (shared.clock)());
        for reply in fed.replies {
            replies.send(reply).ok();
        }
        drop(translator);
        let reported = lock(&shared.reported);
        if !*reported {
            fed.events.into_iter().for_each(|e| (shared.sink)(e));
        }
    });
}
