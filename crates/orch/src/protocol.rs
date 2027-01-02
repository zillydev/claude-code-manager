//! The daemon's wire: one JSON object per line over its Unix socket. A client writes one `Envelope` and reads
//! `Response` lines until the daemon closes (one for most verbs, a stream for `watch`). Additive: every field added
//! later is serde-defaulted, so an older client and a newer daemon still read each other while one replaces the other.

use ccm_domain::backend::chat::{AsyncQuestion, SendMode};
use ccm_domain::session::Provider;
use serde::{Deserialize, Serialize};

use crate::config::SessionRoots;

/// `wait`'s exit codes, which `ccm session wait` exits with.
pub mod code {
    /// Every session waited on finished its turn (or was already done).
    pub const DONE: i32 = 0;
    /// The daemon refused the request or could not be reached.
    pub const ERROR: i32 = 1;
    /// A session asks a question or posted an async note.
    pub const INPUT: i32 = 2;
    /// A turn failed or its host died.
    pub const FAILED: i32 = 3;
    /// A running turn went quiet, or `--timeout` passed.
    pub const QUIET: i32 = 124;
    /// The command line itself was wrong.
    pub const USAGE: i32 = 64;
}

pub const LINE_MIN: u32 = 1;
pub const LINE_MAX: u32 = 6;
/// From this line on, either end reads OpenCode's name; the whole message is lost on one that does not.
pub const OPENCODE_LINE: u32 = 4;
/// From this line on, a daemon reads `Fork`.
pub const FORK_LINE: u32 = 5;
/// From this line on, a daemon reads `Archive`.
pub const ARCHIVE_LINE: u32 = 6;
pub use ccm_domain::backend::run::Attempt;
fn legacy_protocol() -> u32 {
    LINE_MIN
}
/// The newest line spoken by a daemon that does not say which in its `Hello`.
fn unsaid_line() -> u32 {
    3
}

/// Each verb uses a fresh connection, so the daemon accepting it must check the roots again after hello.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    pub build: String,
    #[serde(default = "legacy_protocol")]
    pub protocol_min: u32,
    #[serde(default = "legacy_protocol")]
    pub protocol_max: u32,
    #[serde(default)]
    pub roots: Option<Box<SessionRoots>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_build: Option<String>,
    pub request: Request,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    Automation(crate::scheduler::Action),
    Hello,
    Reload,
    ReserveWorkspace {
        workspace: String,
        exclude: Option<String>,
    },
    Spawn {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        automation: Option<Attempt>,
        provider: Provider,
        cwd: String,
        prompt: String,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<String>,
        /// The session the caller runs in, for `ls`'s run tree.
        #[serde(default)]
        parent: Option<String>,
    },
    Send {
        session: String,
        prompt: String,
        #[serde(default)]
        now: bool,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<String>,
    },
    /// Copies a session up to a turn into a new one that no CLI runs yet. Never repeated: each makes a copy.
    Fork {
        session: String,
        /// The last turn kept, as `ccm session outline` names it; the last finished one with neither this nor `before`.
        #[serde(default)]
        at: Option<String>,
        /// The first turn left out.
        #[serde(default)]
        before: Option<String>,
        /// The copy's alias.
        #[serde(default)]
        name: Option<String>,
        /// The session the caller runs in, for `ls`'s run tree.
        #[serde(default)]
        parent: Option<String>,
    },
    Wait(WaitSpec),
    Answer {
        session: String,
        request: String,
        answer: AnswerSpec,
    },
    Stop {
        session: String,
    },
    Close {
        #[serde(default)]
        sessions: Vec<String>,
        #[serde(default)]
        all: bool,
    },
    /// Puts sessions out of the app's list, or brings them back: all of them or, when one is at work, none.
    Archive {
        sessions: Vec<String>,
        archived: bool,
    },
    Ls(LsSpec),
    Watch {
        #[serde(default)]
        sessions: Vec<String>,
        #[serde(default)]
        tools_only: bool,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LsSpec {
    #[serde(default)]
    pub live: bool,
    #[serde(default)]
    pub limit: Option<usize>,
}

impl Request {
    pub fn minimum(&self) -> u32 {
        match self {
            Self::Spawn {
                provider: Provider::OpenCode,
                ..
            } => OPENCODE_LINE,
            Self::Fork { .. } => FORK_LINE,
            Self::Archive { .. } => ARCHIVE_LINE,
            Self::Automation(_)
            | Self::Spawn {
                automation: Some(_),
                ..
            }
            | Self::Wait(WaitSpec {
                until_done: true, ..
            }) => 3,
            _ => LINE_MIN,
        }
    }

    /// What a daemon that speaks an older line than this request's is missing, for a refusal to name.
    pub fn needs(&self) -> Option<&'static str> {
        match self {
            Self::Spawn {
                provider: Provider::OpenCode,
                ..
            } => Some("OpenCode"),
            Self::Fork { .. } => Some("`ccm session fork`"),
            Self::Archive { .. } => Some("`ccm session archive`"),
            _ => None,
        }
    }
}

