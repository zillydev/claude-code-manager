//! Asking Claude what it offers before any of its sessions runs: a `claude -p` that answers `initialize` and
//! `get_settings` and exits on stdin's end, with `--no-session-persistence` and no `--session-id` or `--model`, so it
//! runs no model turn, writes no file, and its applied model is the one a session runs on unpicked.

use std::time::Duration;

use ccm_domain::backend::chat::ChatInfo;
use serde_json::Value;

use super::{driver, info, wire};
use crate::driver::{DriverError, DriverSpec};
use crate::process::{Heard, ask_once};
use crate::util::str_at;

/// The request ids of the probe's `initialize` and `get_settings`.
const ASK: &str = "ccm-probe";
const SETTINGS: &str = "ccm-probe-settings";

/// What `initialize` and `get_settings` say of the CLI `spec` names, run in `spec.cwd`; `within` bounds the whole run.
/// A refused or missing `get_settings` leaves the default model unknown.
pub fn probe(spec: &DriverSpec, within: Duration) -> Result<ChatInfo, DriverError> {
    let lines = [wire::initialize(ASK), wire::get_settings(SETTINGS)];
    let (mut found, mut default) = (None::<ChatInfo>, None::<Option<String>>);
    let asked = ask_once(driver::command(spec, wire::probe_args()), &lines, within, |heard| {
        match heard {
            Heard::Line(line) => match answer(line)? {
                Answer::Info(Err(why)) => return Some(Err(why)),
                Answer::Info(Ok(info)) => found = Some(info),
                Answer::Default(model) => default = Some(model),
            },
            Heard::End { .. } => return found.take().map(Ok),
        }
        let default = default.clone()?;
        found.take().map(|info| Ok(ChatInfo { default_model: default, ..info }))
    });
    asked.map_err(|why| DriverError::Spawn(format!("{}: {why}", spec.program.display())))
}

enum Answer {
    Info(Result<ChatInfo, String>),
    Default(Option<String>),
}

/// The answer to `ASK` or `SETTINGS`, if `line` is one; any other line (one not JSON included) is passed over.
fn answer(line: &str) -> Option<Answer> {
    let line: Value = serde_json::from_str(line).ok()?;
    let response = line.get("response").filter(|_| str_at(&line, "type") == Some("control_response"))?;
    let ok = str_at(response, "subtype") == Some("success");
    match str_at(response, "request_id")? {
        ASK if ok => Some(Answer::Info(
            response.get("response").and_then(info::from_initialize).ok_or_else(|| "its initialize answer names no version".to_owned()),
        )),
        ASK => Some(Answer::Info(Err(str_at(response, "error").unwrap_or("it refused initialize").to_owned()))),
        SETTINGS => Some(Answer::Default(response.get("response").filter(|_| ok).and_then(info::applied).and_then(|a| a.model))),
        _ => None,
    }
}
