//! A fresh title for any session, Claude's, Agy's or Codex's, idle or running: a hostless `claude -p` sent
//! `initialize` and `generate_session_title` with `persist: false`, which names the description it is given with one
//! Haiku call whatever title a session holds, and writes nothing (KB `agents/claude-code-headless-stream-json.md`).
//! A running session's own host never hears of it.

use std::time::Duration;

use ccm_domain::backend::TitleFailure;
use ccm_domain::naming::SLICE_MIN;
use serde_json::Value;

use super::hostless::{self, Answer};
use super::wire;
use crate::driver::DriverSpec;
use crate::process::{AskError, Heard};
use crate::util::str_at;

const INIT: &str = "ccm-title-init";
const ASK: &str = "ccm-title";

/// What Claude titles `description` (`naming::title_slice`), asked of the CLI `spec` names; `within` bounds the run.
pub fn regenerate_title(spec: &DriverSpec, description: &str, within: Duration) -> Result<String, TitleFailure> {
    let lines = [wire::initialize(INIT), wire::generate_session_title(ASK, description, false)];
    // Signed out, Claude answers `{title: null}` as it does a description too short, so `initialize`'s account tells.
    let (mut signed_out, mut titled) = (None::<bool>, None::<Result<Option<String>, String>>);
    let asked = hostless::ask(spec, &lines, within, |heard| {
        let Heard::Line(line) = heard else { return titled.take().map(Ok) };
        match hostless::answer(line)? {
            Answer { request_id, said } if request_id == INIT => {
                signed_out = Some(said.ok().as_ref().and_then(|r| r.get("account")).is_some_and(no_sign_in));
            }
            Answer { request_id, said } if request_id == ASK => titled = Some(said.map(|r| title_in(&r))),
            _ => {}
        }
        signed_out?;
        titled.take().map(Ok)
    });
    match asked {
        Ok(Ok(Some(title))) => Ok(title),
        Ok(Ok(None)) if signed_out == Some(true) => Err(TitleFailure::SignedOut),
        Ok(Ok(None)) if description.chars().count() < SLICE_MIN => Err(TitleFailure::TooShort),
        // A failed API call (a 401, 429 or 529) answers null too; a short description never reaches here.
        Ok(Ok(None)) => Err(TitleFailure::Failed("Claude returned no title".into())),
        Ok(Err(refused)) if says_signed_out(&refused) => Err(TitleFailure::SignedOut),
        Ok(Err(refused)) => Err(TitleFailure::Failed(Some(refused).filter(|r| !r.is_empty()).unwrap_or_else(|| "Claude refused".into()))),
        Err(AskError::Start { missing: true, .. }) => Err(TitleFailure::Missing),
        Err(AskError::TimedOut(_)) => Err(TitleFailure::TimedOut),
        Err(err) => Err(TitleFailure::Failed(err.to_string())),
    }
}

/// The title an answer holds, trimmed; `None` for `null` or a blank one.
fn title_in(response: &Value) -> Option<String> {
    str_at(response, "title").map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned)
}

/// `initialize`'s `account` with no sign-in: `tokenSource: none` and no API key or subscription (2.1.340).
fn no_sign_in(account: &Value) -> bool {
    let none = |key: &str| str_at(account, key).is_none_or(|v| v == "none");
    none("tokenSource") && none("apiKeySource") && account.get("subscriptionType").is_none()
}

fn says_signed_out(refused: &str) -> bool {
    let refused = refused.to_ascii_lowercase();
    ["not logged in", "/login", "authentication"].iter().any(|s| refused.contains(s))
}
