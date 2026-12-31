//! This Mac's automations as the desktop reads them: what each is scheduled to do, its runs and their output.
use serde::{Deserialize, Serialize};

use super::Event;
use crate::SessionId;

/// One reading of `automations.json` and the histories beside it, ordered by id.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutomationsDoc {
    pub automations: Vec<AutomationView>,
    pub error: Option<String>,
}

impl AutomationsDoc {
    pub fn get(&self, id: &str) -> Option<&AutomationView> {
        self.automations.iter().find(|a| a.id == id)
    }
}

/// An automation, whose id is its workspace's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutomationView {
    pub id: String,
    pub enabled: bool,
    /// The configuration in force; none before the first `ccm automation apply`.
    pub applied: Option<AppliedView>,
    pub ever_enabled: bool,
    /// `automation.toml` no longer says what was applied.
    pub unapplied_edits: bool,
    pub next_ms: Option<i64>,
    pub last_success_ms: Option<i64>,
    /// Its schedule has gone past `stale_after` with no success.
    pub stale: bool,
    /// Its consumed mark is ahead of the clock, so nothing is claimed.
    pub clock_error: bool,
    pub active: Option<RunView>,
    /// The newest settled run.
    pub latest: Option<RunView>,
    /// Failures and findings nobody opened yet, oldest first.
    pub unresolved: Vec<RunView>,
    /// Why its history cannot be read; what this says of its runs is then what was last read of them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history_error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppliedView {
    pub command: Vec<String>,
    /// The schedule in a few words, and in one sentence each.
    pub brief: String,
    pub schedule: Vec<String>,
    pub skips_missed: bool,
    pub max_lateness_ms: Option<i64>,
    pub cancels_previous: bool,
    pub timeout_ms: i64,
    pub retries: u32,
    pub retry_delay_ms: i64,
    pub stale_after_ms: Option<i64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    #[default]
    Pending,
    Running,
    /// A session of it asks the user something.
    Waiting,
    Settling,
    /// Failed, with another attempt due.
    Retrying,
    Canceling,
    Quiet,
    Attention,
    Failed,
    Canceled,
    /// Its slot passed unclaimed.
    Missed,
    /// Another run was still going.
    Skipped,
}

impl RunStatus {
    pub fn settled(self) -> bool {
        use RunStatus::*;
        matches!(self, Quiet | Attention | Failed | Canceled | Missed | Skipped)
    }

    pub fn label(self) -> &'static str {
        match self {
            RunStatus::Pending => "pending",
            RunStatus::Running => "running",
            RunStatus::Waiting => "waiting",
            RunStatus::Settling => "settling",
            RunStatus::Retrying => "retrying",
            RunStatus::Canceling => "canceling",
            RunStatus::Quiet => "quiet",
            RunStatus::Attention => "attention",
            RunStatus::Failed => "failed",
            RunStatus::Canceled => "canceled",
            RunStatus::Missed => "missed",
            RunStatus::Skipped => "skipped",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunView {
    pub id: String,
    pub number: u64,
    pub status: RunStatus,
    /// When its slot was due; none for a run started by hand.
    pub slot_ms: Option<i64>,
    pub slot: Option<String>,
    /// When it last changed.
    pub at_ms: i64,
    pub retry_ms: Option<i64>,
    /// A cancel that has not ended its processes.
    pub stuck_cancel: bool,
    /// Oldest first; none for a slot that never ran.
    pub attempts: Vec<AttemptView>,
}

impl RunView {
    /// When it was due, or began if it was started by hand.
    pub fn due_ms(&self) -> i64 {
        self.slot_ms.or_else(|| self.attempts.first()?.started_ms).unwrap_or(self.at_ms)
    }

    pub fn attempt(&self, number: u32) -> Option<&AttemptView> {
        self.attempts.iter().find(|a| a.number == number)
    }

    pub fn last_attempt(&self) -> Option<&AttemptView> {
        self.attempts.last()
    }

    /// What its last attempt says of itself: its report, else why it ended.
    pub fn says(&self) -> Option<&str> {
        self.last_attempt()?.says()
    }

    pub fn sessions(&self) -> impl Iterator<Item = &SessionId> {
        self.attempts.iter().flat_map(|a| &a.sessions)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AttemptView {
    pub number: u32,
    pub started_ms: Option<i64>,
    pub ended_ms: Option<i64>,
    pub status: RunStatus,
    /// The script's last report.
    pub summary: Option<String>,
    /// Why it failed when no report says so: `exit 128`, `timeout`.
    pub reason: Option<String>,
    pub sessions: Vec<SessionId>,
}

impl AttemptView {
    pub fn says(&self) -> Option<&str> {
        self.summary.as_deref().or(self.reason.as_deref())
    }
}

/// The automation a session belongs to, by working in its workspace or by being started by one of its runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionAutomation {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<SessionRun>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRun {
    pub id: String,
    pub number: u64,
    pub attempt: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum AutomationsCommand {
    /// Answered by `Event::Automations`, which also comes on its own whenever one changes.
    Load,
    /// Answered by `Event::AutomationAction` under the same `ask`. Never sent twice.
    Act { ask: u64, action: AutomationAction },
    /// Answered by `Event::AutomationRuns`.
    Runs { automation: String, wanted: RunsWanted },
    /// The output of an attempt from byte `from` on, answered by one `Event::AutomationLog` as soon as there is any or
    /// the attempt is over. A `view` holds one such ask: another replaces it, and none ends it.
    Log { view: u64, follow: Option<LogAt> },
}

/// The answer to the action asked under `ask` when it cannot run, so whoever asked stops waiting.
pub fn refused(ask: u64, why: &str) -> Event {
    Event::AutomationAction { ask, outcome: AutomationOutcome::Failed { error: why.to_owned() } }
}

impl AutomationsCommand {
    /// `refused` for an action; a read has no answer to give up on.
    pub fn refusal(&self, why: &str) -> Option<Event> {
        let Self::Act { ask, .. } = self else { return None };
        Some(refused(*ask, why))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "act", rename_all = "snake_case")]
pub enum AutomationAction {
    /// Starts scheduling, and accepts the clock as it is after a clock error.
    Enable {
        automation: String,
    },
    Pause {
        automation: String,
    },
    Run {
        automation: String,
        slot: Option<String>,
    },
    Cancel {
        run: String,
    },
    /// The user opened `run`: its failure or finding no longer needs them.
    Open {
        automation: String,
        run: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum AutomationOutcome {
    Done,
    Started { run: String },
    Failed { error: String },
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "wanted", rename_all = "snake_case")]
pub enum RunsWanted {
    /// The newest runs, or those numbered under `before`.
    Page {
        before: Option<u64>,
    },
    One {
        run: String,
    },
}

/// Runs, newest first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunsPage {
    pub automation: String,
    pub wanted: RunsWanted,
    pub runs: Vec<RunView>,
    /// Older ones follow.
    pub more: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Where in an attempt's output a read starts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogAt {
    pub automation: String,
    pub run: String,
    pub attempt: u32,
    pub from: u64,
}

/// Whole lines of an attempt's output, each `<UTC time> <stream> <text>`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogChunk {
    pub view: u64,
    pub at: LogAt,
    pub text: String,
    /// Where the next read starts.
    pub next: u64,
    /// More can still come.
    pub live: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
