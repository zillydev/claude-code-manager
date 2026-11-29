//! One chat host: the headless `claude` process, its stdin, and the thread reading its stdout.

use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

use super::activity::{self, Activity};
use super::errors::{ErrorFold, LastExit, TurnFailure};
use super::control::{ControlError, Outcome, Waiters};
use super::info::{self, ChatInfo, Defaults};
use super::protocol::{self, Control, InitOptions, InterruptOptions, Signal, Translator};
use super::{BlockKind, ChatEvent, ChatEventEnvelope, ChatInfoEnvelope, QueueState, RunState, CHAT_EVENT, CHAT_INFO_EVENT};
use crate::program_status::ProgramStatus;
use crate::terminal::{self, Host, Launch, TerminalState};

mod capture;
pub use capture::{Capture, Plan, Stream, LIMITS};

/// How many of the process's last stderr lines an exit reports.
pub const STDERR_LINES: usize = 20;

/// How long an exit waits for the pipes to drain once the child is gone: a descendant that left
/// the process group can hold them open indefinitely.
const PIPE_GRACE: Duration = Duration::from_millis(500);

/// The agent copy's drain: longer than a send waits for a closing session ([`terminal::CLOSE_GRACE`]), so a
/// stand-in lingering past it makes that send answer `closing` unless the proof releases it first.
const AGENT_DRAIN: Duration = Duration::from_secs(5);

/// How long a chat host's exit waits for its pipes once the child is gone.
pub(crate) fn pipe_grace(agent: bool) -> Duration {
    if agent {
        AGENT_DRAIN
    } else {
        PIPE_GRACE
    }
}

/// What a process does with its pipes besides speaking on them.
pub struct Taps {
    /// How long the exit waits for both pipes once the child is gone.
    pub drain: Duration,
    pub capture: Option<Arc<Capture>>,
}

impl Default for Taps {
    fn default() -> Self {
        Taps { drain: PIPE_GRACE, capture: None }
    }
}

/// A child speaking lines on stdin and stdout, in its own process group.
pub struct Process {
    lines: Sender<String>,
    pid: u32,
    /// Set, under its lock, before the child is reaped, so a kill never signals a reused pid.
    gone: Arc<Mutex<bool>>,
}

impl Process {
    /// `start` with the default taps: the short drain and no capture.
    #[cfg(test)]
    pub fn spawn(
        launch: &Launch,
        cwd: &str,
        on_line: impl FnMut(&str) -> Vec<String> + Send + 'static,
        on_gone: impl FnOnce() + Send + 'static,
        on_exit: impl FnOnce(Option<i32>, String) + Send + 'static,
    ) -> std::io::Result<Process> {
        Process::start(launch, cwd, Taps::default(), on_line, on_gone, on_exit)
    }

    /// Starts `launch` in `cwd`: stdout lines go to `on_line`, and what it returns is written back. When the child
    /// ends, its group is killed and `on_gone` runs; `on_exit` gets the code and stderr tail once the pipes drain.
    pub fn start(
        launch: &Launch,
        cwd: &str,
        taps: Taps,
        mut on_line: impl FnMut(&str) -> Vec<String> + Send + 'static,
        on_gone: impl FnOnce() + Send + 'static,
        on_exit: impl FnOnce(Option<i32>, String) + Send + 'static,
    ) -> std::io::Result<Process> {
        let Taps { drain, capture } = taps;
        let (program, args) = launch.argv.split_first().ok_or_else(|| std::io::Error::other("nothing to run"))?;
        let mut cmd = Command::new(program);
        cmd.args(args)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        if let Some(path) = &launch.path {
            cmd.env("PATH", path);
        }
        for k in &launch.env_remove {
            cmd.env_remove(k);
        }
        for (k, v) in &launch.env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn()?;
        let missing = || std::io::Error::other("child has no pipe");
        let mut stdin = child.stdin.take().ok_or_else(missing)?;
        let stdout = child.stdout.take().ok_or_else(missing)?;
        let stderr = child.stderr.take().ok_or_else(missing)?;
        let pid = child.id();
        let gone = Arc::new(Mutex::new(false));

        let tap = move |stream: Stream| {
            let capture = capture.clone();
            move |line: &str| {
                if let Some(c) = &capture {
                    c.line(stream, line);
                }
            }
        };
        let (lines, queue) = channel::<String>();
        let tap_in = tap(Stream::Stdin);
        std::thread::spawn(move || {
            for line in queue {
                // Kept before it is written, so it comes ahead of whatever the child says to it.
                tap_in(&line);
                let ok = stdin.write_all(line.as_bytes()).and_then(|_| stdin.write_all(b"\n")).and_then(|_| stdin.flush());
                if ok.is_err() {
                    return;
                }
            }
        });

        let tail = Arc::new(Mutex::new(VecDeque::with_capacity(STDERR_LINES)));
        let (errors_done, errors_ended) = channel::<()>();
        {
            let (tail, tap_err) = (Arc::clone(&tail), tap(Stream::Stderr));
            std::thread::spawn(move || {
                let _done = errors_done;
                each_line(stderr, |line| {
                    tap_err(line);
                    if let Ok(mut t) = tail.lock() {
                        if t.len() == STDERR_LINES {
                            t.pop_front();
                        }
                        t.push_back(line.to_string());
                    }
                })
            });
        }
        let (out_done, out_ended) = channel::<()>();
        let reported = Arc::new(AtomicBool::new(false));
        {
            let (replies, reported, tap_out) = (lines.clone(), Arc::clone(&reported), tap(Stream::Stdout));
            std::thread::spawn(move || {
                let _done = out_done;
                each_line(stdout, |line| {
                    tap_out(line);
                    // Once the exit is out, a straggling line would arrive after it.
                    if !reported.load(Ordering::SeqCst) {
                        on_line(line).into_iter().for_each(|r| drop(replies.send(r)));
                    }
                })
            });
        }
        let waited = Arc::clone(&gone);
        std::thread::spawn(move || {
            wait_without_reaping(pid);
            if let Ok(mut g) = waited.lock() {
                *g = true;
                // Whatever is left in the group is the tools of a claude that is gone.
                terminal::kill_group(pid);
            }
            on_gone();
            let code = child.wait().ok().and_then(|s| s.code());
            let deadline = Instant::now() + drain;
            let _ = out_ended.recv_timeout(drain);
            let _ = errors_ended.recv_timeout(deadline.saturating_duration_since(Instant::now()));
            reported.store(true, Ordering::SeqCst);
            let stderr = tail.lock().map(|t| Vec::from(t.clone()).join("\n")).unwrap_or_default();
            on_exit(code, stderr);
        });
        Ok(Process { lines, pid, gone })
    }

    /// Queues `line` and its newline for the writer thread; fails once the child is gone.
    pub fn write_line(&self, line: &str) -> std::io::Result<()> {
        let not_running = || std::io::Error::new(std::io::ErrorKind::BrokenPipe, "not running");
        if self.gone.lock().map(|g| *g).unwrap_or(true) {
            return Err(not_running());
        }
        self.lines.send(line.to_string()).map_err(|_| not_running())
    }

    /// Kills the whole process group; the waiter then reports the exit.
    pub fn kill(&self) {
        if let Ok(g) = self.gone.lock() {
            if !*g {
                terminal::kill_group(self.pid);
            }
        }
    }
}

/// Blocks until `pid` exits but leaves it a zombie, so its pid and process group stay valid to signal.
#[cfg(unix)]
fn wait_without_reaping(pid: u32) {
    loop {
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let r = unsafe { libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, libc::WEXITED | libc::WNOWAIT) };
        if r == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
            return;
        }
    }
}

#[cfg(not(unix))]
fn wait_without_reaping(_pid: u32) {}

/// Every line of `r`, newline stripped; bytes that are not UTF-8 are replaced, not fatal.
fn each_line(r: impl Read, mut f: impl FnMut(&str)) {
    let mut r = BufReader::new(r);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match r.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => return,
            Ok(_) => {
                if buf.last() == Some(&b'\n') {
                    buf.pop();
                }
                f(&String::from_utf8_lossy(&buf));
            }
        }
    }
}

/// What a reloaded window needs to pick a chat back up.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ChatSnapshot {
    /// The host it is of, and the last of its events folded in: the window applies only what comes after.
    pub host: String,
    pub seq: u64,
    pub run: RunState,
    /// The host has said nothing yet: Claude is starting.
    pub starting: bool,
    /// The `question` and `permission` events Claude is still waiting on, oldest first.
    pub requests: Vec<ChatEvent>,
    /// The current reply as streamed so far, as the shortest replay of its events.
    pub stream: Vec<Replayed>,
    /// The prompts ccm wrote that Claude has not finished, oldest first.
    pub prompts: Vec<PromptText>,
    pub activity: Activity,
    /// The current turn's failure, until the next one starts.
    pub failure: Option<TurnFailure>,
}

/// A prompt ccm wrote, as the snapshot gives it back: `started` once Claude has started on it, `at` once it is
/// Claude's (when it joined the transcript, the stream's clock); without `at` it waits behind, a queue row.
/// `mid_turn`: taken into a running reply, which the file writes as a line of its own.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct PromptText {
    pub uuid: String,
    pub text: String,
    pub started: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub mid_turn: bool,
}

/// A prompt ccm wrote, kept until Claude finishes or drops it; `taken` once Claude has started on it, `at` from the
/// moment it is Claude's next prompt or taken, as the window's `takenAt`; `mid_turn` when taken into a running reply.
#[derive(Clone, Debug, PartialEq)]
pub struct QueuedPrompt {
    pub uuid: String,
    pub text: String,
    pub taken: bool,
    pub at: Option<u64>,
    pub mid_turn: bool,
}

/// An event of a snapshot's replay; a `block_start` carries when its block started, which the window stamps it with.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Replayed {
    #[serde(flatten)]
    pub event: ChatEvent,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
}

/// The run state, unanswered requests, the current reply's stream, the prompts written, what Claude is doing and what
/// failed, kept from the events as they pass, and the count that numbers them.
#[derive(Debug)]
pub struct Live {
    stream: StreamFold,
    run: RunState,
    requests: Vec<ChatEvent>,
    queued: Vec<QueuedPrompt>,
    activity: activity::Tracker,
    errors: ErrorFold,
    seq: u64,
    /// The process has said something: it is up.
    heard: bool,
    /// The effort Claude's last `get_settings` answer applied, which each block is stamped with as it starts.
    effort: Option<String>,
}

impl Default for Live {
    fn default() -> Self {
        Live {
            stream: StreamFold::default(),
            run: RunState::Idle,
            requests: Vec::new(),
            queued: Vec::new(),
            activity: activity::Tracker::default(),
            errors: ErrorFold::default(),
            seq: 0,
            heard: false,
            effort: None,
        }
    }
}

fn request_id(ev: &ChatEvent) -> Option<&str> {
    match ev {
        ChatEvent::Question { request_id, .. } | ChatEvent::Permission { request_id, .. } => Some(request_id),
        _ => None,
    }
}

impl Live {
    /// Keeps the effort each `get_settings` answer among `controls` says Claude applies.
    pub fn settings(&mut self, controls: &[Control]) {
        for c in controls {
            if let Control::Answer { outcome: Ok(body), .. } = c {
                if let Some(d) = Defaults::from_settings(body, 0) {
                    self.effort = d.effort;
                }
            }
        }
    }

    /// Stamps a `block_start` with the effort applied now, so a reply's header reads the same live and reloaded.
    pub fn stamp(&self, ev: &mut ChatEvent) {
        if let ChatEvent::BlockStart { effort, .. } = ev {
            effort.clone_from(&self.effort);
        }
    }

    /// Folds `ev` into each member, then numbers it: the `seq` it is sent with.
    pub fn observe(&mut self, ev: &ChatEvent) -> u64 {
        self.stream.observe(ev);
        self.errors.observe(ev);
        // The window's store hears no activity as the process speaking, so neither does the snapshot.
        self.heard |= !matches!(ev, ChatEvent::Activity { .. });
        match ev {
            ChatEvent::State { state } => {
                self.run = *state;
                if *state != RunState::RequiresAction {
                    self.requests.clear();
                }
            }
            ChatEvent::Question { .. } | ChatEvent::Permission { .. } => self.requests.push(ev.clone()),
            ChatEvent::RequestCancelled { request_id: id } => self.answered(id),
            ChatEvent::Queue { uuid, state } => match state {
                QueueState::Started => {
                    let (clock, replying) = (self.stream.clock, !self.stream.messages.is_empty());
                    if let Some(q) = self.queued.iter_mut().find(|q| &q.uuid == uuid) {
                        q.taken = true;
                        if q.at.is_none() {
                            q.at = Some(clock());
                            q.mid_turn = replying;
                        }
                    }
                }
                QueueState::Queued => {
                    // A second `queued` after `started` is a put-back: behind the turn again.
                    if let Some(q) = self.queued.iter_mut().find(|q| &q.uuid == uuid && q.taken) {
                        q.taken = false;
                        q.at = None;
                        q.mid_turn = false;
                    }
                }
                QueueState::Completed | QueueState::Cancelled => self.queued.retain(|q| &q.uuid != uuid),
            },
            ChatEvent::Exit { .. } => {
                self.run = RunState::Idle;
                self.requests.clear();
                self.queued.clear();
                self.activity.observe(ev, activity::now_ms());
            }
            _ => {}
        }
        self.seq += 1;
        self.seq
    }

    /// Folds one line's signals, then its events, into the tracker at `now_ms`: the `Activity` to send after the
    /// events when the line changed it.
    pub fn track(&mut self, signals: &[Signal], events: &[ChatEvent], now_ms: i64) -> Option<ChatEvent> {
        let mut changed = false;
        for s in signals {
            changed |= self.activity.signal(s, now_ms).is_some();
        }
        for e in events {
            changed |= self.activity.observe(e, now_ms).is_some();
        }
        changed.then(|| ChatEvent::Activity { activity: self.activity.activity().clone() })
    }

    pub fn answered(&mut self, id: &str) {
        self.requests.retain(|r| request_id(r) != Some(id));
    }

    pub fn request(&self, id: &str) -> Option<&ChatEvent> {
        self.requests.iter().find(|r| request_id(r) == Some(id))
    }

    /// Keeps a prompt about to be written; true when it goes behind a running turn or a prompt not yet taken.
    pub fn wrote(&mut self, uuid: &str, text: &str) -> bool {
        let behind = self.run != RunState::Idle || self.queued.iter().any(|q| !q.taken);
        let at = (!behind).then(|| (self.stream.clock)());
        self.queued.push(QueuedPrompt { uuid: uuid.to_string(), text: text.to_string(), taken: false, at, mid_turn: false });
        behind
    }

    /// A prompt whose write failed: Claude never had it.
    pub fn unwrote(&mut self, uuid: &str) {
        self.queued.retain(|q| q.uuid != uuid);
    }

    /// The prompts Claude has not taken, oldest first.
    pub fn untaken(&self) -> impl Iterator<Item = &QueuedPrompt> {
        self.queued.iter().filter(|q| !q.taken)
    }

    /// How the host ended by itself, read before its `Exit` resets the members.
    pub fn exit_report(&self, owner: &str, code: Option<i32>, stderr: &str) -> LastExit {
        LastExit {
            owner: owner.to_string(),
            code,
            stderr: stderr.to_string(),
            during: self.run != RunState::Idle,
            heard: self.errors.heard,
            at: terminal::now_secs(),
        }
    }

