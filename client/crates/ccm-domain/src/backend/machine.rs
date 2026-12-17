use super::SessionId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
pub enum MachineId {
    #[default]
    Local,
    Remote(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SessionKey {
    pub machine: MachineId,
    pub id: SessionId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MachineConfig {
    pub id: Option<String>,
    pub label: String,
    pub ssh_target: String,
    pub ccm_path: Option<String>,
    #[serde(default = "enabled")]
    pub enabled: bool,
}
fn enabled() -> bool {
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
pub enum MachineErrorKind {
    Auth,
    NoCcm,
    Incompatible,
    IdentityMismatch,
    Unreachable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
pub enum MachineStatus {
    Connecting,
    Connected {
        rtt_ms: u64,
        build_id: String,
        home: String,
        os: String,
        clock_offset_ms: i64,
        /// What its daemon's `Welcome` offered (`wire::PROMPT_STASH`, …).
        #[serde(default)]
        capabilities: Vec<String>,
    },
    Reconnecting {
        since_ms: i64,
        attempt: u32,
    },
    Offline {
        last_seen_ms: Option<i64>,
        reason: String,
    },
    Error {
        kind: MachineErrorKind,
        message: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineSnapshot {
    /// An unpinned target has no routable identity until Welcome.
    pub id: Option<MachineId>,
    pub label: String,
    pub status: MachineStatus,
    pub home: Option<String>,
    pub last_seen_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirEntry {
    pub name: String,
    pub is_git: bool,
    pub branch: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirListing {
    pub path: String,
    pub entries: Vec<DirEntry>,
    pub truncated: bool,
}