/// What `wait` waits for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitSpec {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub until_done: bool,
    pub sessions: Vec<String>,
    /// Every session must finish, though a question, a note, a failure or a quiet warning still wakes at once.
    #[serde(default)]
    pub all: bool,
    /// A turn whose background work runs on is not done until that work ends too.
    #[serde(default)]
    pub idle: bool,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// Wire silence in a running turn that wakes; the daemon's default when none.
    #[serde(default)]
    pub quiet_ms: Option<u64>,
}

/// An answer as the caller gave it; the daemon fits it to the card it answers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AnswerSpec {
    /// One pick per question, in order: an option's 1-based number or its label (or value); several comma-separated
    /// for a multi-select question; anything else is typed text where the question takes some.
    Choose {
        picks: Vec<String>,
    },
    /// The first question's typed answer.
    Text {
        text: String,
    },
    /// A `RequestAnswer` as JSON, or `{"<question key>": "<answer>"}`.
    Json {
        value: serde_json::Value,
    },
    Allow,
    Deny {
        #[serde(default)]
        reason: Option<String>,
    },
    Dismiss,
}

/// Tagged `type`: a `watch` line's own `kind` (and any later field named so) never collides with the tag.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Automation {
        value: serde_json::Value,
    },
    Reloading,
    Reserved,
    Hello {
        build: String,
        /// Older daemons ignore the roots in the envelope.
        #[serde(default)]
        checks_roots: bool,
        #[serde(default)]
        protocol: u32,
        /// The newest line protocol the daemon speaks.
        #[serde(default = "unsaid_line")]
        line: u32,
        #[serde(default)]
        duplex: bool,
        /// Kept for clients that wait for a legacy daemon to exit.
        retiring: bool,
        /// A turn, question or background work keeps it busy.
        #[serde(default)]
        busy: bool,
    },
    Spawned {
        session: String,
        provider: Provider,
        model: Option<String>,
        effort: Option<String>,
    },
    Forked {
        session: String,
        /// The session it copies.
        from: String,
        provider: Provider,
        /// The last turn it keeps, by number and as an address.
        turn: usize,
        turn_id: String,
        /// What the copy lacks or had to repair.
        #[serde(default)]
        repairs: Vec<String>,
    },
    Sent {
        session: String,
        action: SendAction,
    },
    Waited(WaitReport),
    Answered {
        session: String,
        request: String,
    },
    Stopped {
        session: String,
        /// When the host is ended if the CLI ignores the interrupt.
        escalate_after_ms: u64,
        /// A turn, a question or background work was running and was interrupted; false when nothing was.
        #[serde(default)]
        interrupted: bool,
    },
    Closed {
        sessions: Vec<String>,
    },
    Archived {
        sessions: Vec<String>,
        /// False when they were brought back.
        archived: bool,
    },
    Listing(Listing),
    /// A watch is live: every later line is one of its sessions'.
    Watching {
        sessions: Vec<String>,
    },
    Watch(WatchLine),
    Error {
        message: String,
        code: i32,
    },
}

impl Response {
    pub fn error(message: impl Into<String>) -> Response {
        Response::Error {
            message: message.into(),
            code: code::ERROR,
        }
    }

    /// The exit code `ccm session` leaves with after this response.
    pub fn exit_code(&self) -> i32 {
        match self {
            Response::Waited(report) => report.code,
            Response::Error { code, .. } => *code,
            _ => code::DONE,
        }
    }
}

/// What a `send` did, by provider and by whether a turn was running.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SendAction {
    /// No turn ran: the prompt starts one.
    Started,
    /// The session was cold: its CLI resumes it by id, then runs the prompt.
    Resumed,
    /// Waits until the running turn ends, then runs as its own (Claude, Codex, OpenCode).
    Queued,
    /// Joins the running turn at its next model step (Agy always; Codex and OpenCode with `--now`).
    Steered,
    /// The running turn was stopped so the prompt runs next (Claude with `--now`).
    Interrupted,
}

impl SendAction {
    /// The send mode that does this mid-turn; a prompt that starts a turn goes as any send does.
    pub fn mode(self) -> SendMode {
        match self {
            SendAction::Steered => SendMode::Steer,
            SendAction::Interrupted => SendMode::Interrupt,
            SendAction::Started | SendAction::Resumed | SendAction::Queued => SendMode::Queue,
        }
    }
}

/// Where a session is, as `ls`, `wait` and the journal name it.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Sorted first in `ls`: someone must answer.
    AwaitingInput,
    Failed,
    Starting,
    Running,
    BackgroundWork,
    Idle,
    #[default]
    Cold,
}

