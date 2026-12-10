//! Asking Claude what it offers before any of its sessions runs: a hostless `claude -p` that answers `initialize` and
//! `get_settings` with no `--model`, so it runs no model turn, writes no file, and its applied model is the one a
//! session runs on unpicked.

use std::time::Duration;

use ccm_domain::backend::chat::ChatInfo;

use super::hostless::{self, Answer};
use super::{info, wire};
use crate::driver::{DriverError, DriverSpec};
use crate::process::Heard;

/// The request ids of the probe's `initialize` and `get_settings`.
const ASK: &str = "ccm-probe";
const SETTINGS: &str = "ccm-probe-settings";

/// What `initialize` and `get_settings` say of the CLI `spec` names, run in `spec.cwd`; `within` bounds the whole run.
/// A refused or missing `get_settings` leaves the default model unknown.
pub fn probe(spec: &DriverSpec, within: Duration) -> Result<ChatInfo, DriverError> {
    let lines = [wire::initialize(ASK), wire::get_settings(SETTINGS)];
    let (mut found, mut default) = (None::<ChatInfo>, None::<Option<String>>);
    let asked = hostless::ask(spec, &lines, within, |heard| {
        match heard {
            Heard::Line(line) => match said(hostless::answer(line)?)? {
                Said::Info(Err(why)) => return Some(Err(why)),
                Said::Info(Ok(info)) => found = Some(info),
                Said::Default(model) => default = Some(model),
            },
            Heard::End { .. } => return found.take().map(Ok),
        }
        let default = default.clone()?;
        found.take().map(|info| Ok(ChatInfo { default_model: default, ..info }))
    });
    asked.map_err(|why| DriverError::Spawn(format!("{}: {why}", spec.program.display())))
}

enum Said {
    Info(Result<ChatInfo, String>),
    Default(Option<String>),
}

/// What an answer to `ASK` or `SETTINGS` says; one to any other request is passed over.
fn said(answer: Answer) -> Option<Said> {
    match (answer.request_id.as_str(), answer.said) {
        (ASK, Ok(response)) => {
            Some(Said::Info(info::from_initialize(&response).ok_or_else(|| "its initialize answer names no version".to_owned())))
        }
        (ASK, Err(why)) => Some(Said::Info(Err(Some(why).filter(|w| !w.is_empty()).unwrap_or_else(|| "it refused initialize".into())))),
        (SETTINGS, said) => Some(Said::Default(said.ok().as_ref().and_then(info::applied).and_then(|a| a.model))),
        _ => None,
    }
}
