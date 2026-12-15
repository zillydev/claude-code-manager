//! The work a live session runs in the background (shells, subagents, timers, workflows), as its host's driver names it:
//! the dock's chip and panel draw these, and `Activity.background` stays their aggregate count.

use serde::{Deserialize, Serialize};

/// The `ChatEvent::Refused::what` of a `ChatCommand::StopTask` that never reached a task, so a window drops its
/// `Stopping…`.
pub const STOP_TASK: &str = "stop task";

/// One task running in the background of a live session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundTask {
    /// The CLI's own id: Claude's `task_id`, Agy's `<trajectory>/task-N` or child conversation id.
    pub id: String,
    pub kind: BackgroundTaskKind,
    pub title: String,
    /// The literal command, a timer's prompt, or a subagent's type and latest progress.
    #[serde(default)]
    pub detail: Option<String>,
    /// When it started, epoch ms.
    #[serde(default)]
    pub started_at_ms: Option<i64>,
    #[serde(default)]
    pub relation: BackgroundTaskRelation,
    /// The CLI stops this one task alone (Claude's `stop_task`); Agy can only cancel its whole tree.
    #[serde(default)]
    pub can_stop: bool,
    #[serde(default)]
    pub tool_use_id: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundTaskKind {
    Shell,
    Subagent,
    Timer,
    Workflow,
    #[default]
    Other,
}

/// How the task stands to the turn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundTaskRelation {
    /// Runs on its own; the turn neither waits for it nor ends it.
    #[default]
    Running,
    /// The open turn waits for it (Agy's non-daemon command, its live subagent).
    Waiting,
    /// A long-lived process the turn never waits for (Agy's `is_daemon`).
    Daemon,
}
