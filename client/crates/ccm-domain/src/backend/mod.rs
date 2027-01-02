//! What the UI asks of a backend and what it hears back: coarse, serializable data, so the same shapes serve the real
//! store, the tests and any later transport. One `Command` may answer with several `Event`s, in order; a
//! command that fails answers `Event::Failed` naming it.

pub mod automations;
pub mod chat;
pub mod composer;
pub mod find;
pub mod machine;
pub use machine::*;
pub mod meta;
pub mod preview;
pub mod projects;
pub mod request;
pub mod run;
pub mod settings;
pub mod shim;
pub mod status;
pub mod title;
pub mod todos;
pub use todos::{TodoCommand, TodoDoneBy, TodoOutcome, TodosDoc};
pub mod transcript;
pub mod wire;

use serde::{Deserialize, Serialize};

use crate::session::{Provider, SessionId, SessionRow};

pub use automations::{AutomationsCommand, AutomationsDoc};
pub use chat::{ChatCommand, ChatEnvelope, ChatEvent};
pub use composer::{ComposerCommand, ComposerDoc, StashAttachment, StashEntry};
pub use find::{FindHit, FindPage};
pub use meta::{MetaCommand, MetaDoc};
pub use preview::MessagePreview;
pub use projects::{ProjectAction, ProjectActionOutcome, ProjectsCommand, ProjectsDoc};
pub use request::{RequestAnswer, RequestCard};
pub use settings::Config;
pub use status::StatusDoc;
pub use title::TitleFailure;
pub use transcript::{ImageSource, Transcript, TranscriptDelta, TurnImage, TurnImageKey};

/// A session with a live host (or one that just ended).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionActivity {
    pub session: SessionId,
    pub state: crate::session::SessionState,
    /// Start of the current continuous wait, in epoch milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_since_ms: Option<i64>,
    pub phase: chat::HostPhase,
    /// The host's home window key: the window that last sent to it or answered it, while one is open.
    pub window: Option<String>,
}

// Share the variant definitions so a domain addition cannot silently miss the duplex codec.
macro_rules! backend_message {
    ($name:ident, $remote:literal, $codec:ident, $tag:literal, { $($body:tt)* }) => {
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(tag = $tag, rename_all = "snake_case")]
        pub enum $name { $($body)* }

        #[derive(Serialize, Deserialize)]
        #[serde(remote = $remote, tag = "type", content = "data")]
        enum $codec { $($body)* }
    };
}

