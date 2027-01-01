//! Codex CLI sessions, read-only: one `rollout-<local time>-<uuid>.jsonl` per thread under
//! `<codex>/sessions/YYYY/MM/DD/` (an archived one flat under `<codex>/archived_sessions/`), and thread names in
//! `<codex>/session_index.jsonl`. The SQLite databases and `history.jsonl` beside them are never opened.
//!
//! Finding rollouts and telling a session from a spawned agent lives in `index`; reading one rollout into the
//! reader's `Doc` and the facts its rows need in `read`, with the answers to secret questions redacted by `secret`; the
//! app's rows in `discover`; the app's transcript, find and previews in `transcript`.

pub(crate) mod discover;
mod content;
mod index;
mod meta;
mod previews;
mod read;
pub mod results;
mod secret;
pub mod transcript;

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use uuid::Uuid;

pub use index::{index, spawn_calls, titles, Index, Rollout};
pub use meta::{head_meta, AgentMeta, HistoryBase, Meta};
pub use read::{read, read_until, spawn_input, Reading, TurnInfo};
pub use secret::REDACTED;

/// Codex's question its turn does not wait on. The app-server and the rollout repeat the call as an agent message of the
/// same id, whose text lists the options.
pub const ASK_ASYNC: &str = "request_user_input_async";
/// A message to the user mid-turn, likewise repeated as an agent message of the call's id.
const MESSAGE_ASYNC: &str = "send_message_to_user_async";

/// The questions an agent message item repeats from an `ASK_ASYNC` call, as that call's input; none for a plain message.
pub fn ask_input(item: &Value) -> Option<Value> {
    let questions = item.get("questions").filter(|q| q.as_array().is_some_and(|q| !q.is_empty()))?;
    (item.get("delivery").and_then(Value::as_str) == Some("async")).then(|| json!({ "questions": questions }))
}

/// The request fields shared by a rollout's web.search extension and the app-server's webSearch item.
pub fn web_input(item: &Value) -> Value {
    let present = |v: &Value| !v.is_null() && v.as_str().is_none_or(|s| !s.trim().is_empty());
    let mut input = json!({});
    for key in ["action", "query", "queries", "url", "pattern"] {
        if present(&item[key]) {
            input[key] = item[key].clone();
        }
    }
    if let Some(fields) = input.get_mut("action").and_then(Value::as_object_mut) {
        // Keep the query at the top level for session readers when Codex repeats it inside the action.
        fields.retain(|key, value| present(value) && (key != "query" || value != &item["query"]));
    }
    input
}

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

/// `<codex>/archived_sessions`, where `thread/archive` moves a rollout, flat.
pub fn archived_dir(root: &Path) -> PathBuf {
    root.join("archived_sessions")
}

/// The Codex root a rollout is filed under: `<root>/sessions/YYYY/MM/DD/<rollout>`.
pub fn root_of(rollout: &Path) -> Option<PathBuf> {
    let sessions = rollout.ancestors().nth(4)?;
    (sessions.file_name()? == "sessions").then(|| sessions.parent().map(Path::to_path_buf)).flatten()
}

/// The Codex root a rollout lies under, listed or archived.
pub fn home_of(rollout: &Path) -> Option<PathBuf> {
    let archived = rollout.parent().filter(|d| d.file_name().is_some_and(|n| n == "archived_sessions"));
    root_of(rollout).or_else(|| archived?.parent().map(Path::to_path_buf))
}

/// `file:///work` as `/work`; Codex writes item paths and directories as URLs.
fn file_path(s: &str) -> String {
    s.strip_prefix("file://").unwrap_or(s).to_string()
}

#[cfg(test)]
mod app_tests;
#[cfg(test)]
mod secret_tests;
#[cfg(test)]
mod tests;

#[cfg(any(test, feature = "testkit"))]
pub mod testkit;
