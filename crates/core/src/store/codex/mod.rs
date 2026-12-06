//! Codex CLI sessions, read-only: one `rollout-<local time>-<uuid>.jsonl` per thread under
//! `<codex>/sessions/YYYY/MM/DD/`, and thread names in `<codex>/session_index.jsonl`. The SQLite databases and
//! `history.jsonl` beside them are never opened.
//!
//! Finding rollouts and telling a session from a spawned agent lives in `index`; reading one rollout into the
//! reader's `Doc` and the facts its rows need in `read`.

mod index;
mod read;

use std::path::{Path, PathBuf};

use uuid::Uuid;

pub use index::{index, spawn_calls, titles, Index, Rollout};
pub use read::{read, AgentMeta, CallInfo, Completion, Meta, Reading, TurnInfo, Usage};

/// `<codex>/sessions`, where rollouts are filed by local date.
pub fn sessions_dir(root: &Path) -> PathBuf {
    root.join("sessions")
}

/// The thread id ending a rollout's file name: `rollout-2026-12-07T03-34-44-<uuid>.jsonl`.
pub fn rollout_id(path: &Path) -> Option<Uuid> {
    let name = path.file_name()?.to_str()?;
    let stem = name.strip_prefix("rollout-")?.strip_suffix(".jsonl")?;
    Uuid::parse_str(stem.get(stem.len().checked_sub(36)?..)?).ok()
}

/// The Codex root a rollout is filed under: `<root>/sessions/YYYY/MM/DD/<rollout>`.
pub fn root_of(rollout: &Path) -> Option<PathBuf> {
    let sessions = rollout.ancestors().nth(4)?;
    (sessions.file_name()? == "sessions").then(|| sessions.parent().map(Path::to_path_buf)).flatten()
}

/// `file:///work` as `/work`; Codex writes item paths and directories as URLs.
fn file_path(s: &str) -> String {
    s.strip_prefix("file://").unwrap_or(s).to_string()
}

#[cfg(test)]
mod tests;

#[cfg(any(test, feature = "testkit"))]
pub mod testkit;
