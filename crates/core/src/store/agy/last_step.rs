//! Whose move a conversation's newest step leaves it, and what `agy`'s API error steps say about that.

use chrono::{DateTime, Utc};
use rusqlite::Connection;

use super::proto::Message;
use super::{step_of, tool_name, DbStep, Progress, StepKind, STEP_COLUMNS};
use crate::session::event::USER_BLOCKING_TOOLS;

/// The text of an API error step's payload.
pub(super) fn api_error_of(step: &Message<'_>) -> Option<String> {
    step.message(24)?.message(3)?.str(2).filter(|e| !e.is_empty()).map(str::to_string)
}

/// Whether an API error is an attempt `agy` tries again; the one that ends a turn names its status instead
/// (`RESOURCE_EXHAUSTED (code 429): …`).
pub(super) fn will_retry(error: &str) -> bool {
    error.starts_with("API error (attempt ")
}

/// How an API error leaves its turn: its row and line read done either way, so the text says it.
pub(super) fn api_error_progress(error: Option<&str>) -> Progress {
    if error.is_none_or(will_retry) { Progress::Pending } else { Progress::Error }
}

/// The newest step of the conversation, reduced to what decides whose move it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastStep {
    pub kind: StepKind,
    pub progress: Progress,
    /// A planner's calls, or the one call a tool result answers.
    pub tools: Vec<String>,
    pub at: Option<DateTime<Utc>>,
}

impl LastStep {
    /// Whether this step, being the newest, leaves the move with the user: a reply with nothing
    /// left to run, a question put to them, an error that ended the turn, or anything they canceled.
    pub fn hands_turn_to_user(&self) -> bool {
        let asks_user = || self.tools.iter().any(|t| USER_BLOCKING_TOOLS.contains(&tool_name(t)));
        match (self.kind, self.progress) {
            (_, Progress::Canceled) => true,
            (StepKind::Planner | StepKind::ApiError, Progress::Error) => true,
            (StepKind::Planner, Progress::Done) => self.tools.is_empty() || asks_user(),
            (StepKind::ToolResult, Progress::Pending) => asks_user(),
            _ => false,
        }
    }

    fn of_db(step: &DbStep) -> LastStep {
        let tools = match step.kind() {
            StepKind::Planner => step.calls.iter().map(|c| c.name.clone()).collect(),
            _ => step.call.iter().map(|c| c.name.clone()).collect(),
        };
        let progress = match step.kind() {
            StepKind::ApiError => api_error_progress(step.error.as_deref()),
            _ => Progress::of_db(step.status),
        };
        LastStep {
            kind: step.kind(),
            progress,
            tools,
            at: step.completed_at.or(step.created_at),
        }
    }
}

/// The newest steps, newest first: enough to find the last one that is part of the conversation.
fn read_last_steps(conn: &Connection) -> rusqlite::Result<Vec<DbStep>> {
    let mut stmt = conn.prepare(&format!("SELECT {STEP_COLUMNS} FROM steps ORDER BY idx DESC LIMIT 8"))?;
    let rows = stmt.query_map([], step_of)?;
    rows.map(|r| r.map(|(_, step)| step)).collect()
}

/// The database's newest conversation step. A checkpoint is bookkeeping, not a move.
pub fn last_step(conn: &Connection) -> rusqlite::Result<Option<LastStep>> {
    Ok(read_last_steps(conn)?.iter().find(|s| s.kind() != StepKind::Checkpoint).map(LastStep::of_db))
}