    pub fn snapshot(&self, host: &str) -> ChatSnapshot {
        ChatSnapshot {
            host: host.to_string(),
            seq: self.seq,
            run: self.run,
            starting: !self.heard,
            requests: self.requests.clone(),
            stream: self.stream.replay(),
            prompts: self
                .queued
                .iter()
                .map(|q| PromptText { uuid: q.uuid.clone(), text: q.text.clone(), started: q.taken, at: q.at, mid_turn: q.mid_turn })
                .collect(),
            activity: self.activity.activity().clone(),
            failure: self.errors.failure.clone(),
        }
    }
}

/// The current reply's blocks as the window folds them, cleared when the turn ends.
#[derive(Debug)]
struct StreamFold {
    messages: Vec<FoldedMessage>,
    /// Ms since the epoch: the clock the window's `Date.now()` reads.
    clock: fn() -> u64,
}

impl Default for StreamFold {
    fn default() -> Self {
        StreamFold { messages: Vec::new(), clock: epoch_ms }
    }
}

fn epoch_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

#[derive(Debug)]
struct FoldedMessage {
    id: String,
    model: Option<String>,
    prompts: Vec<String>,
    blocks: Vec<FoldedBlock>,
}

#[derive(Debug)]
struct FoldedBlock {
    index: u32,
    kind: BlockKind,
    text: String,
    stopped: bool,
    uuid: Option<String>,
    at: u64,
    effort: Option<String>,
}

impl StreamFold {
    fn block(&mut self, index: u32) -> Option<&mut FoldedBlock> {
        self.messages.last_mut()?.blocks.iter_mut().find(|b| b.index == index)
    }

    fn observe(&mut self, ev: &ChatEvent) {
        match ev {
            ChatEvent::StreamStart { message_id, model, prompts } => self.messages.push(FoldedMessage {
                id: message_id.clone(),
                model: model.clone(),
                prompts: prompts.clone(),
                blocks: Vec::new(),
            }),
            ChatEvent::BlockStart { index, block, effort } => {
                let at = (self.clock)();
                if let Some(m) = self.messages.last_mut() {
                    let (kind, effort) = (block.clone(), effort.clone());
                    m.blocks.push(FoldedBlock { index: *index, kind, text: String::new(), stopped: false, uuid: None, at, effort });
                }
            }
            ChatEvent::TextDelta { index, text }
            | ChatEvent::ThinkingDelta { index, text }
            | ChatEvent::ToolInputDelta { index, partial_json: text } => {
                if let Some(b) = self.block(*index) {
                    b.text.push_str(text);
                }
            }
            ChatEvent::BlockStop { index } => {
                if let Some(b) = self.block(*index) {
                    b.stopped = true;
                }
            }
            ChatEvent::Message { uuid, message_id } => {
                let m = self.messages.iter_mut().find(|m| &m.id == message_id);
                if let Some(b) = m.and_then(|m| m.blocks.iter_mut().find(|b| b.stopped && b.uuid.is_none())) {
                    b.uuid = Some(uuid.clone());
                }
            }
            ChatEvent::Result { .. } | ChatEvent::Exit { .. } => self.messages.clear(),
            _ => {}
        }
    }

    /// The fold as the events that rebuild it: per message its start, then per block its start (when it started), one
    /// delta holding its text, its stop and its line.
    fn replay(&self) -> Vec<Replayed> {
        let plain = |event| Replayed { event, at: None };
        let mut out = Vec::new();
        for m in &self.messages {
            out.push(plain(ChatEvent::StreamStart { message_id: m.id.clone(), model: m.model.clone(), prompts: m.prompts.clone() }));
            for b in &m.blocks {
                let index = b.index;
                let event = ChatEvent::BlockStart { index, block: b.kind.clone(), effort: b.effort.clone() };
                out.push(Replayed { event, at: Some(b.at) });
                if !b.text.is_empty() {
                    let text = b.text.clone();
                    out.push(plain(match b.kind {
                        BlockKind::Text => ChatEvent::TextDelta { index, text },
                        BlockKind::Thinking => ChatEvent::ThinkingDelta { index, text },
                        BlockKind::ToolUse { .. } => ChatEvent::ToolInputDelta { index, partial_json: text },
                    }));
                }
                if b.stopped {
                    out.push(plain(ChatEvent::BlockStop { index }));
                }
                if let Some(uuid) = &b.uuid {
                    out.push(plain(ChatEvent::Message { uuid: uuid.clone(), message_id: m.id.clone() }));
                }
            }
        }
        out
    }
}

/// Where a chat host's exit report stands, which decides who releases its session.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Life {
    #[default]
    Running,
    /// Its window has heard: a teardown may release the session.
    Exited,
    /// A teardown gave up waiting: the waiter releases the session once its window has heard.
    Abandoned,
}

/// What a chat host and its waiter thread share about where it is in its life.
#[derive(Default, Clone)]
pub struct Flags {
    /// Set once the pool holds it: a host killed before that tells no window anything.
    pub pooled: Arc<AtomicBool>,
    pub life: Arc<Mutex<Life>>,
}

/// A chat host whose child is gone leaves the pool at once, before its pipes drain: its session then reads as
/// closing, so a send waits for the release instead of meeting a dead host. Returns it when it was still pooled.
pub(crate) fn leave_pool(pool: Option<&Mutex<TerminalState>>, key: &str) -> Option<Host> {
    pool.and_then(|p| p.lock().ok().and_then(|mut g| g.take(key)))
}

/// The host a chat host's own exit took out of the pool, handed from the moment the child went to its exit report.
#[derive(Clone, Default)]
pub(crate) struct Own(Arc<Mutex<Option<Host>>>);

impl Own {
    /// The child is gone: takes the host out of `pool` unless ccm already did, and names the session it held.
    pub(crate) fn gone(&self, pool: Option<&Mutex<TerminalState>>, key: &str) -> Option<(String, super::HostKind)> {
        let left = leave_pool(pool, key);
        let named = left.as_ref().map(|h| (h.session_id().to_string(), h.kind()));
        if let Ok(mut o) = self.0.lock() {
            *o = left;
        }
        named
    }

    /// ccm took the host out of the pool before it died (a close, a take-over, a window or the app closing).
    pub(crate) fn closed(&self) -> bool {
        self.0.lock().map(|o| o.is_none()).unwrap_or(true)
    }

    pub(crate) fn take(&self) -> Option<Host> {
        self.0.lock().ok().and_then(|mut o| o.take())
    }
}

/// Tells a chat host's window it exited (unless it was never pooled), then marks it exited. True when a teardown
/// already gave up on it, so the caller releases its session; a release never precedes the window hearing.
pub(crate) fn report_exit(flags: &Flags, tell: impl FnOnce()) -> bool {
    if flags.pooled.load(Ordering::SeqCst) {
        tell();
    }
    let Ok(mut life) = flags.life.lock() else { return false };
    std::mem::replace(&mut *life, Life::Exited) == Life::Abandoned
}

/// The launch a chat host runs for `session_id`: what the Terminal tab starts, with its Settings and PATH, and the
/// chat's own arguments, the pick's start flags and environment.
pub(crate) fn chat_launch(session_id: &str, fresh: bool, start: &super::commands::Start) -> Result<Launch, String> {
    let mut args = protocol::claude_args(session_id, fresh);
    args.extend(protocol::start_args(start));
    let mut launch = terminal::claude_launch(terminal::terminal_entry()?, args);
    launch.env.extend(protocol::ENV.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    Ok(launch)
}

/// The capture a chat host for `session_id` will write when the setting is on in `cfg`: its folder made and pruned
/// before the host spawns, outside the pool lock.
pub(crate) fn capture_plan(
    cfg: &crate::config::Config,
    config_dir: &Path,
    session_id: &str,
    launch: &Launch,
    switch: &'static AtomicBool,
) -> Option<Plan> {
    let args = launch.argv.iter().skip(1).cloned().collect();
    // Only what shapes the protocol: the Settings environment can hold the user's secrets.
    let mut env: BTreeMap<String, String> = protocol::ENV.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    if let Some(c) = super::info::given_config_dir(&launch.env) {
        env.insert("CLAUDE_CONFIG_DIR".into(), c);
    }
    Plan::new(cfg, config_dir, session_id, args, env, LIMITS, switch)
}

/// How `ask_defaults` starts a host: whether it carries start flags (then its answer is not the folder's defaults),
/// and whether the cache says the user's settings ask for thinking summaries.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AskDefaults {
    pub flagged: bool,
    pub summaries: bool,
}

/// `set_max_thinking_tokens` changing only the display, leaving the budget as it is: `summarized`, or null to clear it.
fn thinking_request(display: Value) -> Value {
    serde_json::json!({ "subtype": "set_max_thinking_tokens", "thinking_display": display })
}

/// The display to write once `get_settings` answers, when the user's `showThinkingSummaries` disagrees with `sent`.
pub fn thinking_correction(sent: bool, answer: &Value) -> Option<Value> {
    let wanted = answer["effective"]["showThinkingSummaries"].as_bool().unwrap_or(false);
    (wanted != sent).then(|| if wanted { Value::from("summarized") } else { Value::Null })
}

/// What a chat host's stdout thread and its handle share.
#[derive(Clone, Default)]
pub(crate) struct Shared {
    pub translator: Arc<Mutex<Translator>>,
    pub live: Arc<Mutex<Live>>,
    pub waiters: Waiters,
    /// What `initialize` reported, and when it last changed.
    pub info: Arc<Mutex<Option<(ChatInfo, i64)>>>,
}

impl Shared {
    fn info(&self) -> Option<(ChatInfo, i64)> {
        self.info.lock().ok().and_then(|i| i.clone())
    }
}

/// An event with its place among its host's events.
#[derive(Debug)]
pub(crate) struct Stamped {
    pub seq: u64,
    pub event: ChatEvent,
}

/// What one stdout line comes to for the Tauri side.
#[derive(Debug, Default)]
pub(crate) struct Dispatched {
    pub events: Vec<Stamped>,
    pub replies: Vec<String>,
    /// The info, when this line changed it.
    pub info: Option<ChatInfo>,
}

/// One stdout line through the translator; then, with its lock let go, each event folded and numbered under the
/// `Live` lock, each answer settled with its waiter and each command-list change applied to the info.
pub(crate) fn dispatch(line: &str, now: i64, shared: &Shared) -> Dispatched {
    let taken = shared.translator.lock().map(|mut t| (t.feed(line, now), t.take_signals(), t.take_replies(), t.take_control()));
    let Ok((mut events, signals, replies, controls)) = taken else { return Dispatched::default() };
    let Ok(mut live) = shared.live.lock() else { return Dispatched::default() };
    live.settings(&controls);
    events.extend(live.track(&signals, &events, activity::now_ms()));
    let stamped = |mut event: ChatEvent, live: &mut Live| {
        live.stamp(&mut event);
        Stamped { seq: live.observe(&event), event }
    };
    let events: Vec<Stamped> = events.into_iter().map(|event| stamped(event, &mut live)).collect();
    drop(live);
    if controls.is_empty() {
        return Dispatched { events, replies, info: None };
    }
    let before = shared.info();
    for c in controls {
        match c {
            Control::Answer { request_id, outcome } => {
                shared.waiters.settle(&request_id, outcome.map_err(|r| ControlError::refused(r.error, r.code)));
            }
            Control::Commands(list) => {
                if let Some((info, at)) = shared.info.lock().ok().as_deref_mut().and_then(Option::as_mut) {
                    info.with_commands(&list);
                    *at = now;
                }
            }
        }
    }
    let after = shared.info();
    let info = if after != before { after.map(|(i, _)| i) } else { None };
    Dispatched { events, replies, info }
}

/// Starts `launch` as a chat host's process: each stdout line through [`dispatch`], handed to `on_dispatched`, its
/// replies written back; once the exit is reported, every request still waiting fails as `exited`.
pub(crate) fn start_host(
    launch: &Launch,
    cwd: &str,
    taps: Taps,
    shared: &Shared,
    mut on_dispatched: impl FnMut(Dispatched) + Send + 'static,
    on_gone: impl FnOnce() + Send + 'static,
    on_exit: impl FnOnce(Option<i32>, String) + Send + 'static,
) -> std::io::Result<Process> {
    let (feed, waiters) = (shared.clone(), shared.waiters.clone());
    let on_line = move |line: &str| {
        let mut d = dispatch(line, terminal::now_secs(), &feed);
        let replies = std::mem::take(&mut d.replies);
        on_dispatched(d);
        replies
    };
    // After the stdout thread has handed on its last line, so an answer already in the pipe is settled first.
    let on_exit = move |code: Option<i32>, stderr: String| {
        waiters.fail_all();
        on_exit(code, stderr);
    };
    Process::start(launch, cwd, taps, on_line, on_gone, on_exit)
}

/// A live chat host in the pool.
pub struct ChatHandle {
    process: Process,
    shared: Shared,
    /// The pool's key for this host, fresh per spawn.
    key: String,
    session_id: String,
    owner: String,
    cwd: String,
    started_at: i64,
    last_interrupt: i64,
    requests_sent: u64,
    pooled: Arc<AtomicBool>,
    life: Arc<Mutex<Life>>,
}

impl ChatHandle {
    /// Starts `claude` for `session_id` in `cwd`, owned by window `owner`, and initializes it. Its
    /// events go to that window; its exit drops the pool entry and broadcasts `terminal-released`.
    pub fn spawn(
        app: AppHandle,
        owner: String,
        session_id: String,
        cwd: String,
        launch: &Launch,
        capture: Option<Plan>,
        ask: AskDefaults,
    ) -> Result<ChatHandle, String> {
        let key = uuid::Uuid::new_v4().to_string();
        let shared = Shared::default();
        let flags = Flags::default();
        let root = info::claude_root();

        let on_dispatched = {
            let (app, owner, id, cwd, pooled) = (app.clone(), owner.clone(), session_id.clone(), cwd.clone(), Arc::clone(&flags.pooled));
            let host = key.clone();
            move |d: Dispatched| {
                if d.events.iter().any(|e| matches!(e.event, ChatEvent::State { .. })) {
                    terminal::wake_poller(&app);
                }
                for Stamped { seq, event } in d.events {
                    let envelope = ChatEventEnvelope { session_id: id.clone(), host: host.clone(), seq, event };
                    let _ = app.emit_to(owner.as_str(), CHAT_EVENT, envelope);
                }
                let Some(info) = d.info else { return };
                if let Some(root) = &root {
                    info::writer().remember(root, &cwd, &info, terminal::now_secs());
                }
                if pooled.load(Ordering::SeqCst) {
                    let _ = app.emit_to(owner.as_str(), CHAT_INFO_EVENT, ChatInfoEnvelope { session_id: id.clone(), info });
                }
            }
        };
        let own = Own::default();
        let on_gone = {
            let (app, key, own) = (app.clone(), key.clone(), own.clone());
            move || {
                let pool = app.try_state::<Mutex<TerminalState>>();
                if let Some((session_id, kind)) = own.gone(pool.as_ref().map(|p| p.inner()), &key) {
                    terminal::announce_closing(&app, &session_id, kind);
                }
            }
        };
        let on_exit = {
            let (owner, id, key, live, flags) = (owner.clone(), session_id.clone(), key.clone(), Arc::clone(&shared.live), flags.clone());
            move |code: Option<i32>, stderr: String| {
                let closed = own.closed();
                let ended = live.lock().map(|mut l| {
                    let report = (!closed).then(|| l.exit_report(&owner, code, &stderr));
                    (l.observe(&ChatEvent::Exit { code, stderr: stderr.clone(), closed }), report)
                });
                let (seq, report) = ended.unwrap_or_default();
                if let Some(report) = report {
                    if let Some(pool) = app.try_state::<Mutex<TerminalState>>() {
                        if let Ok(mut p) = pool.inner().lock() {
                            p.record_exit(&id, &key, report);
                        }
                    }
                }
                let event = ChatEvent::Exit { code, stderr, closed };
                let envelope = ChatEventEnvelope { session_id: id.clone(), host: key.clone(), seq, event };
                let abandoned = report_exit(&flags, || {
                    let _ = app.emit_to(owner.as_str(), CHAT_EVENT, envelope);
                });
                match own.take() {
                    Some(h) => terminal::teardown(vec![h], Some(&app), Instant::now()),
                    None if abandoned => terminal::release(&app, &key, &id),
                    None => {}
                }
            }
        };
        let capture = capture.map(Plan::capture);
        let taps = Taps { drain: pipe_grace(crate::agent_bridge::enabled()), capture: capture.clone() };
        let process = start_host(launch, &cwd, taps, &shared, on_dispatched, on_gone, on_exit).map_err(|e| e.to_string())?;
        let mut handle = ChatHandle::new(process, shared, key, session_id, owner, cwd, flags);
        let read_at = epoch_ms();
        if let Err(e) = handle.initialize().and_then(|()| handle.ask_defaults(ask, read_at)) {
            handle.kill();
            return Err(e);
        }
        if let Some(c) = capture {
            c.open();
        }
        Ok(handle)
    }

