//! Fork and archive as Codex does them, in one `codex app-server` per call: `initialize`, `initialized`, then
//! `thread/fork {threadId, lastTurnId, excludeTurns: true}` or `thread/archive {threadId}`, and stdin's end. Neither
//! needs a sign-in, and the client never writes a rollout itself.

use std::time::Duration;

use ccm_domain::SessionId;
use serde_json::{Value, json};

use super::rpc::{self, Incoming, RpcError};
use super::{APP_SERVER_ARGS, ENV_REMOVE};
use crate::driver::{DriverError, DriverSpec, NativeCall, NativeDone};
use crate::process::{Heard, converse};
use crate::util::str_at;

/// Why an archive is refused while another `codex` (a terminal's, another app's) has the thread loaded: Codex answers
/// `thread <id> already has an active writer`.
pub const HELD_ELSEWHERE: &str =
    "Codex is running this session somewhere else (a terminal or another app); quit it there, then delete again.";

const INITIALIZE: u64 = 1;
const CALL: u64 = 2;

/// Runs `call` through `codex app-server` as `spec` says, within `within`.
pub fn call(spec: &DriverSpec, call: &NativeCall, within: Duration) -> Result<NativeDone, DriverError> {
    let command = spec.command(&APP_SERVER_ARGS, &ENV_REMOVE);
    let asked = converse(command, &[rpc::initialize(INITIALIZE)], true, within, |heard, say| {
        let Heard::Line(line) = heard else { return None };
        let Some(Incoming::Response { id, outcome }) = rpc::parse(line) else { return None };
        match (id.as_u64()?, outcome) {
            (INITIALIZE, Ok(_)) => {
                say.push(rpc::initialized());
                say.push(request(call));
                None
            }
            (CALL, Ok(result)) => Some(Ok(done(call, &result))),
            (INITIALIZE | CALL, Err(err)) => Some(Ok(Err(DriverError::Refused(refusal(&err))))),
            _ => None,
        }
    });
    asked.map_err(|why| DriverError::Spawn(format!("{}: {why}", spec.program.display())))?
}

fn request(call: &NativeCall) -> String {
    match call {
        NativeCall::Fork { session, last_turn } => {
            let params = json!({"threadId": session.as_str(), "lastTurnId": last_turn, "excludeTurns": true});
            rpc::request(CALL, "thread/fork", params)
        }
        NativeCall::Archive { session } => rpc::request(CALL, "thread/archive", json!({"threadId": session.as_str()})),
    }
}

fn done(call: &NativeCall, result: &Value) -> Result<NativeDone, DriverError> {
    match call {
        NativeCall::Fork { .. } => {
            let refused = |why: String| DriverError::Refused(why);
            let id = result.get("thread").and_then(|t| str_at(t, "id")).ok_or_else(|| refused("Codex's fork named no thread".into()))?;
            SessionId::new(id).map(NativeDone::Forked).map_err(|e| refused(e.to_string()))
        }
        NativeCall::Archive { .. } => Ok(NativeDone::Archived),
    }
}

/// An RPC error as the user reads it: a thread another process holds says where to go, any other is Codex's message.
fn refusal(err: &RpcError) -> String {
    if err.message.contains("active writer") { HELD_ELSEWHERE.to_owned() } else { err.message.clone() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sid(id: &str) -> SessionId {
        SessionId::new(id).unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn a_fork_keeps_the_turn_and_asks_for_no_turns_back() {
        let line = request(&NativeCall::Fork { session: sid("t1"), last_turn: "u2".into() });
        let sent: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(sent, json!({"id": 2, "method": "thread/fork", "params": {"threadId": "t1", "lastTurnId": "u2", "excludeTurns": true}}));
        let made = done(&NativeCall::Fork { session: sid("t1"), last_turn: "u2".into() }, &json!({"thread": {"id": "f9"}}));
        assert_eq!(made, Ok(NativeDone::Forked(sid("f9"))));
    }

    #[test]
    fn a_thread_held_elsewhere_says_where_to_go() {
        let held = RpcError { code: -32600, message: "thread t1 already has an active writer".into(), data: None };
        assert_eq!(refusal(&held), HELD_ELSEWHERE);
        let other = RpcError { code: -32600, message: "turn not found: u9".into(), data: None };
        assert_eq!(refusal(&other), "turn not found: u9");
    }
}
