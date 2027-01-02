//! Persistent attachments. Operation ids belong to one connection, revisions to one daemon epoch.

use super::chat::PromptId;
use super::{Command, CommandCodec, Event, EventCodec, SessionId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const PROTOCOL: u32 = 2;

/// A daemon that decodes the stash composer commands and stash blob reads and writes.
pub const PROMPT_STASH: &str = "prompt_stash";
/// A daemon that stores the images of `ComposerCommand::SetDraft`; an older one keeps the draft's text alone.
pub const DRAFT_ATTACHMENTS: &str = "draft_attachments";
/// A daemon that decodes `Command::ClaimHosts` to re-home live hosts to restored windows after a restart.
pub const CLAIM_HOSTS: &str = "claim_hosts";
/// A daemon that gives a fork its source's tags; for one that does not, the desktop sets them.
pub const FORK_TAGS: &str = "fork_tags";

/// A daemon that answers `Command::RefreshUsage`, or a desktop that decodes `Event::Usage`.
pub const USAGE: &str = "usage";

/// A daemon that archives and serves per-turn transcript images (`ReadTurnImage` / `TurnImageRead`).
pub const MEDIA_SNAPSHOTS: &str = "media_snapshots";

/// A daemon that takes `Command::Projects`, or a desktop that decodes `Event::Projects` and `Event::ProjectAction`.
pub const PROJECTS: &str = "projects_v3";

/// Local todo subscriptions and numbered mutations.
pub const TODOS: &str = "todos_nested";

/// A daemon that takes `Command::WindowReading`, or a desktop that sends it: without it, focus alone reads a session.
pub const READ_AT_BOTTOM: &str = "read_at_bottom";

/// A daemon that takes `Command::Automations`, or a desktop that decodes its events, `SessionRow::automation` and
/// `ProjectActionOutcome::AutomationEnabled`. Both ends need it, on one machine.
pub const AUTOMATIONS: &str = "automations";

/// A daemon that takes commands naming OpenCode, or a desktop that decodes events naming it or its cards. The name alone
/// ends an older one's connection, so neither end uses it before the other declared this.
pub const OPENCODE: &str = "opencode";

/// A daemon that takes `ComposerCommand::SetCreation`.
pub const CREATIONS: &str = "composer_creations";

/// A daemon, or a session's shim, that takes `ChatCommand::CloseIdle`.
pub const CLOSE_IDLE: &str = "close_idle";

/// A daemon that takes `MetaCommand::SetArchived` and keeps `SessionMeta::archived_at_ms`, which an older one drops on its
/// next write.
pub const ARCHIVE: &str = "session_archive";

/// What this desktop decodes or sends beyond `PROTOCOL`, declared in every `Attach`.
pub fn desktop_capabilities() -> Vec<String> {
    vec![USAGE.into(), MEDIA_SNAPSHOTS.into(), PROJECTS.into(), TODOS.into(), READ_AT_BOTTOM.into(), AUTOMATIONS.into(), OPENCODE.into()]
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WireCommand(#[serde(with = "CommandCodec")] pub Command);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WireEvent(#[serde(with = "EventCodec")] pub Event);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol_min: u32,
    pub protocol_max: u32,
    pub build_id: String,
}

impl Hello {
    pub fn compatible(&self) -> bool {
        (self.protocol_min..=self.protocol_max).contains(&PROTOCOL)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Welcome {
    pub protocol: u32,
    pub machine_id: String,
    pub daemon_epoch: String,
    pub client_id: u64,
    pub home: String,
    pub os: String,
    pub build_id: String,
    pub server_now_ms: i64,
    pub capabilities: Vec<String>,
    pub config_dir: String,
    pub status_file: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Attach {
    /// The local desktop shares this machine's config directory.
    #[serde(default)]
    pub local_preferences: bool,
    pub views: Vec<(u64, SessionId, Option<String>)>,
    /// What the desktop decodes beyond `PROTOCOL` (`USAGE`); an older one sends none.
    #[serde(default)]
    pub capabilities: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
pub enum ClientFrame {
    Hello(Hello),
    Attach(Attach),
    Ping(u64),
    Barrier { op_id: u64 },
    Command { op_id: u64, command: Box<WireCommand> },
    AckReturned { session: SessionId, prompts: Vec<PromptId> },
    StopSessions { op_id: u64, sessions: Vec<SessionId> },
    Detach,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Operation {
    pub daemon_epoch: String,
    pub origin_client: u64,
    pub op_id: u64,
    pub rev: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
pub enum ServerFrame {
    Welcome(Welcome),
    Pong(u64),
    Event { operation: Option<Operation>, event: Box<WireEvent> },
    Viewed(BTreeMap<SessionId, i64>),
    Ack { op_id: u64 },
    Error { op_id: Option<u64>, message: String },
    Detached,
}

#[cfg(test)]
mod tests;