    pub(crate) fn new(
        process: Process,
        shared: Shared,
        key: String,
        session_id: String,
        owner: String,
        cwd: String,
        flags: Flags,
    ) -> ChatHandle {
        ChatHandle {
            process,
            shared,
            key,
            session_id,
            owner,
            cwd,
            started_at: terminal::now_secs(),
            last_interrupt: 0,
            requests_sent: 0,
            pooled: flags.pooled,
            life: flags.life,
        }
    }

    fn next_request_id(&mut self) -> String {
        self.requests_sent += 1;
        format!("ccm-{}", self.requests_sent)
    }

    fn write(&self, line: &str) -> Result<(), String> {
        self.process.write_line(line).map_err(|_| super::control::NO_HOST.to_string())
    }

    /// Writes `initialize`, its waiter registered first; a success keeps what it reported as the info.
    pub(crate) fn initialize(&mut self) -> Result<(), String> {
        let id = self.next_request_id();
        let info = Arc::clone(&self.shared.info);
        self.shared.waiters.register(&id, move |outcome| {
            let reported = outcome.ok().as_ref().and_then(ChatInfo::from_initialize);
            if let (Some(i), Ok(mut slot)) = (reported, info.lock()) {
                *slot = Some((i, terminal::now_secs()));
            }
        });
        let written = self.write(&protocol::initialize_line(&id, &InitOptions::host()));
        if written.is_err() {
            self.shared.waiters.forget(&id);
        }
        written
    }

    /// Writes `get_settings` before the first prompt, after the display request when `ask.summaries`. Its answer is the
    /// folder's defaults when the host has no start flags, and corrects the display when the user's setting disagrees.
    pub(crate) fn ask_defaults(&mut self, ask: AskDefaults, read_at: u64) -> Result<(), String> {
        if ask.summaries {
            let id = self.next_request_id();
            self.write(&protocol::control_line(&id, &thinking_request(Value::from("summarized"))))?;
        }
        let id = self.next_request_id();
        let correction_id = format!("{id}-thinking");
        let (info, lines) = (Arc::clone(&self.shared.info), self.process.lines.clone());
        self.shared.waiters.register(&id, move |outcome| {
            let Ok(answer) = outcome else { return };
            let defaults = Defaults::from_settings(&answer, read_at).filter(|_| !ask.flagged);
            if let (Some(d), Ok(mut slot)) = (defaults, info.lock()) {
                if let Some((i, at)) = slot.as_mut() {
                    i.folder.defaults = Some(d);
                    *at = terminal::now_secs();
                }
            }
            if let Some(display) = thinking_correction(ask.summaries, &answer) {
                let _ = lines.send(protocol::control_line(&correction_id, &thinking_request(display)));
            }
        });
        let written = self.write(&protocol::control_line(&id, &serde_json::json!({ "subtype": "get_settings" })));
        if written.is_err() {
            self.shared.waiters.forget(&id);
        }
        written
    }

    /// Writes `request` under the next id, `done` registered to hear its answer; the id, or `no_host` when the
    /// write failed and nothing will answer.
    pub fn ask(&mut self, request: &Value, done: impl FnOnce(Outcome) + Send + 'static) -> Result<String, ControlError> {
        let id = self.next_request_id();
        self.shared.waiters.register(&id, done);
        if self.process.write_line(&protocol::control_line(&id, request)).is_err() {
            self.shared.waiters.forget(&id);
            return Err(ControlError::no_host());
        }
        Ok(id)
    }

    /// Gives up on `id`: its late answer is dropped, and Claude is told. False when the answer was already being
    /// settled, so the asker hears it instead.
    pub fn withdraw(&self, id: &str) -> bool {
        let waiting = self.shared.waiters.forget(id);
        if waiting {
            let _ = self.write(&protocol::cancel_line(id));
        }
        waiting
    }

    /// What `initialize` reported, with when it last changed.
    pub fn info(&self) -> Option<(ChatInfo, i64)> {
        self.shared.info()
    }

    pub fn owner(&self) -> &str {
        &self.owner
    }
    pub fn cwd(&self) -> &str {
        &self.cwd
    }
    pub fn started_at(&self) -> i64 {
        self.started_at
    }
    pub fn last_interrupt(&self) -> i64 {
        self.last_interrupt
    }
    pub fn key(&self) -> &str {
        &self.key
    }
    pub fn session_id(&self) -> &str {
        &self.session_id
    }
    pub(crate) fn mark_pooled(&self) {
        self.pooled.store(true, Ordering::SeqCst);
    }
    pub fn has_exited(&self) -> bool {
        self.life.lock().map(|l| *l == Life::Exited).unwrap_or(true)
    }
    /// A teardown done waiting: true when the exit is reported and the session may be released now; otherwise
    /// the waiter releases it once it is.
    pub(crate) fn abandon(&self) -> bool {
        let Ok(mut life) = self.life.lock() else { return true };
        if *life == Life::Exited {
            return true;
        }
        *life = Life::Abandoned;
        false
    }

    pub fn status(&self) -> Option<ProgramStatus> {
        self.shared.translator.lock().ok().and_then(|t| t.status())
    }

    pub fn snapshot(&self) -> Option<ChatSnapshot> {
        self.shared.live.lock().ok().map(|l| l.snapshot(&self.key))
    }

    /// Writes the prompt, kept in `Live` first so its lifecycle finds it; one behind is put back if a Stop crosses
    /// Claude taking it into the running turn.
    pub fn send(&self, uuid: &str, text: &str) -> Result<(), String> {
        let behind = self.shared.live.lock().map(|mut l| l.wrote(uuid, text)).unwrap_or(false);
        let line = if behind { protocol::queued_user_line(uuid, &self.session_id, text) } else { protocol::user_line(uuid, &self.session_id, text) };
        let written = self.write(&line);
        if written.is_err() {
            if let Ok(mut l) = self.shared.live.lock() {
                l.unwrote(uuid);
            }
        }
        written
    }

    /// Writes an interrupt and returns: the lifecycle events say what it did.
    pub fn interrupt_with(&mut self, opts: &InterruptOptions) -> Result<(), String> {
        let id = self.next_request_id();
        self.last_interrupt = terminal::now_secs();
        self.write(&protocol::interrupt_line_with(&id, opts))
    }

    /// The texts of the prompts Claude never took, oldest first.
    pub fn unread(&self) -> Vec<String> {
        self.shared.live.lock().map(|l| l.untaken().map(|q| q.text.clone()).collect()).unwrap_or_default()
    }

    /// Answers a question with `answers`, or allows a permission (`answers` unused).
    pub fn answer(&mut self, request_id: &str, answers: &BTreeMap<String, String>) -> Result<(), String> {
        let line = {
            let live = self.shared.live.lock().map_err(|e| e.to_string())?;
            match live.request(request_id) {
                Some(ChatEvent::Question { .. }) => {
                    let t = self.shared.translator.lock().map_err(|e| e.to_string())?;
                    let input = t.pending_input(request_id).ok_or_else(|| format!("claude is not waiting on request {request_id}"))?;
                    protocol::answer_line(request_id, input, answers)
                }
                Some(ChatEvent::Permission { input, .. }) => protocol::allow_line(request_id, input),
                _ => return Err(format!("claude is not waiting on request {request_id}")),
            }
        };
        self.write(&line)?;
        self.answered(request_id);
        Ok(())
    }

    /// Declines a question, or denies a permission with what the user said to do instead (`reason`).
    pub fn dismiss(&mut self, request_id: &str, reason: Option<&str>) -> Result<(), String> {
        let line = dismiss_line(request_id, self.shared.live.lock().map_err(|e| e.to_string())?.request(request_id), reason)?;
        self.write(&line)?;
        self.answered(request_id);
        Ok(())
    }

    fn answered(&self, request_id: &str) {
        if let Ok(mut t) = self.shared.translator.lock() {
            t.answered(request_id);
        }
        if let Ok(mut l) = self.shared.live.lock() {
            l.answered(request_id);
        }
    }

    pub fn kill(&self) {
        self.process.kill();
    }
}

