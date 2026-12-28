//! The identity of one retry and its reconnectable script supervisor.
use serde::{Deserialize, Serialize};

pub const RUN_PROTOCOL: u32 = 1;
pub const ID: &str = "CCM_AUTOMATION_ID";
pub const RUN: &str = "CCM_AUTOMATION_RUN_ID";
pub const ATTEMPT: &str = "CCM_AUTOMATION_ATTEMPT";
pub const SLOT: &str = "CCM_AUTOMATION_SLOT";

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Attempt {
    pub automation_id: String,
    pub run_id: String,
    pub attempt: u32,
}

impl Attempt {
    pub fn from_vars(var: impl Fn(&str) -> Option<String>) -> Result<Option<Self>, String> {
        match (var(ID), var(RUN), var(ATTEMPT)) {
            (None, None, None) => Ok(None),
            (Some(automation_id), Some(run_id), Some(n)) => {
                let attempt = n.parse().ok().filter(|n| *n > 0).ok_or("invalid automation attempt")?;
                Ok(Some(Self { automation_id, run_id, attempt }))
            }
            _ => Err("incomplete automation context".into()),
        }
    }

    pub fn env(&self) -> [(String, String); 3] {
        [(ID.into(), self.automation_id.clone()), (RUN.into(), self.run_id.clone()), (ATTEMPT.into(), self.attempt.to_string())]
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub enum RunRequest {
    Attach {
        protocol: u32,
        attempt: Attempt,
    },
    SetParked(bool),
    #[cfg(debug_assertions)]
    Advance(u64),
    Cancel,
    Detach,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Receipt {
    pub attempt: Attempt,
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub timed_out: bool,
    pub error: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum RunResponse {
    Hello { protocol: u32, attempt: Attempt, parked: bool, awake_remaining_ms: u64 },
    Parked(bool),
    Canceling,
    Exited(Receipt),
}