impl State {
    /// A CLI is (or should be) running for it.
    pub fn warm(self) -> bool {
        self != State::Cold
    }

    /// The host must stay: its turn, question or background work dies with the CLI.
    pub fn busy(self) -> bool {
        matches!(
            self,
            State::Starting | State::Running | State::AwaitingInput | State::BackgroundWork
        )
    }
}

/// Why `wait` woke for a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wake {
    /// Its turn ended (or it was already done); background work may run on.
    Done,
    Question,
    Note,
    Failed,
    HostDied,
    Quiet,
    Timeout,
    /// Not woken: `--all` still waits on it.
    Pending,
}

impl Wake {
    pub fn code(self) -> i32 {
        match self {
            Wake::Done | Wake::Pending => code::DONE,
            Wake::Question | Wake::Note => code::INPUT,
            Wake::Failed | Wake::HostDied => code::FAILED,
            Wake::Quiet | Wake::Timeout => code::QUIET,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WaitReport {
    pub code: i32,
    pub sessions: Vec<SessionReport>,
}

/// One session in a `wait` report.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionReport {
    pub session: String,
    pub provider: Provider,
    pub state: State,
    pub wake: Wake,
    /// Read from the saved prompt with `--from <turn>`, or use `--tail` when its turn is unknown.
    pub read: String,
    pub failure: Option<String>,
    pub card: Option<CardView>,
    #[serde(default)]
    pub notes: Vec<NoteView>,
    /// Background commands still running after the turn.
    pub background: u32,
    /// How long the running turn has been silent, for a quiet wake.
    pub silent_ms: Option<u64>,
    pub open_tool: Option<String>,
}

/// A question or permission the CLI is parked on, as text an agent can answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardView {
    /// What `ccm session answer <id> <request>` names.
    pub request: String,
    pub kind: String,
    pub text: String,
    pub options: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteView {
    pub text: String,
    #[serde(default)]
    pub questions: Vec<AsyncQuestion>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Listing {
    pub sessions: Vec<Row>,
    /// A client can trust the host filter even when a failed turn has no RSS reading.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub live_only: bool,
    /// Matches beyond the requested limit, and those the client is too old to read.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub omitted: usize,
    /// Every warm session's process-group footprint, summed.
    pub worker_bytes: u64,
    /// Free space where the state dir lives.
    pub free_disk_bytes: Option<u64>,
    /// The daemon was not running: rows come from the journal, and none is warm.
    #[serde(default)]
    pub offline: bool,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

impl LsSpec {
    pub(crate) fn truncate<T>(self, matches: &mut Vec<T>) -> usize {
        let total = matches.len();
        if let Some(limit) = self.limit {
            matches.truncate(limit);
        }
        total - matches.len()
    }
}

/// One `ls` row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub session: String,
    pub parent: Option<String>,
    pub provider: Provider,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub state: State,
    /// How long it has been in `state`.
    pub elapsed_ms: u64,
    pub step: Option<String>,
    pub background: u32,
    pub rss_bytes: Option<u64>,
    pub cwd: String,
    pub branch: Option<String>,
}

/// One line of `watch`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchLine {
    pub at_ms: u64,
    pub session: String,
    pub kind: WatchKind,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchKind {
    State,
    Tool,
    Step,
    Reply,
    Note,
    Card,
}

/// Encodes one line (no newline).
pub fn line<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|err| {
        serde_json::to_string(&Response::error(format!(
            "could not encode a response: {err}"
        )))
        .unwrap_or_default()
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn a_daemon_that_names_no_line_speaks_the_last_one_before_it_was_said() {
        let hello = |line: &str| {
            let raw = format!(r#"{{"type":"hello","build":"b","retiring":false{line}}}"#);
            match serde_json::from_str(&raw).unwrap() {
                Response::Hello { line, .. } => line,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!((hello(""), hello(r#","line":4"#)), (3, 4));
        assert!(
            OPENCODE_LINE > unsaid_line(),
            "such a daemon can't read OpenCode's name"
        );
    }

    #[test]
    fn ls_remains_an_additive_line_request() {
        #[derive(Debug, Deserialize, PartialEq)]
        #[serde(tag = "op", rename_all = "snake_case")]
        enum Legacy {
            Ls,
        }

        assert_eq!(
            serde_json::from_str::<Request>(r#"{"op":"ls"}"#).unwrap(),
            Request::Ls(Default::default())
        );
        let request = Request::Ls(LsSpec {
            live: true,
            limit: Some(0),
        });
        assert_eq!(
            serde_json::from_str::<Legacy>(&line(&request)).unwrap(),
            Legacy::Ls
        );
    }
}