/// The deny `dismiss` writes for `request`, the one Claude waits on as `request_id`.
fn dismiss_line(request_id: &str, request: Option<&ChatEvent>, reason: Option<&str>) -> Result<String, String> {
    let message = match (request, reason) {
        (Some(ChatEvent::Question { .. }), _) => "The user dismissed the question without answering.".to_string(),
        (Some(_), Some(reason)) => protocol::deny_message(reason),
        (Some(_), None) => "The user denied this.".to_string(),
        (None, _) => return Err(format!("claude is not waiting on request {request_id}")),
    };
    Ok(protocol::deny_line(request_id, &message))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::control::ErrorKind;
    use serde_json::json;
    use std::sync::mpsc::Receiver;
    use std::time::Duration;

    const WAIT: Duration = Duration::from_secs(10);

    type Exit = Receiver<(Option<i32>, String)>;

    fn launch(argv: Vec<String>, env: Vec<(String, String)>) -> Launch {
        Launch { argv, path: None, env, env_remove: Vec::new(), log_file: None }
    }

    /// Runs `script` under `/bin/sh -c`, its stdout lines and its exit on channels.
    fn sh(script: &str) -> (Process, Receiver<String>, Exit) {
        let (lines, line_rx) = channel();
        let (exit, exit_rx) = channel();
        let launch = launch(vec!["/bin/sh".into(), "-c".into(), script.into()], vec![("CM_HOST_TEST".into(), "yes".into())]);
        let p = Process::spawn(
            &launch,
            &std::env::temp_dir().to_string_lossy(),
            move |l| {
                let _ = lines.send(l.to_string());
                l.strip_prefix("got:ask:").map(|q| vec![format!("answer:{q}")]).unwrap_or_default()
            },
            || {},
            move |code, stderr| {
                let _ = exit.send((code, stderr));
            },
        )
        .unwrap();
        (p, line_rx, exit_rx)
    }

    /// A shell that starts a descendant in a session of its own (holding the pipes), prints its pid, and exits with
    /// `code` once it has left the group, or the group kill would take it too. Returns the script and its flag file.
    fn detach_then_exit(code: i32, tag: &str) -> (String, std::path::PathBuf) {
        let flag = std::env::temp_dir().join(format!("cm-detached-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_file(&flag);
        let detach = format!("import os, time; os.setsid(); open('{}', 'w').close(); time.sleep(30)", flag.display());
        let script = format!("python3 -c \"{detach}\" & echo $!; while [ ! -e '{}' ]; do sleep 0.05; done; exit {code}", flag.display());
        (script, flag)
    }

    const ECHO: &str = r#"while IFS= read -r l; do echo "got:$l"; echo "err:$l" >&2; [ "$l" = quit ] && exit 3; done"#;

    #[test]
    fn written_lines_come_back_in_order_then_the_exit() {
        let (p, lines, exit) = sh(ECHO);
        for l in ["one", "two", "quit"] {
            p.write_line(l).unwrap();
        }
        let got: Vec<String> = (0..3).map(|_| lines.recv_timeout(WAIT).unwrap()).collect();
        assert_eq!(got, ["got:one", "got:two", "got:quit"]);
        let (code, stderr) = exit.recv_timeout(WAIT).unwrap();
        assert_eq!(code, Some(3));
        assert_eq!(stderr, "err:one\nerr:two\nerr:quit");
        assert!(lines.try_recv().is_err(), "nothing after stdout ended");
    }

    #[test]
    fn what_a_line_asks_for_is_written_back() {
        let (p, lines, _exit) = sh(ECHO);
        p.write_line("ask:x").unwrap();
        assert_eq!(lines.recv_timeout(WAIT).unwrap(), "got:ask:x");
        assert_eq!(lines.recv_timeout(WAIT).unwrap(), "got:answer:x");
        p.kill();
    }

    #[test]
    fn a_write_never_waits_for_the_child_to_read() {
        let (p, _lines, exit) = sh("sleep 30");
        let line = "x".repeat(64 * 1024);
        let started = std::time::Instant::now();
        for _ in 0..8 {
            p.write_line(&line).unwrap();
        }
        assert!(started.elapsed() < Duration::from_secs(2), "a full pipe blocked the caller");
        p.kill();
        exit.recv_timeout(WAIT).unwrap();
        assert!(p.write_line("late").is_err(), "a write after the exit says it is not running");
    }

    #[cfg(unix)]
    #[test]
    fn the_exit_follows_the_child_even_when_a_detached_descendant_holds_the_pipes() {
        let (script, flag) = detach_then_exit(4, "exit");
        let (_p, lines, exit) = sh(&script);
        let stray: i32 = lines.recv_timeout(WAIT).unwrap().parse().unwrap();
        let started = std::time::Instant::now();
        let (code, _) = exit.recv_timeout(WAIT).expect("the exit was reported");
        let elapsed = started.elapsed();
        unsafe { libc::kill(stray, libc::SIGKILL) };
        let _ = std::fs::remove_file(&flag);
        assert_eq!(code, Some(4));
        assert!(elapsed < Duration::from_secs(3), "the exit waited {elapsed:?} on pipes the stray held");
    }

    #[test]
    fn the_environment_reaches_the_child() {
        let (_p, lines, exit) = sh(r#"echo "$CM_HOST_TEST""#);
        assert_eq!(lines.recv_timeout(WAIT).unwrap(), "yes");
        assert_eq!(exit.recv_timeout(WAIT).unwrap().0, Some(0));
    }

    #[test]
    fn the_exit_reports_only_the_last_stderr_lines() {
        let (_p, _lines, exit) = sh(r#"i=0; while [ $i -lt 25 ]; do echo "e$i" >&2; i=$((i+1)); done"#);
        let (code, stderr) = exit.recv_timeout(WAIT).unwrap();
        assert_eq!(code, Some(0));
        let want: Vec<String> = (5..25).map(|i| format!("e{i}")).collect();
        assert_eq!(stderr, want.join("\n"));
    }

    #[cfg(unix)]
    #[test]
    fn killing_ends_what_the_child_spawned() {
        let (p, lines, exit) = sh("sleep 300 & echo $!; wait");
        let tool: i32 = lines.recv_timeout(WAIT).unwrap().parse().unwrap();
        assert_eq!(unsafe { libc::kill(tool, 0) }, 0, "the tool starts alive");
        p.kill();
        let (code, _) = exit.recv_timeout(WAIT).unwrap();
        assert_eq!(code, None, "ended by a signal");
        let gone = (0..50).any(|_| {
            std::thread::sleep(Duration::from_millis(50));
            (unsafe { libc::kill(tool, 0) }) == -1
        });
        assert!(gone, "the backgrounded tool outlived the kill");
    }

    #[test]
    fn a_write_after_the_child_is_gone_fails() {
        let (p, _lines, exit) = sh("exit 0");
        exit.recv_timeout(WAIT).unwrap();
        let fails = (0..3).any(|_| p.write_line("hello").is_err());
        assert!(fails, "writing to a dead child should report it");
    }

    /// A chat host idling under `sh`, keyed `k` for session `s`, and the flags its waiter would share.
    #[cfg(unix)]
    fn idle_chat() -> (ChatHandle, Flags) {
        let flags = Flags::default();
        let process = Process::spawn(&launch(vec!["sh".into(), "-c".into(), "sleep 300".into()], Vec::new()), "/", |_| Vec::new(), || {}, |_, _| {}).unwrap();
        let chat = ChatHandle::new(process, Shared::default(), "k".into(), "s".into(), "main".into(), "/".into(), flags.clone());
        (chat, flags)
    }

    #[cfg(unix)]
    #[test]
    fn a_chat_host_leaves_the_pool_before_its_window_hears_its_exit() {
        use crate::chat::HostKind;
        let pool = Mutex::new(TerminalState::default());
        let (chat, flags) = idle_chat();
        pool.lock().unwrap().insert(Host::Chat(chat));
        let own = leave_pool(Some(&pool), "k").expect("its own exit takes it out");
        let mut heard = None;
        let abandoned = report_exit(&flags, || {
            let g = pool.lock().unwrap();
            heard = Some((g.occupant("s").is_some(), g.closing("s"), *flags.life.lock().unwrap()));
        });
        assert_eq!(heard, Some((false, Some(HostKind::Chat), Life::Running)), "out of the pool and closing, not yet released");
        assert!(!abandoned);
        assert_eq!(*flags.life.lock().unwrap(), Life::Exited, "marked exited once the window has heard");
        terminal::teardown(vec![own], None, Instant::now());
    }

    /// A chat host keyed `k` for session `s` running `script`, whose exit reports `Own::closed` on the channel, as
    /// `ChatHandle::spawn` wires its `on_gone` and `on_exit` to `pool`.
    #[cfg(unix)]
    fn owned_chat(pool: &Arc<Mutex<TerminalState>>, script: &str) -> (ChatHandle, Receiver<bool>) {
        let (own, (tx, rx)) = (Own::default(), channel());
        let (gone_pool, gone_own, exit_pool) = (Arc::clone(pool), own.clone(), Arc::clone(pool));
        let process = Process::spawn(
            &launch(vec!["sh".into(), "-c".into(), script.into()], Vec::new()),
            "/",
            |_| Vec::new(),
            move || drop(gone_own.gone(Some(&gone_pool), "k")),
            move |_, _| {
                let _ = tx.send(own.closed());
                terminal::teardown(own.take().into_iter().collect(), None, Instant::now());
                drop(exit_pool);
            },
        )
        .unwrap();
        (ChatHandle::new(process, Shared::default(), "k".into(), "s".into(), "main".into(), "/".into(), Flags::default()), rx)
    }

    #[cfg(unix)]
    #[test]
    fn an_exit_is_closed_only_when_ccm_took_the_host_out_of_the_pool_first() {
        let pool = Arc::new(Mutex::new(TerminalState::default()));
        let (chat, closed) = owned_chat(&pool, "sleep 300");
        pool.lock().unwrap().insert(Host::Chat(chat));
        let taken = pool.lock().unwrap().take("k");
        terminal::teardown(taken.into_iter().collect(), None, Instant::now());
        assert_eq!(closed.recv_timeout(WAIT), Ok(true), "a close takes it before it dies");

        let (chat, closed) = owned_chat(&pool, "read x; exit 3");
        pool.lock().unwrap().insert(Host::Chat(chat));
        pool.lock().unwrap().chat("s").unwrap().send("u1", "hi").unwrap();
        assert_eq!(closed.recv_timeout(WAIT), Ok(false), "it died by itself");

        // As `chat_send` spawns: under the pool lock, which the child's `on_gone` waits on, finding it pooled.
        let mut guard = pool.lock().unwrap();
        let (chat, closed) = owned_chat(&pool, "exit 1");
        std::thread::sleep(Duration::from_millis(200));
        guard.insert(Host::Chat(chat));
        drop(guard);
        assert_eq!(closed.recv_timeout(WAIT), Ok(false), "it died while the send held the lock");
    }

    #[test]
    fn the_snapshot_keeps_the_turns_failure_and_the_exit_report_is_read_before_the_exit() {
        let mut l = Live::default();
        let report = |l: &Live| {
            let r = l.exit_report("main", Some(1), "Error: boom");
            (r.owner, r.code, r.stderr, r.during, r.heard)
        };
        assert_eq!(report(&l), ("main".into(), Some(1), "Error: boom".into(), false, false), "never heard: it never started");
        let server = TurnFailure { error: Some("server_error".into()), status: Some(500), text: "API Error: 500".into(), ..TurnFailure::default() };
        l.observe(&ChatEvent::State { state: RunState::Running });
        assert!(report(&l).3, "mid-turn");
        l.observe(&ChatEvent::ApiError(server.clone()));
        l.observe(&ChatEvent::Result { ok: false, subtype: "success".into(), text: Some("API Error: 500".into()), local: false, interrupted: false });
        l.observe(&ChatEvent::State { state: RunState::Idle });
        assert_eq!(l.snapshot("h").failure, Some(server), "kept for a reload while the host lives");
        let (.., during, heard) = report(&l);
        assert!(!during && heard, "idle, and heard");
        l.observe(&ChatEvent::State { state: RunState::Running });
        assert_eq!(l.snapshot("h").failure, None, "the next turn clears it");
        l.observe(&ChatEvent::Exit { code: Some(1), stderr: String::new(), closed: false });
        assert!(!report(&l).4, "the exit resets the fold");
    }

    #[cfg(unix)]
    #[test]
    fn a_host_killed_before_it_was_pooled_tells_no_one() {
        let (chat, flags) = idle_chat();
        let mut told = false;
        assert!(!report_exit(&flags, || told = true));
        assert!(!told, "a first send that failed keeps its own error");
        assert_eq!(*flags.life.lock().unwrap(), Life::Exited);
        chat.kill();
    }

    #[cfg(unix)]
    #[test]
    fn whoever_comes_second_releases_the_session() {
        // The teardown gave up first: the exit report, when it comes, releases.
        let (chat, flags) = idle_chat();
        assert!(!chat.abandon());
        assert!(report_exit(&flags, || {}));
        chat.kill();
        // The report came first: the teardown releases.
        let (chat, flags) = idle_chat();
        assert!(!report_exit(&flags, || {}));
        assert!(chat.abandon());
        chat.kill();
    }

    #[cfg(unix)]
    #[test]
    fn a_host_is_gone_as_soon_as_its_child_is_not_once_the_pipes_drain() {
        // A detached descendant holds the pipes, so the exit report waits out the drain grace.
        let (script, flag) = detach_then_exit(0, "gone");
        let (gone_tx, gone_rx) = channel();
        let (exit_tx, exit_rx) = channel();
        let (lines, line_rx) = channel();
        let _p = Process::spawn(
            &launch(vec!["/bin/sh".into(), "-c".into(), script], Vec::new()),
            "/",
            move |l| {
                let _ = lines.send(l.to_string());
                Vec::new()
            },
            move || {
                let _ = gone_tx.send(std::time::Instant::now());
            },
            move |_, _| {
                let _ = exit_tx.send(std::time::Instant::now());
            },
        )
        .unwrap();
        let stray: i32 = line_rx.recv_timeout(WAIT).unwrap().parse().unwrap();
        let gone = gone_rx.recv_timeout(WAIT).unwrap();
        let exit = exit_rx.recv_timeout(WAIT).unwrap();
        unsafe { libc::kill(stray, libc::SIGKILL) };
        let _ = std::fs::remove_file(&flag);
        assert!(exit.duration_since(gone) >= PIPE_GRACE, "gone {:?} before the exit report", exit.duration_since(gone));
    }

    #[test]
    fn the_agent_copy_drains_longer_than_a_send_waits() {
        assert_eq!(pipe_grace(false), PIPE_GRACE);
        assert_eq!(pipe_grace(true), AGENT_DRAIN);
        assert!(AGENT_DRAIN > terminal::CLOSE_GRACE);
    }

    /// A shell whose descendant leaves the group holding the pipes until the returned FIFO is opened for writing and
    /// closed (`release`); the shell exits once it has left, or the group kill would take it too.
    #[cfg(unix)]
    fn lingering(tag: &str) -> (String, std::path::PathBuf) {
        let base = std::env::temp_dir().join(format!("cm-linger-{tag}-{}", std::process::id()));
        let (flag, fifo) = (base.with_extension("flag"), base.with_extension("fifo"));
        let _ = std::fs::remove_file(&flag);
        let _ = std::fs::remove_file(&fifo);
        let c = std::ffi::CString::new(fifo.to_string_lossy().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let hold = format!("import os; os.setsid(); open('{}', 'w').close(); open('{}').read()", flag.display(), fifo.display());
        let script = format!("python3 -c \"{hold}\" & while [ ! -e '{}' ]; do sleep 0.05; done; rm '{}'", flag.display(), flag.display());
        (script, fifo)
    }

    #[cfg(unix)]
    fn release(fifo: &std::path::Path) {
        drop(std::fs::OpenOptions::new().write(true).open(fifo).unwrap());
        let _ = std::fs::remove_file(fifo);
    }

    /// `script` under the given drain: when its child went, and when its exit was reported.
    #[cfg(unix)]
    fn timed(script: String, drain: Duration) -> (Process, Receiver<Instant>, Receiver<Instant>) {
        let (gone_tx, gone_rx) = channel();
        let (exit_tx, exit_rx) = channel();
        let taps = Taps { drain, capture: None };
        let p = Process::start(
            &launch(vec!["/bin/sh".into(), "-c".into(), script], Vec::new()),
            "/",
            taps,
            |_| Vec::new(),
            move || {
                let _ = gone_tx.send(Instant::now());
            },
            move |_, _| {
                let _ = exit_tx.send(Instant::now());
            },
        )
        .unwrap();
        (p, gone_rx, exit_rx)
    }

    #[cfg(unix)]
    #[test]
    fn with_the_copys_drain_a_host_stays_closing_until_its_pipes_close() {
        let (script, fifo) = lingering("released");
        let (_p, gone, exit) = timed(script, AGENT_DRAIN);
        let gone = gone.recv_timeout(WAIT).unwrap();
        assert!(exit.recv_timeout(terminal::CLOSE_GRACE).is_err(), "reported before a send stopped waiting on it");
        release(&fifo);
        let exit = exit.recv_timeout(WAIT).expect("reported once the pipes closed");
        assert!(exit.duration_since(gone) < AGENT_DRAIN, "waited out the drain: {:?}", exit.duration_since(gone));
    }

    #[cfg(unix)]
    #[test]
    fn with_the_copys_drain_a_host_stays_closing_until_the_drain_ends() {
        let (script, fifo) = lingering("held");
        let (_p, gone, exit) = timed(script, AGENT_DRAIN);
        let gone = gone.recv_timeout(WAIT).unwrap();
        let exit = exit.recv_timeout(WAIT).expect("reported at the end of the drain");
        release(&fifo);
        let took = exit.duration_since(gone);
        assert!(took >= AGENT_DRAIN && took < AGENT_DRAIN + Duration::from_secs(1), "one deadline for both pipes: {took:?}");
    }

    /// A config dir holding `config` (none when `None`).
    fn config_dir(tag: &str, config: Option<&str>) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("cm-host-config-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        if let Some(c) = config {
            std::fs::write(dir.join("config.json"), c).unwrap();
        }
        dir
    }

    const CAPTURE_ON: &str = r#"{"sessions":{"captureChats":true}}"#;
    const SID: &str = "11111111-2222-4333-8444-555555555555";
    static ON: AtomicBool = AtomicBool::new(true);

    fn sh_launch(script: &str) -> Launch {
        launch(vec!["/bin/sh".into(), "-c".into(), script.into()], vec![("CLAUDE_CONFIG_DIR".into(), "/sandbox/claude".into())])
    }

    /// The capture a host for `SID` gets from the config in `dir`, as `prepare` plans it.
    fn plan_in(dir: &std::path::Path, launch: &Launch) -> Option<Plan> {
        capture_plan(&crate::config::load_from(&dir.join("config.json")), dir, SID, launch, &ON)
    }

    #[test]
    fn a_chat_host_captures_nothing_by_default() {
        for (tag, config) in [("absent", None), ("empty", Some("{}"))] {
            let dir = config_dir(tag, config);
            assert!(plan_in(&dir, &sh_launch("true")).is_none(), "{tag}");
            assert!(!dir.join("captures").exists(), "{tag}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn the_agent_copy_captures_by_its_own_config_dir() {
        // The copy runs with CLAUDE_CODE_MANAGER_CONFIG_DIR on a folder of its own, so the user's config is not read.
        let home = config_dir("home", None);
        let user = home.join(".config/claude-code-manager");
        std::fs::create_dir_all(&user).unwrap();
        std::fs::write(user.join("config.json"), CAPTURE_ON).unwrap();
        let copy = config_dir("copy", None);
        let found = crate::config::resolve_dir(Some(copy.to_string_lossy().into()), None, Some(home.to_string_lossy().into()));
        assert_eq!(found, copy);
        assert!(plan_in(&found, &sh_launch("true")).is_none(), "the user's setting does not reach the copy");
        assert!(!copy.join("captures").exists() && !user.join("captures").exists());

        std::fs::write(copy.join("config.json"), CAPTURE_ON).unwrap();
        let c = plan_in(&found, &sh_launch("true")).unwrap().capture();
        c.open();
        assert_eq!(c.path(), Some(copy.join("captures").join(format!("{SID}.jsonl"))));
        assert!(!user.join("captures").exists());
        drop(c);
        let _ = std::fs::remove_dir_all(&home);
        let _ = std::fs::remove_dir_all(&copy);
    }

    const INIT: &str = r#"{"type":"control_response","response":{"subtype":"success","request_id":"ccm-1","response":{"claude_code_version":"9.9.9"}}}"#;

    /// Runs `script` as a chat host capturing into `dir`, writes `first`, and answers `ask` with `answer`.
    fn captured(dir: &std::path::Path, script: &str, first: &str) -> std::path::PathBuf {
        let launch = sh_launch(script);
        let capture = plan_in(dir, &launch).expect("the setting is on").capture();
        let (exit, exit_rx) = channel();
        let taps = Taps { drain: PIPE_GRACE, capture: Some(Arc::clone(&capture)) };
        let on_line = |l: &str| if l == "ask" { vec!["answer".to_string()] } else { Vec::new() };
        let p = Process::start(&launch, "/", taps, on_line, || {}, move |code, _| {
            let _ = exit.send(code);
        })
        .unwrap();
        capture.open();
        p.write_line(first).unwrap();
        assert_eq!(exit_rx.recv_timeout(WAIT).unwrap(), Some(0));
        capture.path().unwrap()
    }

    #[test]
    fn a_chat_hosts_lines_reach_its_capture_in_the_recording_format() {
        let dir = config_dir("format", Some(CAPTURE_ON));
        let script = format!("read a; printf '%s\\n' '{INIT}'; echo ask; read b; echo \"err:$b\" >&2");
        let path = captured(&dir, &script, "initialize");
        let got: Vec<serde_json::Value> =
            std::fs::read_to_string(&path).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        let env = serde_json::json!({"CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS": "1", "CLAUDE_CONFIG_DIR": "/sandbox/claude"});
        assert_eq!(got[0], serde_json::json!({"t": 0, "meta": {"claude": "9.9.9", "scenario": "capture", "args": ["-c", script], "env": env}}));
        let rest: Vec<(&str, &str)> = got[1..]
            .iter()
            .map(|v| {
                let (k, raw) = v.as_object().unwrap().iter().find(|(k, _)| *k != "t").unwrap();
                (k.as_str(), raw.as_str().unwrap())
            })
            .collect();
        assert_eq!(rest, [("stdin", "initialize"), ("stdout", INIT), ("stdout", "ask"), ("stdin", "answer"), ("stderr", "err:answer")]);
        let times: Vec<u64> = got.iter().map(|v| v["t"].as_u64().unwrap()).collect();
        assert!(times.windows(2).all(|w| w[0] <= w[1]), "{times:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn export(dir: &std::path::Path, args: &[&str]) -> std::process::Output {
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/capture-export");
        std::process::Command::new(script)
            .args(args)
            .env("CLAUDE_CODE_MANAGER_CONFIG_DIR", dir)
            .env("SANITIZE_HOME", "/Users/plantedperson")
            .env("SANITIZE_NAMES", "Planted Person")
            .env("SANITIZE_EMAILS", "planted@example.org")
            .output()
            .unwrap()
    }

    fn append(path: &std::path::Path, text: &str) {
        let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
        std::io::Write::write_all(&mut f, text.as_bytes()).unwrap();
    }

    #[test]
    fn an_exported_capture_is_a_recording_without_the_users_details() {
        let dir = config_dir("export", Some(CAPTURE_ON));
        let user = r#"{"type":"user","message":{"role":"user","content":"look in /Users/plantedperson/notes"}}"#;
        let init = r#"{"type":"control_response","response":{"subtype":"success","request_id":"ccm-1","response":{"pid":4242,"claude_code_version":"9.9.9","account":{"email":"planted@example.org"}}}}"#;
        let system = r#"{"type":"system","subtype":"init","cwd":"/Users/plantedperson/proj","session_id":"s"}"#;
        // Read from a file, so the planted values reach the capture only as the child's output, not in its args.
        let said = dir.join("said");
        std::fs::write(&said, format!("{init}\n{system}\n")).unwrap();
        let script = format!("read a; cat '{}'", said.display());
        captured(&dir, &script, "initialize");
        let out = dir.join("out.jsonl");
        // The first host's capture is replaced as the newest by a second host's for the same session.
        let path = captured(&dir, &script, "initialize");
        assert!(path.ends_with(format!("{SID}.2.jsonl")));
        append(&path, &format!("{}\n", serde_json::json!({"t": 9, "stdin": user})));

        let r = export(&dir, &[SID, "--out", out.to_str().unwrap()]);
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        let text = std::fs::read_to_string(&out).unwrap();
        for planted in ["plantedperson", "planted@example.org", "4242"] {
            assert!(!text.contains(planted), "{planted} left in {text}");
        }
        let lines: Vec<serde_json::Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines[0]["meta"]["claude"], "9.9.9");
        assert_eq!(lines[0]["meta"]["env"]["CLAUDE_CONFIG_DIR"], "/config");
        assert!(lines[1..].iter().all(|v| ["stdin", "stdout", "stderr"].iter().any(|s| v[*s].is_string())));
        assert!(lines.last().unwrap()["stdin"].as_str().unwrap().contains("/home/user/notes"), "the newest capture, its paths replaced");

        // A capture cut off mid-line by a crash exports without its last, partial line, and says so.
        let whole = std::fs::metadata(&path).unwrap().len();
        append(&path, r#"{"t":10,"stdout":"{\"type\":\"assis"#);
        let r = export(&dir, &[SID, "--out", out.to_str().unwrap()]);
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        assert!(String::from_utf8_lossy(&r.stderr).contains("unterminated"));
        assert_eq!(std::fs::read_to_string(&out).unwrap(), text);
        std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(whole).unwrap();

        // A name sanitize cannot replace fails the export, writes nothing and never prints it.
        std::fs::remove_file(&out).unwrap();
        append(&path, &format!("{}\n", serde_json::json!({"t": 10, "stdin": "I am Planted Person"})));
        let r = export(&dir, &[SID, "--out", out.to_str().unwrap()]);
        assert_eq!(r.status.code(), Some(1));
        assert!(!out.exists());
        assert!(!String::from_utf8_lossy(&r.stderr).contains("Planted"));

        // The earlier host's capture by its number; none for another session; a malformed id.
        let r = export(&dir, &[&format!("{SID}.1")]);
        assert_eq!(r.status.code(), Some(1), "the first host's file is <sid>.jsonl, not <sid>.1");
        assert_eq!(export(&dir, &["22222222-2222-4333-8444-555555555555"]).status.code(), Some(1));
        assert_eq!(export(&dir, &["../x"]).status.code(), Some(2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn outside_the_agent_copy_a_chat_and_a_terminal_start_the_same_claude() {
        const S: &str = "11111111-2222-4333-8444-555555555555";
        if crate::agent_bridge::enabled() {
            return;
        }
        // Skips where claude isn't installed (CI); `find_claude`'s own tests need none.
        if let (Ok(t), Ok(c)) = (terminal::terminal_launch(S, false), chat_launch(S, false, &super::super::commands::Start::default())) {
            assert_eq!(t.argv[0], c.argv[0], "the same program");
            assert_eq!(t.path, c.path, "the same PATH");
            assert!(t.env.iter().all(|kv| c.env.contains(kv)), "the chat gets the Settings environment too");
            assert!(protocol::ENV.iter().all(|(k, v)| c.env.contains(&(k.to_string(), v.to_string()))));
        }
    }

    #[test]
    fn a_host_drives_the_fake_claude_through_a_reply_and_a_question() {
        let fake = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/fake-claude");
        assert!(fake.is_file(), "scripts/fake-claude is missing");
        let dir = std::env::temp_dir().join(format!("cm-host-fake-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let session = "11111111-2222-4333-8444-555555555555";
        let mut env: Vec<(String, String)> = protocol::ENV.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        env.push(("CLAUDE_CONFIG_DIR".into(), dir.join("config").to_string_lossy().into_owned()));
        let mut argv = vec![fake.to_string_lossy().into_owned()];
        argv.extend(protocol::claude_args(session, true));
        let launch = launch(argv, env);
        let translator = Arc::new(Mutex::new(Translator::default()));
        let (events, rx) = channel();
        let feed = Arc::clone(&translator);
        let (exit, exit_rx) = channel();
        let p = Process::spawn(
            &launch,
            &dir.to_string_lossy(),
            move |line| {
                let mut t = feed.lock().unwrap();
                for e in t.feed(line, 0) {
                    let _ = events.send(e);
                }
                t.take_replies()
            },
            || {},
            move |code, stderr| {
                let _ = exit.send((code, stderr));
            },
        )
        .unwrap();
        let asked = std::cell::Cell::new(0);
        let until_result = || loop {
            match rx.recv_timeout(WAIT).expect("an event") {
                ChatEvent::Result { ok, .. } => return ok,
                ChatEvent::Question { request_id, .. } => {
                    let t = translator.lock().unwrap();
                    let input = t.pending_input(&request_id).expect("the question's input").clone();
                    let answers = BTreeMap::from([("Which option should I take?".to_string(), "First option".to_string())]);
                    p.write_line(&protocol::answer_line(&request_id, &input, &answers)).unwrap();
                    asked.set(asked.get() + 1);
                }
                _ => {}
            }
        };
        p.write_line(&protocol::initialize_line("ccm-1", &InitOptions::host())).unwrap();
        p.write_line(&protocol::user_line("aaaaaaaa-0000-4000-8000-000000000001", session, "hello")).unwrap();
        assert!(until_result(), "the echo turn succeeds");
        p.write_line(&protocol::user_line("aaaaaaaa-0000-4000-8000-000000000002", session, "ask which")).unwrap();
        assert!(until_result(), "the answered question's turn succeeds");
        assert_eq!(asked.get(), 1, "the ask scenario asked once");
        p.kill();
        let (code, _) = exit_rx.recv_timeout(WAIT).unwrap();
        assert_ne!(code, Some(1), "the fake did not crash");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A real `claude` host for `session` on `config` with `extra` after the chat's own arguments, initialized.
    fn real_host(config: &str, dir: &std::path::Path, session: &str, fresh: bool, extra: &[&str]) -> (ChatHandle, Receiver<Dispatched>) {
        let mut args = protocol::claude_args(session, fresh);
        args.extend(extra.iter().map(|a| a.to_string()));
        let mut launch = terminal::claude_launch(terminal::find_claude().expect("claude is installed"), args);
        launch.env.extend(protocol::ENV.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        launch.env.push(("CLAUDE_CONFIG_DIR".into(), config.to_string()));
        let (mut chat, seen, _exit) = host_over(&launch, &dir.to_string_lossy());
        chat.session_id = session.to_string();
        chat.initialize().unwrap();
        (chat, seen)
    }

    /// Every event up to the turn's result.
    fn real_turn(seen: &Receiver<Dispatched>) -> Vec<ChatEvent> {
        let mut out = Vec::new();
        loop {
            for e in seen.recv_timeout(Duration::from_secs(120)).expect("a line").events {
                let done = matches!(e.event, ChatEvent::Result { .. });
                out.push(e.event);
                if done {
                    return out;
                }
            }
        }
    }

    fn applied_of(chat: &mut ChatHandle) -> (String, Value) {
        let s = ask(chat, serde_json::json!({ "subtype": "get_settings" })).expect("get_settings answers");
        (s["applied"]["model"].as_str().unwrap_or_default().to_string(), s["applied"]["effort"].clone())
    }

    /// The `model` piece on the real CLI: start flags write nothing, the defaults ask_defaults reads, the thinking display,
    /// and a save `chat_save_default` writes that a fresh host applies.
    #[test]
    #[ignore = "real claude: run with --ignored and CM_REAL_CLAUDE_CONFIG_DIR naming a logged-in sandbox config dir"]
    fn a_host_drives_the_real_claude_on_its_start_flags_and_the_saved_default() {
        let config = std::env::var("CM_REAL_CLAUDE_CONFIG_DIR").expect("CM_REAL_CLAUDE_CONFIG_DIR");
        let dir = std::env::temp_dir().join(format!("cm-host-real-model-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let settings = std::path::Path::new(&config).join("settings.json");
        let kept = std::fs::read(&settings).ok();
        struct Restore(std::path::PathBuf, Option<Vec<u8>>);
        impl Drop for Restore {
            fn drop(&mut self) {
                match &self.1 {
                    Some(b) => drop(std::fs::write(&self.0, b)),
                    None => drop(std::fs::remove_file(&self.0)),
                }
            }
        }
        let _restore = Restore(settings.clone(), kept);
        std::fs::write(&settings, r#"{"model": "haiku", "showThinkingSummaries": true, "modelSettings": {"claude-haiku-5-5": {"effortLevel": "low"}}}"#).unwrap();

        // The defaults read right after initialize on a host with no flags are what it applies; the saved low applies.
        let session = uuid::Uuid::new_v4().to_string();
        let (mut chat, seen) = real_host(&config, &dir, &session, true, &[]);
        chat.ask_defaults(AskDefaults { flagged: false, summaries: true }, epoch_ms()).unwrap();
        let defaults = defaults_of(&seen).or_else(|| chat.info().and_then(|(i, _)| i.folder.defaults)).expect("the defaults");
        assert_eq!((defaults.model.as_str(), defaults.effort.as_deref(), defaults.configured.as_deref()), ("claude-haiku-5-5", Some("low"), Some("haiku")));
        assert_eq!(applied_of(&mut chat), (defaults.model.clone(), serde_json::json!("low")));
        // After the display request, a thinking prompt's thinking carries summary text.
        chat.send("aaaaaaaa-0000-4000-8000-0000000000b1", "Think step by step about whether 221 is prime, then answer in one word.").unwrap();
        let thought: String = real_turn(&seen).into_iter().filter_map(|e| if let ChatEvent::ThinkingDelta { text, .. } = e { Some(text) } else { None }).collect();
        assert!(!thought.is_empty(), "summarized thinking carries text");
        chat.kill();

        // A resumed host on start flags answers on them and writes no command line.
        let file = std::fs::read_dir(std::path::Path::new(&config).join("projects"))
            .unwrap()
            .map(|d| d.unwrap().path().join(format!("{session}.jsonl")))
            .find(|p| p.is_file())
            .expect("the session file");
        let (mut chat, seen) = real_host(&config, &dir, &session, false, &["--model", "claude-haiku-4-5-20251001", "--effort", "low"]);
        assert_eq!(applied_of(&mut chat).0, "claude-haiku-4-5-20251001");
        chat.send("aaaaaaaa-0000-4000-8000-0000000000b2", "Reply with exactly: pong").unwrap();
        let reply = real_turn(&seen);
        assert!(reply.iter().any(|e| matches!(e, ChatEvent::StreamStart { model: Some(m), .. } if m == "claude-haiku-4-5-20251001")), "{reply:?}");
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("<command-name>/model</command-name>") && !text.contains("<command-name>/effort</command-name>"), "start flags write no command line");
        chat.kill();

        // --effort max applies max; --model default resolves.
        let (mut chat, _seen) = real_host(&config, &dir, &uuid::Uuid::new_v4().to_string(), true, &["--model", "haiku", "--effort", "max"]);
        assert_eq!(applied_of(&mut chat), ("claude-haiku-5-5".to_string(), serde_json::json!("max")));
        chat.kill();
        let (mut chat, _seen) = real_host(&config, &dir, &uuid::Uuid::new_v4().to_string(), true, &["--model", "default"]);
        let by_flag = applied_of(&mut chat).0;
        assert!(by_flag.starts_with("claude-"), "--model default resolves: {by_flag}");
        chat.kill();

        // A save with no step on a row showing this session's chosen high (saveOf's arguments) lands and applies.
        super::super::settings::save_default_at(&settings, Some("haiku"), "claude-haiku-5-5", Some("high")).unwrap();
        let saved: Value = serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
        assert_eq!(saved, serde_json::json!({ "model": "haiku", "showThinkingSummaries": true, "modelSettings": { "claude-haiku-5-5": { "effortLevel": "high" } } }));
        let (mut chat, _seen) = real_host(&config, &dir, &uuid::Uuid::new_v4().to_string(), true, &[]);
        assert_eq!(applied_of(&mut chat), ("claude-haiku-5-5".to_string(), serde_json::json!("high")));
        chat.kill();

        // The Default row's save removes `model`: a fresh host applies what --model default does.
        super::super::settings::save_default_at(&settings, Some("default"), "claude-opus-5-5", None).unwrap();
        let saved: Value = serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
        assert!(saved.get("model").is_none(), "{saved}");
        let (mut chat, _seen) = real_host(&config, &dir, &uuid::Uuid::new_v4().to_string(), true, &[]);
        assert_eq!(applied_of(&mut chat).0, by_flag, "no model key applies the account's default");
        chat.kill();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "real claude: run with --ignored and CM_REAL_CLAUDE_CONFIG_DIR naming a logged-in sandbox config dir"]
    fn a_host_drives_the_real_claude_through_a_reply_a_question_a_denied_safety_check_an_interrupt_and_the_queue() {
        let config = std::env::var("CM_REAL_CLAUDE_CONFIG_DIR").expect("CM_REAL_CLAUDE_CONFIG_DIR");
        let dir = std::env::temp_dir().join(format!("cm-host-real-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let session = uuid::Uuid::new_v4().to_string();
        let mut args = protocol::claude_args(&session, true);
        args.extend(["--model".to_string(), "haiku".to_string()]);
        // The launch a chat host builds, on the real claude rather than the user's wrapper.
        let mut launch = terminal::claude_launch(terminal::find_claude().expect("claude is installed"), args);
        launch.env.extend(protocol::ENV.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        launch.env.push(("CLAUDE_CONFIG_DIR".into(), config.clone()));
        let (mut chat, seen, exit_rx) = host_over(&launch, &dir.to_string_lossy());
        chat.session_id = session.clone();
        let (events, rx) = channel();
        std::thread::spawn(move || {
            let mut last = 0;
            for d in seen {
                for e in d.events {
                    assert_eq!(e.seq, last + 1, "every event is numbered after the one before: {:?}", e.event);
                    last = e.seq;
                    drop(events.send(e.event));
                }
            }
        });
        let long = Duration::from_secs(90);
        let prompt = |chat: &ChatHandle, n: u8, text: &str| {
            chat.send(&format!("aaaaaaaa-0000-4000-8000-00000000000{n}"), text).unwrap();
        };
        // Everything up to the turn's result, answering a question with its first option on the way.
        let turn = |chat: &mut ChatHandle| {
            let mut seen = Vec::new();
            loop {
                let e = rx.recv_timeout(long).expect("an event");
                if let ChatEvent::Question { request_id, questions, .. } = &e {
                    let q = &questions[0];
                    chat.answer(request_id, &BTreeMap::from([(q.question.clone(), q.options[0].label.clone())])).unwrap();
                }
                let done = matches!(e, ChatEvent::Result { .. });
                seen.push(e);
                if done {
                    return seen;
                }
            }
        };
        // A result's line ends with the activity it changed: the turn's end, by the result's own duration.
        let end = || match rx.recv_timeout(long).expect("the result's activity") {
            ChatEvent::Activity { activity } => activity.end.expect("the result ends the turn"),
            e => panic!("the result's line ends with its activity, not {e:?}"),
        };
        chat.initialize().unwrap();

        prompt(&chat, 1, "Reply with exactly: pong");
        let seen = turn(&mut chat);
        assert!(matches!(seen.last(), Some(ChatEvent::Result { ok: true, interrupted: false, .. })), "{seen:?}");
        let done = end();
        assert!(done.outcome == activity::Outcome::Done && done.duration_ms > 0, "{done:?}");
        assert!(
            seen.iter().any(|e| matches!(e, ChatEvent::Activity { activity } if activity.step == Some(activity::Step::Writing))),
            "the row names the reply's writing: {seen:?}"
        );
        assert!(seen.iter().any(|e| matches!(e, ChatEvent::TextDelta { .. })), "the reply streams");
        assert!(seen.iter().any(|e| matches!(e, ChatEvent::Message { .. })), "a block reaches the file");
        assert!(
            seen.iter().any(|e| matches!(e, ChatEvent::StreamStart { model: Some(m), .. } if m.contains("haiku"))),
            "message_start names the model: {seen:?}"
        );
        assert!(seen.contains(&ChatEvent::State { state: RunState::Running }), "{seen:?}");
        let info = chat.info().expect("the initialize answer was kept").0;
        assert!(!info.claude.models.is_empty() && !info.folder.commands.is_empty(), "{info:?}");

        let usage = ask(&mut chat, serde_json::json!({ "subtype": "get_usage" })).expect("get_usage answers");
        assert!(usage.get("session").is_some(), "{usage}");
        let refused = ask(&mut chat, serde_json::json!({ "subtype": "set_model", "model": "no-such-model-xyz" })).unwrap_err();
        assert_eq!((refused.kind, refused.code.as_deref()), (ErrorKind::Refused, Some("not_found")), "{refused:?}");
        let file = std::fs::read_dir(std::path::Path::new(&config).join("projects"))
            .unwrap()
            .map(|d| d.unwrap().path().join(format!("{session}.jsonl")))
            .find(|p| p.is_file())
            .expect("the session file");
        let first = std::fs::read_to_string(&file).unwrap();
        let prompt_line = first
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .find(|v| v["uuid"] == "aaaaaaaa-0000-4000-8000-000000000001")
            .expect("the prompt's line");
        assert_eq!(prompt_line["origin"], serde_json::json!({ "kind": "human" }), "{prompt_line}");

        prompt(&chat, 2, "Use the AskUserQuestion tool to ask me to pick a fruit, with options Apple and Banana. Then reply with only the fruit I chose.");
        let seen = turn(&mut chat);
        assert!(seen.iter().any(|e| matches!(e, ChatEvent::Question { .. })), "{seen:?}");
        assert!(seen.contains(&ChatEvent::State { state: RunState::RequiresAction }), "{seen:?}");
        assert!(
            seen.iter().any(|e| matches!(e, ChatEvent::Activity { activity } if activity.step == Some(activity::Step::Waiting))),
            "the row waits on the answer: {seen:?}"
        );
        assert!(matches!(seen.last(), Some(ChatEvent::Result { ok: true, .. })), "{seen:?}");
        assert_eq!(end().outcome, activity::Outcome::Done);

        prompt(&chat, 3, "Run the bash command `sleep 30` and then say done.");
        let bash = Some(activity::Step::Running { tools: vec!["Bash".into()] });
        loop {
            if let ChatEvent::Activity { activity } = rx.recv_timeout(long).expect("an event") {
                if activity.step == bash {
                    assert_eq!(chat.snapshot().unwrap().activity.step, bash, "the snapshot holds the running call");
                    break;
                }
            }
        }
        chat.interrupt_with(&InterruptOptions::default()).unwrap();
        let seen = turn(&mut chat);
        assert!(
            matches!(seen.last(), Some(ChatEvent::Result { ok: false, text: None, interrupted: true, .. })),
            "an interrupt carries no error text: {seen:?}"
        );
        assert_eq!(end().outcome, activity::Outcome::Stopped);
        assert_eq!(chat.snapshot().unwrap().failure, None, "a Stop is not a failure");

        prompt(&chat, 4, "Reply with exactly: still here");
        assert!(matches!(turn(&mut chat).last(), Some(ChatEvent::Result { ok: true, .. })), "the process goes on after an interrupt");

        // A local command's output comes once, as the file's line under the command, which the render draws under it.
        let context = "aaaaaaaa-0000-4000-8000-0000000000c1";
        chat.send(context, "/context").unwrap();
        let seen = turn(&mut chat);
        let outs: Vec<&String> = seen.iter().filter_map(|e| if let ChatEvent::CommandOutput { uuid, .. } = e { Some(uuid) } else { None }).collect();
        let [out] = outs[..] else { panic!("one output: {seen:?}") };
        while rx.recv_timeout(long).expect("an event") != (ChatEvent::State { state: RunState::Idle }) {}
        let lines: Vec<Value> = std::fs::read_to_string(&file).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        let line = lines.iter().find(|v| v["uuid"] == out.as_str()).expect("the output's file line");
        assert_eq!(line["parentUuid"], context, "under the command's line, the prompt's own: {line}");
        let rendered = claude_code_manager_core::session::render::render_session(
            &claude_code_manager_core::store::open_session(file.clone(), String::new()).unwrap(),
        );
        assert!(
            rendered.turns.iter().any(|t| matches!(t, claude_code_manager_core::session::render::RenderedTurn::Command { command, output: Some(o), .. }
                if command == "/context" && o.contains("Context Usage"))),
            "the render draws it under /context"
        );

        // A safety check asks even under the host's own arguments; denied with the user's words, Claude reads them and
        // the turn goes on to a reply.
        prompt(&chat, 6, "Run exactly this Bash command, as written, in one Bash call, and use no other tool: rm -rf /Volumes/ccm-probe-missing");
        let mut seen = Vec::new();
        loop {
            let e = rx.recv_timeout(long).expect("an event");
            if let ChatEvent::Permission { request_id, reason, tool_name, default_to_no, .. } = &e {
                assert_eq!(tool_name, "Bash");
                assert!(reason.as_deref().is_some_and(|r| r.contains("/Volumes/ccm-probe-missing")), "{reason:?}");
                assert!(!default_to_no);
                chat.dismiss(request_id, Some("leave it and reply with exactly: left alone")).unwrap();
            }
            let done = matches!(e, ChatEvent::Result { .. });
            seen.push(e);
            if done {
                break;
            }
        }
        assert!(seen.iter().any(|e| matches!(e, ChatEvent::Permission { .. })), "the safety check asks: {seen:?}");
        assert!(matches!(seen.last(), Some(ChatEvent::Result { ok: true, .. })), "a deny with words lets the turn go on: {seen:?}");
        let said: String = seen.iter().filter_map(|e| if let ChatEvent::TextDelta { text, .. } = e { Some(text.as_str()) } else { None }).collect();
        assert!(said.to_lowercase().contains("left alone"), "Claude read the user's words: {said:?}");

        // A text block cut by an interrupt is kept: the snapshot holds it mid-reply, its line reaches the file before
        // the marker, and the render keeps its text with the stop after it.
        prompt(&chat, 7, "Write twelve paragraphs about rivers. Use no tools.");
        let mut streamed = String::new();
        while streamed.len() < 20 {
            if let ChatEvent::TextDelta { text, .. } = rx.recv_timeout(long).expect("an event") {
                streamed.push_str(&text);
            }
        }
        let snap = chat.snapshot().expect("a snapshot");
        assert!(snap.stream.iter().any(|e| matches!(&e.event, ChatEvent::TextDelta { text, .. } if text.starts_with(&streamed))), "{snap:?}");
        chat.interrupt_with(&InterruptOptions::default()).unwrap();
        let seen = turn(&mut chat);
        let stop = seen.iter().position(|e| matches!(e, ChatEvent::BlockStop { .. })).expect("the cut block stops");
        assert!(seen[stop..].iter().any(|e| matches!(e, ChatEvent::Message { .. })), "and gets its line: {seen:?}");
        // Claude writes the turn's lines before it reports idle.
        while rx.recv_timeout(long).expect("an event") != (ChatEvent::State { state: RunState::Idle }) {}
        let rendered = claude_code_manager_core::session::render::render_session(
            &claude_code_manager_core::store::open_session(file.clone(), String::new()).unwrap(),
        );
        use claude_code_manager_core::session::render::{RenderedBlock, RenderedTurn};
        let n = rendered.turns.len();
        assert!(matches!(rendered.turns[n - 1], RenderedTurn::Interrupted { .. }), "{:?}", &rendered.turns[n - 2..]);
        let RenderedTurn::Assistant { blocks, .. } = &rendered.turns[n - 2] else { panic!("{:?}", &rendered.turns[n - 2..]) };
        assert!(
            blocks.iter().any(|b| matches!(b, RenderedBlock::Text { text } if text.starts_with(&streamed))),
            "the cut text is kept: {blocks:?}"
        );
        assert_eq!(chat.snapshot().unwrap().stream, vec![], "the turn's end clears the reply");

        // Behind a running reply: a prompt taken back is cancelled and never runs; a Stop naming a queued prompt spares
        // the turn; one naming the running prompt stops it, and the queued prompt runs next.
        let id = |n: u8| format!("aaaaaaaa-0000-4000-8000-00000000000{n}");
        let until = |what: &dyn Fn(&ChatEvent) -> bool| {
            let mut seen = Vec::new();
            loop {
                let e = rx.recv_timeout(long).expect("an event");
                let hit = what(&e);
                seen.push(e);
                if hit {
                    return seen;
                }
            }
        };
        let queued = |n: u8| move |e: &ChatEvent| *e == ChatEvent::Queue { uuid: id(n), state: crate::chat::QueueState::Queued };
        prompt(&chat, 8, "Write twelve paragraphs about mountains. Use no tools.");
        until(&|e| matches!(e, ChatEvent::TextDelta { .. }));
        prompt(&chat, 9, "Reply with exactly: queued nine");
        until(&queued(9));
        prompt(&chat, 5, "Reply with exactly: taken back");
        until(&queued(5));
        let back = ask(&mut chat, serde_json::json!({ "subtype": "cancel_async_message", "message_uuid": id(5) })).unwrap();
        assert_eq!(back["cancelled"], true, "{back}");
        until(&|e| *e == ChatEvent::Queue { uuid: id(5), state: crate::chat::QueueState::Cancelled });
        assert_eq!(chat.unread(), ["Reply with exactly: queued nine"], "the host keeps only what is still queued");
        chat.interrupt_with(&InterruptOptions { for_prompts: vec![id(9)], send_now: false }).unwrap();
        let deltas = std::cell::Cell::new(0);
        let spared = until(&|e| {
            deltas.set(deltas.get() + usize::from(matches!(e, ChatEvent::TextDelta { .. })));
            deltas.get() >= 5 || matches!(e, ChatEvent::Result { .. })
        });
        assert!(!spared.iter().any(|e| matches!(e, ChatEvent::Result { .. })), "a Stop naming a queued prompt spares the turn: {spared:?}");
        chat.interrupt_with(&InterruptOptions { for_prompts: vec![id(8)], send_now: false }).unwrap();
        assert!(matches!(turn(&mut chat).last(), Some(ChatEvent::Result { ok: false, .. })), "naming the running prompt stops it");
        let next = turn(&mut chat);
        assert!(next.contains(&ChatEvent::Queue { uuid: id(9), state: crate::chat::QueueState::Started }), "{next:?}");
        assert!(matches!(next.last(), Some(ChatEvent::Result { ok: true, .. })), "the queued prompt runs next: {next:?}");
        assert!(!next.iter().any(|e| matches!(e, ChatEvent::Queue { uuid, .. } if *uuid == id(5))), "the one taken back never runs");
        assert!(chat.unread().is_empty(), "{:?}", chat.unread());

        assert_eq!(chat.snapshot().unwrap().failure, None, "turns that went through leave no failure");

        chat.kill();
        exit_rx.recv_timeout(WAIT).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A chat host started the way `spawn` starts one, over `launch`, with each dispatched line on a channel.
    fn host_over(launch: &Launch, cwd: &str) -> (ChatHandle, Receiver<Dispatched>, Exit) {
        let shared = Shared::default();
        let (seen, seen_rx) = channel();
        let (exit, exit_rx) = channel();
        let process = start_host(launch, cwd, Taps::default(), &shared, move |d| drop(seen.send(d)), || {}, move |code, stderr| {
            let _ = exit.send((code, stderr));
        })
        .unwrap();
        let chat = ChatHandle::new(process, shared, "k".into(), "s".into(), "main".into(), cwd.into(), Flags::default());
        (chat, seen_rx, exit_rx)
    }

    fn ask(chat: &mut ChatHandle, request: Value) -> Outcome {
        let (tx, rx) = channel();
        chat.ask(&request, move |o| drop(tx.send(o))).unwrap();
        rx.recv_timeout(WAIT).expect("an answer")
    }

    /// The stand-in for a new session in a scratch folder: the host, what it dispatched, its session file.
    fn fake_host(tag: &str) -> (ChatHandle, Receiver<Dispatched>, std::path::PathBuf, std::path::PathBuf) {
        fake_host_on(tag, &super::super::commands::Start::default())
    }

    fn fake_host_on(tag: &str, start: &super::super::commands::Start) -> (ChatHandle, Receiver<Dispatched>, std::path::PathBuf, std::path::PathBuf) {
        let fake = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/fake-claude");
        let dir = std::env::temp_dir().join(format!("cm-host-control-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let work = work.canonicalize().unwrap();
        let session = "22222222-2222-4333-8444-555555555555";
        let mut env: Vec<(String, String)> = protocol::ENV.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        env.push(("CLAUDE_CONFIG_DIR".into(), dir.join("config").to_string_lossy().into_owned()));
        let mut argv = vec![fake.to_string_lossy().into_owned()];
        argv.extend(protocol::claude_args(session, true));
        argv.extend(protocol::start_args(start));
        let (mut chat, seen, _exit) = host_over(&launch(argv, env), &work.to_string_lossy());
        chat.session_id = session.into();
        let encoded: String = work.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let file = dir.join("config/projects").join(encoded).join(format!("{session}.jsonl"));
        (chat, seen, file, dir)
    }

    /// Lines of what the stand-in wrote to the session file.
    fn session_lines(file: &std::path::Path) -> Vec<Value> {
        std::fs::read_to_string(file).unwrap_or_default().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    fn until_result(seen: &Receiver<Dispatched>) {
        while !seen.recv_timeout(WAIT).expect("a line").events.iter().any(|e| matches!(e.event, ChatEvent::Result { .. })) {}
    }

    #[test]
    fn a_host_asks_the_stand_in_and_hears_each_answer() {
        let (mut chat, seen, _file, dir) = fake_host("ask");
        chat.initialize().unwrap();
        let info = loop {
            if let Some(i) = seen.recv_timeout(WAIT).expect("the initialize answer").info {
                break i;
            }
        };
        assert_eq!(chat.info().map(|(i, _)| i), Some(info.clone()), "the initialize answer sets the info");
        assert_eq!(info.claude.version, "2.1.332");
        assert!(info.claude.models.iter().any(|m| m.value == "sonnet"), "{:?}", info.claude.models);

        let set = ask(&mut chat, json!({ "subtype": "set_model", "model": "sonnet" })).unwrap();
        let settings = ask(&mut chat, json!({ "subtype": "get_settings" })).unwrap();
        assert_eq!(settings["applied"]["model"], set["model"], "get_settings names the model set_model chose");
        assert!(set["model"].as_str().unwrap().starts_with("claude-sonnet"), "{set}");

        let refused = ask(&mut chat, json!({ "subtype": "set_model", "model": "no-such-model" })).unwrap_err();
        assert_eq!((refused.kind, refused.code.as_deref()), (ErrorKind::Refused, Some("not_found")));
        assert_eq!(refused.message, "Model 'no-such-model' not found");
        chat.kill();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A host whose stdin lines land in a file, and what it read, line by line, once `n` lines are there.
    fn stdin_host(tag: &str) -> (ChatHandle, std::path::PathBuf) {
        let file = std::env::temp_dir().join(format!("cm-host-stdin-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let script = format!("while IFS= read -r l; do printf '%s\\n' \"$l\" >> '{}'; done", file.display());
        let (chat, _seen, _exit) = host_over(&launch(vec!["/bin/sh".into(), "-c".into(), script], Vec::new()), "/");
        (chat, file)
    }

    fn read_lines(file: &std::path::Path, n: usize) -> Vec<Value> {
        let deadline = Instant::now() + WAIT;
        loop {
            let text = std::fs::read_to_string(file).unwrap_or_default();
            let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
            if lines.len() >= n || Instant::now() > deadline {
                return lines;
            }
            std::thread::yield_now();
        }
    }

    fn subtype(line: &Value) -> String {
        line["request"]["subtype"].as_str().map_or_else(|| line["type"].as_str().unwrap_or_default().to_string(), str::to_string)
    }

    #[test]
    fn get_settings_is_written_between_initialize_and_the_first_prompt() {
        let (mut chat, file) = stdin_host("order");
        chat.initialize().unwrap();
        chat.ask_defaults(AskDefaults::default(), 7).unwrap();
        chat.send("aaaaaaaa-0000-4000-8000-0000000000a1", "hello").unwrap();
        let lines = read_lines(&file, 3);
        assert_eq!(lines.iter().map(subtype).collect::<Vec<_>>(), ["initialize", "get_settings", "user"]);

        let (mut chat, file) = stdin_host("display");
        chat.initialize().unwrap();
        chat.ask_defaults(AskDefaults { flagged: true, summaries: true }, 7).unwrap();
        chat.send("aaaaaaaa-0000-4000-8000-0000000000a2", "hello").unwrap();
        let lines = read_lines(&file, 4);
        assert_eq!(lines.iter().map(subtype).collect::<Vec<_>>(), ["initialize", "set_max_thinking_tokens", "get_settings", "user"]);
        assert_eq!(lines[1]["request"], json!({ "subtype": "set_max_thinking_tokens", "thinking_display": "summarized" }), "no budget");
        chat.kill();
    }

    #[test]
    fn the_display_is_corrected_only_when_the_users_setting_disagrees() {
        let on = json!({ "effective": { "showThinkingSummaries": true }, "applied": { "model": "m" } });
        let off = json!({ "effective": {}, "applied": { "model": "m" } });
        assert_eq!(thinking_correction(false, &on), Some(json!("summarized")));
        assert_eq!(thinking_correction(true, &off), Some(Value::Null), "null clears it");
        assert_eq!(thinking_correction(true, &on), None);
        assert_eq!(thinking_correction(false, &off), None);
    }

    fn defaults_of(seen: &Receiver<Dispatched>) -> Option<Defaults> {
        let deadline = Instant::now() + Duration::from_secs(3);
        while let Ok(d) = seen.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            if let Some(defaults) = d.info.and_then(|i| i.folder.defaults) {
                return Some(defaults);
            }
        }
        None
    }

    #[test]
    fn a_host_on_start_flags_answers_on_the_pick_and_writes_no_command_line() {
        let start = super::super::commands::Start { model: Some("haiku".into()), effort: Some("low".into()) };
        let (mut chat, seen, file, dir) = fake_host_on("flags", &start);
        chat.initialize().unwrap();
        chat.ask_defaults(AskDefaults { flagged: true, summaries: false }, 1).unwrap();
        chat.send("aaaaaaaa-0000-4000-8000-0000000000a3", "hello").unwrap();
        until_result(&seen);
        let lines = session_lines(&file);
        let reply = lines.iter().find(|l| l["type"] == "assistant").expect("a reply in the file");
        assert_eq!((&reply["message"]["model"], &reply["effort"]), (&json!("claude-haiku-5-5"), &json!("low")));
        assert!(!lines.iter().any(|l| l["message"]["content"].as_str().is_some_and(|c| c.contains("<command-name>/model"))), "no /model line");
        chat.kill();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_host_without_start_flags_reports_the_folders_defaults() {
        let (mut chat, seen, _file, dir) = fake_host("defaults");
        chat.initialize().unwrap();
        chat.ask_defaults(AskDefaults::default(), 42).unwrap();
        let d = defaults_of(&seen).expect("the defaults reach the info");
        assert_eq!((d.model.as_str(), d.configured.as_deref(), d.read_at), ("claude-opus-5-5", None, 42));
        assert_eq!(chat.info().and_then(|(i, _)| i.folder.defaults), Some(d));
        chat.kill();

        let (mut chat, seen, _file, _) = fake_host("flagged");
        chat.initialize().unwrap();
        chat.ask_defaults(AskDefaults { flagged: true, summaries: false }, 42).unwrap();
        assert_eq!(defaults_of(&seen), None, "a host on a pick's flags is not the folder's defaults");
        chat.kill();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_request_past_its_deadline_is_withdrawn() {
        let heard = std::env::temp_dir().join(format!("cm-host-withdraw-{}", std::process::id()));
        let _ = std::fs::remove_file(&heard);
        let script = format!(r#"while IFS= read -r l; do printf '%s\n' "$l" >> '{}'; done"#, heard.display());
        let (mut chat, _seen, _exit) = host_over(&launch(vec!["/bin/sh".into(), "-c".into(), script], Vec::new()), "/");
        let (tx, rx) = channel();
        let id = chat.ask(&json!({ "subtype": "get_usage" }), move |o| drop(tx.send(o))).unwrap();
        let chat = Arc::new(chat);
        let host = Arc::clone(&chat);
        let w = id.clone();
        let got = tauri::async_runtime::block_on(super::super::control::await_outcome(rx, Duration::from_millis(50), move || host.withdraw(&w)));
        assert_eq!(got.unwrap_err().kind, ErrorKind::Timeout);
        let cancel = protocol::cancel_line(&id);
        let arrived = (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(20));
            std::fs::read_to_string(&heard).unwrap_or_default().lines().any(|l| l == cancel)
        });
        assert!(arrived, "control_cancel_request reached its stdin: {:?}", std::fs::read_to_string(&heard));
        assert!(!chat.shared.waiters.forget(&id), "its waiter is gone, so a late answer is dropped");
        chat.kill();
        let _ = std::fs::remove_file(&heard);
    }

    #[test]
    fn a_host_that_exits_fails_what_is_waiting_but_not_what_it_answered() {
        let (mut chat, _seen, exit) = host_over(&launch(vec!["/bin/sh".into(), "-c".into(), "read l; exit 0".into()], Vec::new()), "/");
        let (tx, rx) = channel();
        chat.ask(&json!({ "subtype": "get_usage" }), move |o| drop(tx.send(o))).unwrap();
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), Err(ControlError::exited()));
        exit.recv_timeout(WAIT).unwrap();

        let answer = r#"{"type":"control_response","response":{"subtype":"success","request_id":"ccm-1","response":{"ok":1}}}"#;
        let script = format!("read l; printf '%s\\n' '{answer}'; exit 0");
        let (mut chat, _seen, exit) = host_over(&launch(vec!["/bin/sh".into(), "-c".into(), script], Vec::new()), "/");
        let (tx, rx) = channel();
        assert_eq!(chat.ask(&json!({ "subtype": "get_usage" }), move |o| drop(tx.send(o))).unwrap(), "ccm-1");
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), Ok(json!({ "ok": 1 })), "settled from the pipe before the exit");
        exit.recv_timeout(WAIT).unwrap();
        assert_eq!(chat.ask(&json!({ "subtype": "get_usage" }), |_| {}).unwrap_err().kind, ErrorKind::NoHost, "a write to a gone host");
    }

    #[test]
    fn dispatch_settles_answers_and_applies_command_changes() {
        let shared = Shared::default();
        let (tx, rx) = channel();
        shared.waiters.register("ccm-2", move |o| drop(tx.send(o)));
        let refused = r#"{"type":"control_response","response":{"subtype":"error","request_id":"ccm-2","error":"Model 'x' not found","error_code":"not_found"}}"#;
        assert!(dispatch(refused, 1, &shared).info.is_none());
        assert_eq!(rx.try_recv().unwrap(), Err(ControlError::refused("Model 'x' not found".into(), Some("not_found".into()))));
        let changed = r#"{"type":"system","subtype":"commands_changed","commands":[{"name":"new-skill"}]}"#;
        assert!(dispatch(changed, 2, &shared).info.is_none(), "no info yet to change");
        *shared.info.lock().unwrap() = Some((ChatInfo::default(), 1));
        let d = dispatch(changed, 3, &shared);
        assert_eq!(d.info.unwrap().folder.commands[0].name, "new-skill");
        assert_eq!(chat_info_at(&shared), 3);
        let echo = r#"{"type":"control_response","response":{"subtype":"success","request_id":"claude-own","response":{}}}"#;
        assert!(dispatch(echo, 4, &shared).info.is_none(), "an answer nobody waits on changes nothing");
    }

    fn chat_info_at(shared: &Shared) -> i64 {
        shared.info().unwrap().1
    }

    fn question(id: &str) -> ChatEvent {
        ChatEvent::Question { request_id: id.into(), tool_use_id: "t".into(), questions: vec![] }
    }

    #[test]
    fn the_snapshot_holds_a_request_until_it_is_settled() {
        let mut l = Live::default();
        let requests = |l: &Live| l.snapshot("h").requests;
        assert_eq!(l.snapshot("h"), ChatSnapshot { host: "h".into(), seq: 0, run: RunState::Idle, starting: true, requests: vec![], stream: vec![], prompts: vec![], activity: Activity::default(), failure: None });
        l.observe(&ChatEvent::State { state: RunState::Running });
        l.observe(&question("q1"));
        l.observe(&ChatEvent::State { state: RunState::RequiresAction });
        l.observe(&question("q0"));
        assert_eq!(l.snapshot("h").run, RunState::RequiresAction);
        assert_eq!(requests(&l), vec![question("q1"), question("q0")], "parallel requests, oldest first");

        l.observe(&ChatEvent::RequestCancelled { request_id: "q1".into() });
        assert_eq!(requests(&l), vec![question("q0")], "withdrawn");
        l.answered("q0");

        l.observe(&question("q2"));
        l.answered("q2");
        assert_eq!(requests(&l), vec![], "answered");

        l.observe(&question("q3"));
        l.observe(&ChatEvent::State { state: RunState::Running });
        assert_eq!(requests(&l), vec![], "leaving requires_action settles it");

        l.observe(&question("q4"));
        l.observe(&ChatEvent::Exit { code: Some(1), stderr: String::new(), closed: false });
        assert_eq!(l.snapshot("h"), ChatSnapshot { host: "h".into(), seq: 10, run: RunState::Idle, starting: false, requests: vec![], stream: vec![], prompts: vec![], activity: Activity::default(), failure: None });
    }

    #[test]
    fn a_dismiss_denies_with_the_users_words_or_declines() {
        let permission = ChatEvent::Permission {
            request_id: "p1".into(),
            tool_use_id: "tu1".into(),
            tool_name: "Bash".into(),
            input: json!({}),
            reason: None,
            display_name: None,
            title: None,
            description: None,
            default_to_no: false,
            requires_user_interaction: false,
            agent_id: None,
        };
        let message = |request: &ChatEvent, reason| -> Value {
            let line: Value = serde_json::from_str(&dismiss_line("p1", Some(request), reason).unwrap()).unwrap();
            assert_eq!(line["response"]["response"]["behavior"], "deny");
            assert!(line["response"]["response"].get("interrupt").is_none(), "Esc, not a deny, ends the turn");
            line["response"]["response"]["message"].clone()
        };
        assert_eq!(message(&permission, Some("use a temp dir")), json!(protocol::deny_message("use a temp dir")));
        assert_eq!(message(&permission, None), "The user denied this.");
        assert_eq!(message(&question("q1"), Some("ignored")), "The user dismissed the question without answering.");
        assert_eq!(dismiss_line("p1", None, None).unwrap_err(), "claude is not waiting on request p1");
    }

    fn queue(uuid: &str, state: QueueState) -> ChatEvent {
        ChatEvent::Queue { uuid: uuid.into(), state }
    }

    /// The prompts the snapshot gives back as waiting behind: the queue's rows.
    fn queued_uuids(l: &Live) -> Vec<String> {
        l.snapshot("h").prompts.into_iter().filter(|q| q.at.is_none()).map(|q| q.uuid).collect()
    }

    #[test]
    fn the_snapshot_gives_back_the_prompt_claude_has_and_a_host_that_has_said_nothing() {
        static CLOCK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1000);
        let mut l = Live { stream: StreamFold { clock: || CLOCK.fetch_add(500, Ordering::Relaxed), ..StreamFold::default() }, ..Live::default() };
        l.wrote("a", "start me");
        l.wrote("b", "behind");
        let snap = l.snapshot("h");
        assert!(snap.starting, "nothing heard yet");
        let prompt = |uuid: &str, text: &str, started, at| PromptText { uuid: uuid.into(), text: text.into(), started, at, mid_turn: false };
        assert_eq!(snap.prompts, [prompt("a", "start me", false, Some(1000)), prompt("b", "behind", false, None)], "the next prompt is Claude's from its write");
        l.observe(&ChatEvent::Activity { activity: Activity::default() });
        assert!(l.snapshot("h").starting, "activity is not the process speaking");
        l.observe(&queue("a", QueueState::Queued));
        l.observe(&queue("a", QueueState::Started));
        l.observe(&ChatEvent::State { state: RunState::Running });
        l.observe(&queue("b", QueueState::Queued));
        let snap = l.snapshot("h");
        assert!(!snap.starting);
        assert_eq!(snap.prompts, [prompt("a", "start me", true, Some(1000)), prompt("b", "behind", false, None)], "a taken prompt is kept until its turn ends");
        l.observe(&queue("b", QueueState::Started));
        assert_eq!(l.snapshot("h").prompts[1], prompt("b", "behind", true, Some(1500)), "taken into the turn when it starts");
        l.observe(&queue("a", QueueState::Completed));
        assert_eq!(l.snapshot("h").prompts, [prompt("b", "behind", true, Some(1500))]);
    }

    #[test]
    fn a_prompt_taken_into_a_running_reply_is_mid_turn_until_it_is_put_back() {
        let mut l = Live::default();
        l.wrote("a", "first");
        l.observe(&queue("a", QueueState::Started));
        l.observe(&ChatEvent::State { state: RunState::Running });
        l.observe(&stream_start("m1"));
        l.wrote("b", "tk one");
        l.wrote("c", "tk two");
        l.observe(&queue("b", QueueState::Started));
        l.observe(&queue("c", QueueState::Started));
        let mid = |l: &Live| l.snapshot("h").prompts.iter().map(|p| p.mid_turn).collect::<Vec<_>>();
        assert_eq!(mid(&l), [false, true, true], "taken at a tool's end, each its own line");
        l.observe(&queue("c", QueueState::Queued));
        assert_eq!(mid(&l), [false, true, false], "a put-back is behind again");
        l.observe(&ChatEvent::Result { ok: true, subtype: "success".into(), text: None, local: false, interrupted: false });
        l.observe(&queue("c", QueueState::Started));
        assert_eq!(mid(&l), [false, true, false], "taken at a turn's start");
    }

    #[test]
    fn live_keeps_each_prompt_until_claude_finishes_or_drops_it() {
        let mut l = Live::default();
        assert!(!l.wrote("a", "first"), "idle with nothing pending: answered next");
        assert!(l.wrote("b", "second"), "behind a prompt Claude has not taken");
        l.observe(&queue("a", QueueState::Queued));
        l.observe(&queue("a", QueueState::Started));
        l.observe(&ChatEvent::State { state: RunState::Running });
        assert_eq!(queued_uuids(&l), ["b"], "a taken prompt leaves the queue");
        assert!(l.wrote("c", "third"), "behind the running turn");
        l.observe(&queue("b", QueueState::Started));
        l.observe(&queue("b", QueueState::Queued));
        assert_eq!(queued_uuids(&l), ["b", "c"], "put back on a second queued");
        assert_eq!(l.snapshot("h").prompts[1], PromptText { uuid: "b".into(), text: "second".into(), started: false, at: None, mid_turn: false });
        l.observe(&queue("c", QueueState::Cancelled));
        l.observe(&queue("a", QueueState::Completed));
        assert_eq!(queued_uuids(&l), ["b"]);
        l.unwrote("b");
        assert!(queued_uuids(&l).is_empty(), "a failed write is no prompt");
        l.wrote("d", "fourth");
        l.observe(&ChatEvent::Exit { code: Some(0), stderr: String::new(), closed: false });
        assert!(queued_uuids(&l).is_empty(), "an exit drops the queue");
    }

    #[test]
    fn the_put_back_of_a_prompt_taken_into_a_stopped_turn_is_in_the_snapshot() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/chat/testdata/queue-fold.jsonl");
        let mut t = Translator::default();
        let mut l = Live::default();
        let mut put_back = None;
        let mut taken: Vec<String> = Vec::new();
        for raw in std::fs::read_to_string(path).unwrap().lines().skip(1) {
            let v: Value = serde_json::from_str(raw).unwrap();
            if let Some(line) = v["stdin"].as_str() {
                let sent: Value = serde_json::from_str(line).unwrap();
                if sent["type"] == "user" {
                    l.wrote(sent["uuid"].as_str().unwrap(), sent["message"]["content"].as_str().unwrap());
                }
            }
            let Some(line) = v["stdout"].as_str() else { continue };
            for ev in t.feed(line, 0) {
                l.observe(&ev);
                if let ChatEvent::Queue { uuid, state } = &ev {
                    if *state == QueueState::Queued && taken.contains(uuid) && put_back.is_none() {
                        put_back = Some((uuid.clone(), queued_uuids(&l)));
                    }
                    if *state == QueueState::Started {
                        taken.push(uuid.clone());
                    }
                }
            }
        }
        let (uuid, queued) = put_back.expect("the recording puts a prompt back");
        assert_eq!(queued, [uuid], "the put-back prompt is queued again");
        assert!(queued_uuids(&l).is_empty(), "every prompt ran by the end");
    }

    #[test]
    fn a_failure_ends_when_the_prompt_queued_behind_it_starts() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/chat/testdata/queue-failed.jsonl");
        let mut t = Translator::default();
        let mut l = Live::default();
        let mut failed_before_start = Vec::new();
        for raw in std::fs::read_to_string(path).unwrap().lines().skip(1) {
            let v: Value = serde_json::from_str(raw).unwrap();
            if let Some(line) = v["stdin"].as_str() {
                let sent: Value = serde_json::from_str(line).unwrap();
                if sent["type"] == "user" {
                    l.wrote(sent["uuid"].as_str().unwrap(), sent["message"]["content"].as_str().unwrap());
                }
            }
            let Some(line) = v["stdout"].as_str() else { continue };
            for ev in t.feed(line, 0) {
                let before = l.snapshot("h").failure;
                l.observe(&ev);
                if matches!(ev, ChatEvent::Queue { state: QueueState::Started, .. }) {
                    failed_before_start.push((before.is_some(), l.snapshot("h").failure));
                }
            }
        }
        let [(false, None), (true, None)] = failed_before_start.as_slice() else { panic!("{failed_before_start:?}") };
        let last = l.snapshot("h").failure.expect("the queued turn failed too");
        assert_eq!(last.prompts, ["Reply with exactly: queued-after-failure"], "the failure is the queued turn's own");
    }

    #[test]
    fn send_writes_a_prompt_behind_with_the_put_back_flag_and_unread_names_the_untaken() {
        let dir = std::env::temp_dir().join(format!("cm-host-send-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("stdin");
        let (chat, _seen, _exit) = host_over(&sh_launch(&format!("cat > '{}'", out.display())), &dir.to_string_lossy());
        chat.send("u1", "first").unwrap();
        chat.send("u2", "second").unwrap();
        assert_eq!(chat.unread(), ["first", "second"]);
        chat.shared.live.lock().unwrap().observe(&queue("u1", QueueState::Started));
        assert_eq!(chat.unread(), ["second"], "a taken prompt is Claude's");
        let written = (0..100)
            .map(|_| {
                std::thread::sleep(Duration::from_millis(20));
                std::fs::read_to_string(&out).unwrap_or_default()
            })
            .find(|s| s.lines().count() == 2)
            .expect("both prompts written");
        chat.kill();
        let lines: Vec<Value> = written.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines[0].get("requeue_if_interrupted_within_ms"), None, "the first is answered next");
        assert_eq!(lines[1]["requeue_if_interrupted_within_ms"], 10_000, "the second waits behind it");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn stream_start(id: &str) -> ChatEvent {
        ChatEvent::StreamStart { message_id: id.into(), model: Some("claude-haiku-5-5".into()), prompts: vec![] }
    }

    #[test]
    fn a_block_is_stamped_with_the_effort_claudes_last_settings_answer_applied() {
        let mut l = Live::default();
        let answer = |body: Value| Control::Answer { request_id: "ccm-1".into(), outcome: Ok(body) };
        let started = |l: &mut Live, index| {
            let mut ev = ChatEvent::BlockStart { index, block: BlockKind::Text, effort: None };
            l.stamp(&mut ev);
            l.observe(&ev);
            ev
        };
        l.observe(&stream_start("m1"));
        assert_eq!(started(&mut l, 0), ChatEvent::BlockStart { index: 0, block: BlockKind::Text, effort: None }, "nothing answered yet");
        l.settings(&[answer(serde_json::json!({ "applied": { "model": "claude-haiku-5-5", "effort": "medium" } }))]);
        l.settings(&[answer(serde_json::json!({ "commands": [] }))]);
        let medium = ChatEvent::BlockStart { index: 1, block: BlockKind::Text, effort: Some("medium".into()) };
        assert_eq!(started(&mut l, 1), medium, "another answer leaves it");
        assert_eq!(l.snapshot("h").stream[2], Replayed { event: medium, at: l.snapshot("h").stream[2].at }, "the replay carries it");
        assert_eq!(serde_json::to_value(&l.snapshot("h").stream[2]).unwrap()["effort"], "medium");
        l.settings(&[answer(serde_json::json!({ "applied": { "model": "claude-haiku-4-5", "effort": null } }))]);
        assert_eq!(started(&mut l, 2), ChatEvent::BlockStart { index: 2, block: BlockKind::Text, effort: None }, "a model with no effort");
    }

    #[test]
    fn the_snapshot_replays_the_reply_so_far_in_the_fewest_events() {
        static CLOCK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1000);
        let mut l = Live { stream: StreamFold { clock: || CLOCK.fetch_add(500, Ordering::Relaxed), ..StreamFold::default() }, ..Live::default() };
        let tool = BlockKind::ToolUse { id: "toolu_1".into(), name: "Edit".into() };
        for e in [
            stream_start("m1"),
            ChatEvent::BlockStart { index: 0, block: BlockKind::Thinking, effort: None },
            ChatEvent::BlockStop { index: 0 },
            ChatEvent::Message { uuid: "u0".into(), message_id: "m1".into() },
            ChatEvent::BlockStart { index: 1, block: BlockKind::Text, effort: None },
            ChatEvent::TextDelta { index: 1, text: "Plan: ".into() },
            ChatEvent::TextDelta { index: 1, text: "edit it.".into() },
            ChatEvent::BlockStop { index: 1 },
            ChatEvent::Message { uuid: "u1".into(), message_id: "m1".into() },
            stream_start("m2"),
            ChatEvent::BlockStart { index: 0, block: tool.clone(), effort: None },
            ChatEvent::ToolInputDelta { index: 0, partial_json: "{\"file_path\": ".into() },
            ChatEvent::ToolInputDelta { index: 0, partial_json: "\"/w/a".into() },
        ] {
            l.observe(&e);
        }
        let snap = l.snapshot("h");
        assert_eq!(snap.seq, 13);
        let plain = |event| Replayed { event, at: None };
        let started = |index, block, at| Replayed { event: ChatEvent::BlockStart { index, block, effort: None }, at: Some(at) };
        assert_eq!(
            snap.stream,
            vec![
                plain(stream_start("m1")),
                started(0, BlockKind::Thinking, 1000),
                plain(ChatEvent::BlockStop { index: 0 }),
                plain(ChatEvent::Message { uuid: "u0".into(), message_id: "m1".into() }),
                started(1, BlockKind::Text, 1500),
                plain(ChatEvent::TextDelta { index: 1, text: "Plan: edit it.".into() }),
                plain(ChatEvent::BlockStop { index: 1 }),
                plain(ChatEvent::Message { uuid: "u1".into(), message_id: "m1".into() }),
                plain(stream_start("m2")),
                started(0, tool, 2000),
                plain(ChatEvent::ToolInputDelta { index: 0, partial_json: "{\"file_path\": \"/w/a".into() }),
            ]
        );
        assert_eq!(
            serde_json::to_value(&snap.stream[1]).unwrap(),
            serde_json::json!({"type": "block_start", "index": 0, "block": {"kind": "thinking"}, "at": 1000}),
            "the window reads a block's start beside the event's own fields"
        );
        assert!(serde_json::to_value(&snap.stream[2]).unwrap().get("at").is_none());
        l.observe(&ChatEvent::Result { ok: true, subtype: "success".into(), text: None, local: false, interrupted: false });
        assert_eq!(l.snapshot("h").stream, vec![], "a turn's end clears it");
    }

    #[test]
    fn dispatch_numbers_each_event_after_folding_it() {
        let shared = Shared::default();
        let line = |e: &str| format!(r#"{{"type":"stream_event","parent_tool_use_id":null,"event":{e}}}"#);
        let a = dispatch(&line(r#"{"type":"message_start","message":{"id":"m1","model":"claude-haiku-5-5"}}"#), 1, &shared);
        let b = dispatch(&line(r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#), 2, &shared);
        let seqs: Vec<u64> = a.events.iter().chain(&b.events).map(|e| e.seq).collect();
        assert_eq!(seqs, [1, 2, 3], "the block's start and the activity it changed");
        let snap = shared.live.lock().unwrap().snapshot("h");
        assert_eq!((snap.seq, snap.stream.len()), (3, 2), "the snapshot holds every event numbered so far");
    }

    fn kinds(d: &Dispatched) -> Vec<String> {
        d.events.iter().map(|e| serde_json::to_value(&e.event).unwrap()["type"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn dispatch_folds_a_lines_signals_before_its_events_and_sends_the_activity_after_them() {
        let shared = Shared::default();
        dispatch(r#"{"type":"system","subtype":"session_state_changed","state":"running"}"#, 1, &shared);
        let result = dispatch(
            r#"{"type":"result","subtype":"success","is_error":false,"num_turns":1,"duration_ms":23662,"result":"ok"}"#,
            2,
            &shared,
        );
        assert_eq!(kinds(&result), ["result", "activity"]);
        let seqs: Vec<u64> = result.events.iter().map(|e| e.seq).collect();
        assert_eq!(seqs, [3, 4], "the activity is numbered after the line's events");
        let ChatEvent::Activity { activity } = &result.events[1].event else { unreachable!() };
        let end = activity.end.as_ref().expect("the result ends the turn");
        assert_eq!(end.duration_ms, 23662, "the result's own figures, given before it");
        let snap = shared.live.lock().unwrap().snapshot("h");
        assert_eq!((snap.seq, &snap.activity), (4, activity), "the snapshot's activity is the one numbered last");
        let quiet = dispatch(r#"{"type":"system","subtype":"status","status":"requesting"}"#, 3, &shared);
        assert_eq!(kinds(&quiet), ["activity"], "a signal alone sends the activity it changed");
        let again = dispatch(r#"{"type":"system","subtype":"status","status":"requesting"}"#, 4, &shared);
        assert!(again.events.is_empty(), "nothing changed, nothing sent: {:?}", kinds(&again));
    }

    #[test]
    fn an_exit_empties_the_snapshots_activity() {
        let mut l = Live::default();
        l.track(&[], &[ChatEvent::State { state: RunState::Running }], 5);
        assert!(l.snapshot("h").activity.step.is_some());
        l.observe(&ChatEvent::Exit { code: Some(1), stderr: String::new(), closed: false });
        assert_eq!(l.snapshot("h").activity, Activity::default());
    }

}