backend_message!(Command, "Command", CommandCodec, "cmd", {
    /// Discover every session (both providers), answered by `Event::Sessions`, `Event::Warnings` and `Event::Tools`. The
    /// backend also sends them on its own whenever discovery changes (a new file, a rename) and `Activity` whenever a
    /// session's state changes.
    LoadSessions,
    /// Render a session and follow it: `Event::Transcript`, then a `TranscriptDelta` per change on disk, until
    /// `CloseTranscript` for the same `view`. `branch` is a message uuid naming a rewound branch's leaf (read-only, not
    /// followed). `view` is the caller's own number, echoed on every event, so a superseded open never leaks into the next.
    /// A session `NewSession` minted with no file yet renders empty and is followed from turn 0 once its file is listed.
    OpenTranscript {
        view: u64,
        session: SessionId,
        branch: Option<String>,
    },
    CloseTranscript {
        view: u64,
    },
    /// Mint a session id for a new conversation in `cwd`; answered by `Event::SessionCreated` under the same `ask`, so
    /// only the window that asked opens it. The session runs on no provider until `ChatCommand::SetProvider` names one,
    /// and no CLI starts until the first `ChatCommand::Send` (a host is spawned lazily, never on open).
    NewSession {
        cwd: String,
        ask: u64,
    },
    /// Talk to a session's host. Every answer arrives as `Event::Chat`. `window` is the sending window's key: any open
    /// window may drive the host, and a `Send` or `Answer` makes it the host's home window.
    Chat {
        session: SessionId,
        window: String,
        command: ChatCommand,
    },
    /// Global find (`⌘⇧F`): `query` is the raw text, parsed with `find::query`; `page` counts from 0. Its
    /// `before:`/`after:` dates are local wall-clock times, which the backend converts with the UTC offset in effect on
    /// each date. Answered by `Event::FindResults`, or `Event::FindRefused` when the query has errors (it never runs then).
    GlobalFind {
        query: String,
        page: u32,
    },
    FindOnMachine { request_id:u64, query:String,page:u32, after:Option<i64>,before:Option<i64> },
    Meta(MetaCommand),
    /// Drafts and model picks (`<config>/composer.json`); answered, like every write, by `Event::Composer`.
    Composer(ComposerCommand),
    /// Read or change This Mac's project registry. Only a daemon that offers `wire::PROJECTS` takes it, and only from the
    /// desktop on its own machine.
    Projects(ProjectsCommand),
    LoadTodos,
    Todo { ask: u64, actor: TodoDoneBy, command: Box<TodoCommand> },
    /// Read or work This Mac's automations. Only a daemon that offers `wire::AUTOMATIONS` takes it, and only from the
    /// desktop on its own machine.
    Automations(AutomationsCommand),
    /// One-line previews of `messages` (message uuids) in `session`; answered by `Event::MessagePreviews` in the order
    /// asked, leaving out a message the file does not hold.
    MessagePreviews {
        session: SessionId,
        messages: Vec<String>,
    },
    /// Copy `session` up to and including `at_message` into a new session; answered by `Event::Forked` under the
    /// same `ask`, so only the window that asked takes the answer.
    Fork {
        session: SessionId,
        at_message: String,
        ask: u64,
    },
    /// Name `session` anew from its own conversation with one hostless Claude call, whichever CLI it runs on and
    /// whether or not a host runs it; answered by `Event::TitleRegenerated` under the same `ask`. Nothing is written:
    /// the caller stores the title as the session's alias. An `automatic` ask (a fork's first own turn) answers
    /// `TitleFailure::OptedOut` without reading or asking anything when Claude's own titling is switched off.
    RegenerateTitle {
        session: SessionId,
        ask: u64,
        automatic: bool,
    },
    /// Delete sessions (Claude's to its trash, Agy's permanently, Codex's and OpenCode's to their archives). A session whose host is busy
    /// is refused, not closed; an idle host is closed first. Answered by `Event::Deleted`.
    Delete {
        sessions: Vec<SessionId>,
    },
    /// The family tree around `session`; answered by `Event::Lineage`.
    Lineage {
        session: SessionId,
    },
    LoadSettings,
    PinMachine { target:String, id:String },
    SaveDevice(settings::DevicePreferences),
    SaveSessions(settings::SessionSettings),
    SaveSettings(Config),
    /// A window opened (`key` is its `label#nonce`); `window_number` is the OS window id once known.
    WindowOpened {
        key: String,
        window_number: Option<i64>,
    },
    /// The window's view takes `Event::OpenSession` from now on: a link waiting for it is delivered.
    WindowListening {
        key: String,
    },
    WindowClosed {
        key: String,
    },
    /// The window took focus: a link with no better window goes to it, and what it shows is read once it is at its bottom.
    WindowFocused {
        key: String,
    },
    /// The window lost focus (another app, window or Space took it): what it shows is no longer being read.
    WindowBlurred {
        key: String,
    },
    /// The window `key` shows `session` (or nothing), for link routing and the status file. Nothing it shows counts as
    /// read until its `WindowReading`.
    WindowShows {
        key: String,
        session: Option<SessionId>,
    },
    /// Whether window `key` shows the bottom of `session`'s newest transcript, where focus reads what lands, and how far
    /// the user has read it (epoch ms). Only a daemon that offers `wire::READ_AT_BOTTOM` takes it.
    WindowReading {
        key: String,
        session: SessionId,
        at_bottom: bool,
        seen_ms: i64,
    },
    /// Re-homes live hosts in `sessions` to the open window `key` after an update restart so status badges stay mapped.
    ClaimHosts {
        key: String,
        sessions: Vec<SessionId>,
    },
    /// A URL the OS handed the app; answered by `Event::OpenSession` naming the window to show it in, or
    /// `Event::LinkRefused`.
    OpenUrl {
        url: String,
    },
    /// Open a folder in Zed (`zed -n <dir>`); a failure answers `Event::Failed`.
    OpenInZed {
        dir: String,
    },
    ListDirs { path: String },
    /// Device-local composer attachment. Never forwarded to a remote session.
    ReadAttachment { path: String },
    /// Writes a draft's or stashed prompt's image bytes under `<config>/stash-attachments/<blob>`.
    WriteStashBlob { blob: String, image: chat::ImageAttachment },
    /// Reads a draft's or stashed prompt's image bytes from `<config>/stash-attachments/<blob>`.
    ReadStashBlob { blob: String },
    /// A transcript file on the session's machine.
    ReadImage {
        path: String,
    },
    /// A transcript image scoped to one reply block on the session's machine (archived and versioned per turn).
    ReadTurnImage {
        key: TurnImageKey,
    },
    /// Fetch `provider`'s account limits (every provider's for `None`) on threads of their own; each answers
    /// `Event::Usage`, and a provider already being fetched is not asked twice.
    RefreshUsage {
        provider: Option<Provider>,
    },
    /// The user chose `provider` for a session still to be made. A CLI that lists its models only from a background
    /// service (OpenCode's) may start that for them, unless a list is known; answered by `Event::ProviderInfo`. Only a
    /// daemon that offers `wire::OPENCODE` takes it.
    ChooseProvider {
        provider: Provider,
    },
});

