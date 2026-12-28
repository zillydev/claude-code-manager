//! One provider process and one daemon attachment at a time.

use super::chat::{Applied, ChatCommand, ChatEvent, ChatSnapshot, HostExit, HostPhase};
use crate::session::{Provider, SessionId, SessionState};
use serde::{Deserialize, Serialize};

pub const SHIM_PROTOCOL: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
pub enum ShimRequest {
    Attach {
        protocol_min: u32,
        protocol_max: u32,
    },
    Command {
        command: ChatCommand,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner: Option<u64>,
    },
    SyncDisk {
        seq: u64,
    },
    Detach,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShimHello {
    pub protocol: u32,
    #[serde(default)]
    pub capabilities: Vec<String>,
    pub launch_id: SessionId,
    pub canonical_id: SessionId,
    pub provider: Provider,
    pub cwd: String,
    pub pid: u32,
    pub pgid: Option<i32>,
    /// Start of the current continuous wait, in epoch milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_since_ms: Option<i64>,
    pub phase: HostPhase,
    pub state: SessionState,
    pub started_ms: i64,
    pub last_wire_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation: Option<super::run::Attempt>,
    pub parent: Option<String>,
    pub minted: bool,
    pub waiting: u32,
    #[serde(default)]
    pub turn_active: Option<bool>,
    pub answering: Option<String>,
    pub wants: Applied,
    /// Includes all buffered events. Consumers replay history before installing this snapshot.
    pub snapshot: ChatSnapshot,
    pub buffered: Vec<ChatEvent>,
    pub overflowed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data")]
pub enum ShimResponse {
    Hello(Box<ShimHello>),
    Event { event: ChatEvent },
    CommandDone { wants: Applied },
    State { state: SessionState },
    DiskSynced { seq: u64 },
    Detached,
    Exited { exit: HostExit },
    Error { message: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip<T: Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug>(frame: T) -> serde_json::Result<()> {
        assert_eq!(serde_json::from_slice::<T>(&serde_json::to_vec(&frame)?)?, frame);
        Ok(())
    }

    #[test]
    fn all_frames() -> Result<(), Box<dyn std::error::Error>> {
        for frame in [
            ShimRequest::Attach { protocol_min: 1, protocol_max: 2 },
            ShimRequest::Command { command: ChatCommand::TakeReturned, owner: Some(5) },
            ShimRequest::SyncDisk { seq: 7 },
            ShimRequest::Detach,
        ] {
            round_trip(frame)?;
        }
        let event = ChatEvent::Settings(Applied::default());
        let hello = ShimHello {
            protocol: SHIM_PROTOCOL,
            capabilities: vec![],
            launch_id: SessionId::new("launch")?,
            canonical_id: SessionId::new("thread")?,
            provider: Provider::Codex,
            cwd: "project".into(),
            pid: 10,
            pgid: Some(11),
            waiting_since_ms: None,
            phase: HostPhase::Live,
            state: SessionState::Running,
            started_ms: 1,
            last_wire_ms: 3,
            automation: None,
            parent: None,
            minted: false,
            waiting: 1,
            turn_active: Some(true),
            answering: None,
            wants: Applied::default(),
            snapshot: ChatSnapshot::default(),
            buffered: vec![event.clone()],
            overflowed: false,
        };
        let exit = HostExit { code: Some(0), stderr_tail: vec![], closed: true, at_start: false, during_turn: false, spawn_failed: false };
        for frame in [
            ShimResponse::Hello(Box::new(hello)),
            ShimResponse::Event { event },
            ShimResponse::CommandDone { wants: Applied::default() },
            ShimResponse::State { state: SessionState::AwaitingInput },
            ShimResponse::DiskSynced { seq: 7 },
            ShimResponse::Detached,
            ShimResponse::Exited { exit },
            ShimResponse::Error { message: "protocol".into() },
        ] {
            round_trip(frame)?;
        }
        Ok(())
    }
}
