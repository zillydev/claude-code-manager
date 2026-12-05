//! Asking Claude what it offers before any of its sessions runs: a `claude -p` that answers `initialize` and exits on
//! stdin's end, with `--no-session-persistence` and no `--session-id`, so it runs no model turn and writes no file.

use std::time::Duration;

use ccm_domain::backend::chat::ChatInfo;
use serde_json::Value;

use super::{driver, info, wire};
use crate::driver::{DriverError, DriverSpec};
use crate::process::{Heard, ask_once};
use crate::util::str_at;

/// The request id of the probe's `initialize`.
const ASK: &str = "ccm-probe";

/// What `initialize` says of the CLI `spec` names, run in `spec.cwd`; `within` bounds the whole run.
pub fn probe(spec: &DriverSpec, within: Duration) -> Result<ChatInfo, DriverError> {
    let asked = ask_once(driver::command(spec, wire::probe_args()), &[wire::initialize(ASK)], within, |heard| match heard {
        Heard::Line(line) => answer(line),
        Heard::End { .. } => None,
    });
    asked.map_err(|why| DriverError::Spawn(format!("{}: {why}", spec.program.display())))
}

/// The answer to `ASK`, if `line` is it; any other line (one not JSON included) is passed over.
fn answer(line: &str) -> Option<Result<ChatInfo, String>> {
    let line: Value = serde_json::from_str(line).ok()?;
    let response = line.get("response").filter(|_| str_at(&line, "type") == Some("control_response"))?;
    if str_at(response, "request_id") != Some(ASK) {
        return None;
    }
    Some(match str_at(response, "subtype") {
        Some("success") => {
            response.get("response").and_then(info::from_initialize).ok_or_else(|| "its initialize answer names no version".to_owned())
        }
        _ => Err(str_at(response, "error").unwrap_or("it refused initialize").to_owned()),
    })
}
