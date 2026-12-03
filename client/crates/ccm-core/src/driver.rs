//! The unified contract both CLI drivers implement. A driver owns one CLI child (through `process::ChildGroup`) for one
//! session and speaks its wire: `claude::ClaudeDriver` (stream-json) and `agy::AgyDriver` (ACP JSON-RPC). It does no
//! policy: the host manager (`hosts`) runs the `ccm_domain::machines` (queue, request lock, host lifecycle) and tells the
//! driver exactly what to write, and the driver reports what the CLI said as `ChatEvent`s through its `Sink`.
//!
//! Every driver is split into a sans-IO translator (wire lines in, `ChatEvent`s and reply lines out, unit-tested with
//! scripted lines) and a thin process shell (spawn, a stdin writer thread, a stdout reader thread, exit through
//! `ChildGroup`'s waiter), so the protocol is tested without processes and the process without a protocol.

use std::path::PathBuf;
use std::sync::Arc;

use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatEvent, ImageAttachment, PromptId};
use ccm_domain::backend::request::{RequestAnswer, RequestCard};
use ccm_domain::session::SessionId;

/// Where a driver reports, from its reader and waiter threads. Events of one driver arrive in wire order; the last one a
/// driver ever sends is `ChatEvent::Exit`.
pub type Sink = Arc<dyn Fn(ChatEvent) + Send + Sync>;

/// How to start a CLI for a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriverSpec {
    pub session: SessionId,
    pub cwd: PathBuf,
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
}

/// What the host manager tells a driver to write, after the machines decided it.
#[derive(Clone, Debug, PartialEq)]
pub enum DriverInput {
    /// A prompt. `behind` is the queue machine's verdict that a turn is running: Claude writes it with
    /// `requeue_if_interrupted_within_ms`, Agy sends it as a mid-turn steer.
    Prompt {
        prompt: PromptId,
        text: String,
        images: Vec<ImageAttachment>,
        behind: bool,
    },
    /// Stop the running turn. Claude names the turn's newest prompts (`for_user_message_uuids`) so a Stop never lands
    /// on the next turn; Agy sends `session/cancel` and waits for the prompt RPC's reply.
    Interrupt {
        for_prompts: Vec<PromptId>,
    },
    /// Stop the turn so the waiting prompts run now (Claude `send_now`).
    SendNow,
    /// Withdraw a prompt still waiting (Claude `cancel_async_message`).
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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DriverError {
    /// The CLI could not be started; the text says why.
    Spawn(String),
    /// The CLI has exited; nothing more can be written.
    Gone,
    /// The input makes no sense for this CLI (`SendNow` to Agy, an answer to a card it never sent).
    Unsupported(String),
}

impl std::fmt::Display for DriverError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DriverError::Spawn(why) => write!(f, "could not start the CLI: {why}"),
            DriverError::Gone => f.write_str("the CLI has exited"),
            DriverError::Unsupported(what) => write!(f, "not supported: {what}"),
        }
    }
}

impl std::error::Error for DriverError {}

pub trait ChatDriver: Send {
    fn provider(&self) -> Provider;
    /// Queues `input` for the CLI's stdin; never blocks on the pipe (a writer thread owns it).
    fn input(&mut self, input: DriverInput) -> Result<(), DriverError>;
    /// Ends the CLI and its whole process group (`ChildGroup::terminate`), then returns. Idempotent; the driver's
    /// `ChatEvent::Exit` reports `closed: true`.
    fn close(&mut self);
    /// The CLI's process group, while it runs.
    fn pgid(&self) -> Option<i32>;
}

/// Starts drivers; the real one spawns CLIs, the fake one scripted in-memory hosts.
pub trait DriverFactory: Send + Sync {
    fn start(&self, provider: Provider, spec: DriverSpec, sink: Sink) -> Result<Box<dyn ChatDriver>, DriverError>;
}
