//! The unified contract both CLI drivers implement. A driver owns one CLI child (through `process::ChildGroup`) for one
//! session and speaks its wire: `claude::ClaudeDriver` (stream-json) and `agy::AgyDriver` (ACP JSON-RPC). It does no
//! policy: the host manager (`hosts`) runs the `ccm_domain::machines` (queue, request lock, host lifecycle) and tells the
//! driver exactly what to write, and the driver reports what the CLI said as `ChatEvent`s through its `Sink`.
//!
//! Every driver is split into a sans-IO translator (wire lines in, `ChatEvent`s and reply lines out, unit-tested with
//! scripted lines) and a thin process shell (spawn, a stdin writer thread, a stdout reader thread, exit through
//! `ChildGroup`'s waiter), so the protocol is tested without processes and the process without a protocol.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use ccm_domain::Provider;
use ccm_domain::backend::TitleFailure;
use ccm_domain::backend::chat::{ChatEvent, ChatInfo, ImageAttachment, PromptId};
use ccm_domain::backend::request::{RequestAnswer, RequestCard};
pub use ccm_domain::machines::queue::Placement;
use ccm_domain::session::SessionId;
use ccm_domain::usage::UsageSnapshot;

/// Where a driver reports, from its reader and waiter threads. Events of one driver arrive in wire order; the last one a
/// driver ever sends is `ChatEvent::Exit`.
pub type Sink = Arc<dyn Fn(ChatEvent) + Send + Sync>;

/// How to start a CLI for a session.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DriverSpec {
    pub session: SessionId,
    pub cwd: PathBuf,
    /// `cwd` is where the session's folder moved, which Codex must be told: it resumes a thread in the folder it recorded.
    #[serde(default)]
    pub moved: bool,
    /// Resume the session's existing file (`--resume` / `session/resume`) rather than start it fresh.
    pub resume: bool,
    /// The CLI binary (`claude`, `agy`, or a scripted stand-in in tests).
    pub program: PathBuf,
    /// Arguments placed before the driver's own (a stand-in's script path).
    pub program_args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub env_remove: Vec<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub mode: Option<String>,
    /// Claude's ultracode set from the start (`--settings`), on or off; none leaves the CLI's own setting.
    pub ultracode: Option<bool>,
    /// Codex's Fast service tier (`priority`) set at launch; none leaves the CLI's own setting.
    #[serde(default)]
    pub fast: Option<bool>,
    /// While Claude's session file holds no title, what to ask Claude to title it with; `None` for a titled session,
    /// an Agy one or a probe.
    pub title: Option<TitleHint>,
    /// Settings → Sessions' tool permissions for Agy and Codex: agy takes them as flags, Codex on `thread/start`.
    pub permissions: Permissions,
    /// A probe may start OpenCode's background service, since the user chose OpenCode; a host and a change always may.
    #[serde(default)]
    pub start_service: bool,
    /// Prompts this client handed back to the box that no host has yet made sure of: the CLI must never run one of
    /// them on its own (Codex takes them off the queue its threads keep across processes).
    pub returned: Vec<PromptId>,
}

/// Whether tool calls run without asking, and whether shell commands run in the CLI's sandbox.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Permissions {
    pub auto_approve: bool,
    pub sandbox: bool,
}

impl DriverSpec {
    /// Strip inherited markers before setting a worker's own session ids and sandbox overrides.
    pub(crate) fn command_with_defaults(&self, defaults: &[(&str, &str)]) -> std::process::Command {
        let mut command = std::process::Command::new(&self.program);
        command.args(&self.program_args).current_dir(&self.cwd);
        for key in &self.env_remove {
            command.env_remove(key);
        }
        command.envs(defaults.iter().copied()).envs(self.env.iter().map(|(k, v)| (k, v)));
        command
    }

    /// The environment `command` runs with as data: for a CLI this process does not start.
    pub fn environment(&self, remove: &[&str]) -> BTreeMap<String, String> {
        let mut env: BTreeMap<String, String> =
            std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect();
        self.env_remove.iter().for_each(|key| drop(env.remove(key)));
        env.extend(self.env.iter().cloned());
        remove.iter().for_each(|key| drop(env.remove(*key)));
        env
    }

    /// Provider exclusions apply even to explicit settings.
    pub fn command(&self, args: &[&str], remove: &[&str]) -> std::process::Command {
        let mut command = self.command_with_defaults(&[]);
        command.args(args);
        for key in remove {
            command.env_remove(key);
        }
        command
    }
}

/// An untitled session's ask for a title.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TitleHint {
    /// The session's first typed prompt, from its file; `None` asks with the first prompt this host sends.
    pub first_prompt: Option<String>,
    /// For a CLI that cannot title its own sessions (Codex): who to ask instead. Claude titles its own and has none.
    pub asker: Option<Box<TitleAsker>>,
}

