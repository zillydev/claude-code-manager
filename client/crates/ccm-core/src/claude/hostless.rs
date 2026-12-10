//! One `claude -p` that answers control requests and runs no session: `--no-session-persistence` and no `--session-id`
//! or `--resume`, so it writes no session file and no host's session hears of it. It exits on stdin's end, which
//! `ask_once` holds open until the answer is in. The probe and a regenerated title both ask through it.

use std::time::Duration;

use serde_json::Value;

use super::{driver, wire};
use crate::driver::DriverSpec;
use crate::process::{AskError, Heard, ask_once};
use crate::util::str_at;

/// Writes `lines` to the CLI `spec` names and hands `answer` what it says until it decides; `within` bounds the whole
/// run. It runs in `spec.cwd`, else the temp folder: Claude's own folder is missing until Claude first runs, and a
/// missing cwd would fail the spawn as if Claude were.
pub(super) fn ask<T>(
    spec: &DriverSpec,
    lines: &[String],
    within: Duration,
    answer: impl FnMut(Heard<'_>) -> Option<Result<T, String>>,
) -> Result<T, AskError> {
    let mut command = driver::command(spec, wire::hostless_args());
    if !spec.cwd.is_dir() {
        command.current_dir(std::env::temp_dir());
    }
    ask_once(command, lines, within, answer)
}

/// A control request's answer.
pub(super) struct Answer {
    pub(super) request_id: String,
    /// Its `response` (`Null` when a success carries none), or the error it was refused with (empty when unsaid).
    pub(super) said: Result<Value, String>,
}

/// The answer `line` is, if it is one; any other line (one not JSON included) is passed over.
pub(super) fn answer(line: &str) -> Option<Answer> {
    let line: Value = serde_json::from_str(line).ok()?;
    let response = line.get("response").filter(|_| str_at(&line, "type") == Some("control_response"))?;
    let request_id = str_at(response, "request_id")?.to_owned();
    let said = if str_at(response, "subtype") == Some("success") {
        Ok(response.get("response").cloned().unwrap_or(Value::Null))
    } else {
        Err(str_at(response, "error").unwrap_or_default().to_owned())
    };
    Some(Answer { request_id, said })
}