backend_message!(Event, "Event", EventCodec, "event", {
    Machine(MachineSnapshot),
    MachineEvent { machine:MachineId, operation:Option<wire::Operation>, payload:Box<wire::WireEvent> },
    DirListing { path:String, listing:Result<DirListing,String> },
    AttachmentRead { path:String, read:Result<chat::ImageAttachment,String> },
    /// A stashed prompt's attachment bytes, or why they could not be read (`not_found`, `not_image`, `too_large`).
    StashBlobRead { blob: String, read: Result<chat::ImageAttachment, String> },
    MachineFind { request_id:u64, result:Result<FindPage,Vec<String>> },
    /// The connection's first authoritative documents and snapshots follow this boundary.
    Reattached { epoch_changed:bool },
    /// The whole session list, most recently changed first.
    Sessions(Vec<SessionRow>),
    /// Which sessions have a live host and what each is doing; sent whenever one changes.
    Activity(Vec<SessionActivity>),
    /// Discovery's non-fatal warnings (an unreadable file, a root that failed while another worked).
    Warnings(Vec<String>),
    /// Every tool the listed sessions called and how often, most used first: global find's `tool:` suggestions. Sent
    /// with the list when it changed (a `LoadSessions` always answers it).
    Tools {
        tools: Vec<(String, u64)>,
    },
    Transcript {
        view: u64,
        transcript: Transcript,
    },
    TranscriptDelta {
        view: u64,
        delta: TranscriptDelta,
    },
    /// `view` never opened: its session is not listed, or its file could not be read.
    TranscriptFailed {
        view: u64,
        error: String,
    },
    SessionCreated {
        session: SessionId,
        cwd: String,
        /// The git branch checked out in `cwd` (a short sha when detached), for the start screen.
        #[serde(default)]
        branch: Option<String>,
        /// The `NewSession` ask this answers.
        #[serde(default)]
        ask: u64,
    },
    Chat(ChatEnvelope),
    /// The CLI named the session anew (agy's `session/new` mints its own id): every later event says `to`, and a window
    /// showing `from` shows `to`.
    SessionRekeyed {
        from: SessionId,
        to: SessionId,
    },
    FindResults(FindPage),
    FindRefused {
        errors: Vec<String>,
    },
    /// The stored meta after any write (every window's), ordered by `rev`: newest wins.
    Meta {
        rev: u64,
        doc: MetaDoc,
    },
    /// The stored drafts and picks after any write (every window's), ordered by `rev`: newest wins.
    Composer {
        rev: u64,
        doc: ComposerDoc,
    },
    /// The project registry as last read, whenever it changes, from this app or another process.
    Projects(ProjectsDoc),
    Todos(TodosDoc),
    TodoResult { ask: u64, outcome: TodoOutcome },
    /// The answer to a `ProjectsCommand::Act`, to the connection that asked.
    ProjectAction {
        ask: u64,
        outcome: ProjectActionOutcome,
    },
    /// The automations as last read, whenever one changes.
    Automations(AutomationsDoc),
    /// The answer to an `AutomationsCommand::Act`, to the connection that asked.
    AutomationAction {
        ask: u64,
        outcome: automations::AutomationOutcome,
    },
    AutomationRuns(automations::RunsPage),
    AutomationLog(automations::LogChunk),
    MessagePreviews {
        session: SessionId,
        previews: Vec<MessagePreview>,
    },
    /// A fork's answer: the session it made, or why it failed.
    Forked {
        from: SessionId,
        ask: u64,
        made: Result<SessionId, String>,
    },
    /// A `RegenerateTitle`'s answer: the new title, or why there is none.
    TitleRegenerated {
        session: SessionId,
        ask: u64,
        title: Result<String, title::TitleFailure>,
    },
    /// A `Delete`'s answer: every session it asked for appears once, in `sessions` or in `refused`, which is how a
    /// window tells its own delete's answer from another's.
    Deleted {
        sessions: Vec<SessionId>,
        refused: Vec<(SessionId, String)>,
        warnings: Vec<String>,
    },
    Lineage {
        session: SessionId,
        nodes: Vec<crate::lineage::LineageNode>,
    },
    Settings(Config),
    /// The program a new session of `provider` (Antigravity, Codex or OpenCode, whose binary Settings names) would run under the
    /// stored settings (its path), or why none would; sent for each with every `Settings` a load or save answers.
    Program {
        provider: Provider,
        found: Result<String, String>,
    },
    /// What a provider's CLI offers changed in the cache (a host said so, or a probe asked it before any send): every
    /// session standing in with its provider's info shows it.
    ProviderInfo {
        info: chat::ChatInfo,
    },
    /// Show `session` in window `window` (a window key), or in a new window when `None`.
    OpenSession {
        window: Option<String>,
        session: SessionId,
    },
    LinkRefused {
        url: String,
        reason: String,
    },
    /// An image file's bytes, or why there are none (`not_found`, `not_image`, `too_large`).
    ImageRead {
        path: String,
        read: Result<chat::ImageAttachment, String>,
    },
    /// A turn-scoped transcript image's bytes and snapshot status, or why there are none.
    TurnImageRead {
        key: TurnImageKey,
        read: Result<TurnImage, String>,
    },
    /// Where fetching `provider`'s account limits stands, sent to every window.
    Usage {
        provider: Provider,
        update: crate::usage::UsageUpdate,
    },
    /// A command failed; `what` names it (`load sessions`, `fork`, `open in zed`) and `error` says why.
    Failed {
        what: String,
        error: String,
    },
});

#[cfg(test)]
mod tests;