/// Claude, asked for a title on another CLI's behalf, and where a name stands over any title it gives: the meta
/// file's alias, and the name Codex keeps for the thread.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TitleAsker {
    /// A hostless Claude's spec (`claude::regenerate_title`), its program resolved as a Claude host's is.
    pub claude: DriverSpec,
    pub meta: Option<PathBuf>,
    /// `CODEX_HOME`, whose `session_index.jsonl` another Codex client may name the thread in at any time, unheard
    /// by this host.
    pub codex_home: Option<PathBuf>,
}

/// A title a driver's wire wants asked off its threads (`wire::Output::title`), answered by `Wire::titled`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TitleAsk {
    pub asker: TitleAsker,
    /// The ids an alias for the session is kept under (the one this client minted, the CLI's own).
    pub sessions: Vec<SessionId>,
    pub from: TitleFrom,
}

/// What a `TitleAsk` names the session by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TitleFrom {
    /// A prompt typed into it, long enough to name.
    Prompt(String),
    /// Its own file's conversation so far (`naming::title_slice`).
    File(crate::store::SessionFile),
}

/// What a `TitleAsk` came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Titled {
    Name(String),
    /// The user renamed the session meanwhile: their name stands, and nothing is asked again.
    Aliased,
    /// The CLI holds a name for the session already (another client set it): it stands, and nothing is asked again.
    Held,
    Failed(TitleFailure),
}

/// What the host manager tells a driver to write, after the machines decided it.
#[derive(Clone, Debug, PartialEq)]
pub enum DriverInput {
    /// A prompt, written where the queue machine placed it: a turn of its own, a steer into the running turn (Claude's
    /// requeue-flagged line, Agy's concurrent `session/prompt`, Codex's `turn/steer`), or Codex's queue.
    Prompt {
        prompt: PromptId,
        text: String,
        images: Vec<ImageAttachment>,
        place: Placement,
    },
    /// Stop the running turn. Claude names the turn's newest prompts (`for_user_message_uuids`) so a Stop never lands
    /// on the next turn; Agy sends `session/cancel` and waits for the prompt RPC's reply. `cancel_steers`: Claude
    /// cancels the steers it has not read (`cancel_queued`). `hold_queue`: Codex leaves its queue paused, since an
    /// Interrupt's prompt runs next.
    Interrupt {
        for_prompts: Vec<PromptId>,
        cancel_steers: bool,
        hold_queue: bool,
    },
    /// Withdraw a prompt still queued (Codex's `thread/queue/delete`).
    Withdraw {
        prompt: PromptId,
    },
    /// Answer a card the CLI is parked on.
    Answer {
        card: RequestCard,
        answer: RequestAnswer,
    },
    SetModel {
        model: Option<String>,
    },
    SetEffort {
        effort: Option<String>,
    },
    SetMode {
        mode: String,
    },
    /// Claude only.
    SetUltracode {
        on: bool,
    },
    /// Codex only.
    SetFast {
        on: bool,
    },
    /// Stop one background task by the CLI's id (Claude's `stop_task`); the turn and other tasks run on.
    StopTask {
        task: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DriverError {
    /// The CLI could not be started; the text says why.
    Spawn(String),
    /// The CLI has exited; nothing more can be written.
    Gone,
    /// The CLI's background service does not run, and this was no reason to start it.
    NotRunning,
    /// The input makes no sense for this CLI (a withdraw to Agy, an answer to a card it never sent).
    Unsupported(String),
    /// The CLI ran and refused a call; the text is what the user reads.
    Refused(String),
}

impl std::fmt::Display for DriverError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DriverError::Spawn(why) => write!(f, "could not start the CLI: {why}"),
            DriverError::Gone => f.write_str("the CLI has exited"),
            DriverError::NotRunning => f.write_str("its background service is not running"),
            DriverError::Unsupported(what) => write!(f, "not supported: {what}"),
            DriverError::Refused(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for DriverError {}

/// Shared: the hosts call `sync_before_disk_delta` off their lock while another thread may write to the driver.
pub trait ChatDriver: Send + Sync {
    fn provider(&self) -> Provider;
    /// Queues `input` for the CLI's stdin; never blocks on the pipe (a writer thread owns it).
    fn input(&self, input: DriverInput) -> Result<(), DriverError>;
    /// The user sent a prompt that the host keeps until the running turn has ended: a CLI whose turn waits for a service
    /// they stopped starts that again.
    fn wake(&self) {}
    /// Ends the CLI and its whole process group (`ChildGroup::terminate`), then returns. Idempotent; the driver's
    /// `ChatEvent::Exit` reports `closed: true`.
    fn close(&self);
    /// The CLI's process group, while it runs.
    fn pgid(&self) -> Option<i32>;
    /// Runs right before a disk `TranscriptDelta` of the driver's session goes to the windows, so a driver whose wire
    /// names no file rows sends `PromptSettled` / `Settled` ahead of them. Called off the hosts' lock: it may call the
    /// sink, and returns once what it sent was heard.
    fn sync_before_disk_delta(&self) {}
    /// Of `DriverSpec::returned`, the prompts the CLI has not yet made sure it never runs on its own; the host keeps
    /// them noted for its next start once this one ends, and forgets the rest. None for a CLI that keeps no prompt.
    fn returned_unsettled(&self) -> Vec<PromptId> {
        Vec::new()
    }
}

/// A probe's answer, called once from any thread.
pub type ProbeDone = Box<dyn FnOnce(Result<ChatInfo, DriverError>) + Send>;

/// A regenerated title's answer, called once from any thread.
pub type TitleDone = Box<dyn FnOnce(Result<String, TitleFailure>) + Send>;

/// Why a provider's account limits could not be fetched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UsageFailure {
    /// The CLI is not installed here, or this copy may not run it: the provider is left out.
    Missing,
    /// The CLI answered that its sign-in has no limits (signed out, an API key), in the words the user reads.
    NoLimits(String),
    /// No answer this time, in the words the user reads: the limits known before still stand.
    Failed(String),
}

/// A usage fetch's answer, called once from any thread.
pub type UsageDone = Box<dyn FnOnce(Result<UsageSnapshot, UsageFailure>) + Send>;

/// A change to a session's files that its CLI makes itself (`Provider::forks_natively`), in one short run of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NativeCall {
    /// A new session holding `session`'s turns up to and including the one whose `fork_uuid` is `point`, to run on `model`
    /// at `effort` where the CLI's fork takes them (Codex's, which otherwise starts on its default).
    Fork { session: SessionId, point: String, model: Option<String>, effort: Option<String> },
    /// `session` leaves the CLI's list, kept where the CLI can restore it.
    Archive { session: SessionId },
}

/// What a `NativeCall` made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NativeDone {
    /// The fork, under the id the CLI gave it.
    Forked(SessionId),
    Archived,
}

/// Starts drivers; the real one spawns CLIs, a test's scripted in-memory ones.
pub trait DriverFactory: Send + Sync {
    /// Resolve program paths and login variables before passing a spec to a separate process.
    fn prepare(&self, _provider: Provider, _spec: &mut DriverSpec) -> Result<(), DriverError> {
        Ok(())
    }

    fn start(&self, provider: Provider, spec: DriverSpec, sink: Sink) -> Result<Box<dyn ChatDriver>, DriverError>;

    /// Asks `provider`'s CLI what it offers (its models; Claude's commands and version too) without a model turn or a
    /// session file, in `spec.cwd`, and calls `done` with the answer.
    fn probe(&self, provider: Provider, spec: DriverSpec, done: ProbeDone) {
        drop(spec);
        done(Err(DriverError::Unsupported(format!("asking {} what it offers", provider.as_str()))));
    }

    /// Asks Claude, with no session, for a fresh title for the conversation `description` tells of, in `spec.cwd`
    /// (`claude::regenerate_title`), and calls `done` with the answer.
    fn regenerate_title(&self, spec: DriverSpec, description: String, done: TitleDone) {
        drop((spec, description));
        done(Err(TitleFailure::Failed("this client cannot ask Claude for a title".into())));
    }

    /// Runs `call` through one short run of `provider`'s CLI as `spec` says (in `spec.cwd`) and waits for its answer;
    /// it blocks, so never call it on a UI thread or under the hosts' lock.
    fn native(&self, provider: Provider, spec: DriverSpec, call: NativeCall) -> Result<NativeDone, DriverError> {
        drop((spec, call));
        Err(DriverError::Unsupported(format!("{} changing its own sessions", provider.as_str())))
    }

    /// Fetches the account limits `provider`'s CLI reports, in `spec.cwd`, with no session and no model turn, and calls
    /// `done` with the answer.
    fn usage(&self, provider: Provider, spec: DriverSpec, done: UsageDone) {
        drop(spec);
        done(Err(UsageFailure::Failed(format!("this client cannot ask {} for its limits", provider.who()))));
    }

    /// Whether a `regenerate_title` from `spec` would run with Claude's titling switched off
    /// (`claude::titles_opted_out`), which an automatic ask heeds and a manual one does not.
    fn titles_opted_out(&self, spec: DriverSpec) -> bool {
        crate::claude::titles_opted_out(&spec)
    }
}

/// Runs `ask` on a thread of its own and hands its answer to `done`; a thread that cannot start answers at once with
/// `unstarted` of why.
pub(crate) fn answer_on_thread<T: 'static>(
    name: &str,
    ask: impl FnOnce() -> T + Send + 'static,
    done: Box<dyn FnOnce(T) + Send>,
    unstarted: impl FnOnce(String) -> T,
) {
    let slot = Arc::new(std::sync::Mutex::new(Some(done)));
    let taken = Arc::clone(&slot);
    let started = crate::util::thread(name, move || {
        let done = crate::util::lock(&taken).take();
        if let Some(done) = done {
            done(ask());
        }
    });
    if let Err(err) = started
        && let Some(done) = crate::util::lock(&slot).take()
    {
        done(unstarted(format!("could not start a thread to ask the CLI: {err}")));
    }
}
