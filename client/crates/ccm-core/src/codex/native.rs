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
/// Why a fork is refused for the same reason.
pub const FORK_HELD_ELSEWHERE: &str =
    "Codex would not fork this session while it runs somewhere else (a terminal or another app); quit it there, then fork again.";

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
            (INITIALIZE | CALL, Err(err)) => Some(Ok(Err(DriverError::Refused(refusal(call, &err))))),
            _ => None,
        }
    });
    asked.map_err(|why| DriverError::Spawn(format!("{}: {why}", spec.program.display())))?
}

fn request(call: &NativeCall) -> String {
    match call {
        NativeCall::Fork { session, point, model, effort } => {
            let mut params = json!({"threadId": session.as_str(), "lastTurnId": point, "excludeTurns": true});
            if let Some(model) = model {
                params["model"] = json!(model);
            }
            if let Some(effort) = effort {
                params["config"] = json!({"model_reasoning_effort": effort});
            }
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
fn refusal(call: &NativeCall, err: &RpcError) -> String {
    if !err.message.contains("active writer") {
        return err.message.clone();
    }
    let held = match call {
        NativeCall::Fork { .. } => FORK_HELD_ELSEWHERE,
        NativeCall::Archive { .. } => HELD_ELSEWHERE,
    };
    held.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sid(id: &str) -> SessionId {
        SessionId::new(id).unwrap_or_else(|e| panic!("{e}"))
    }

    fn fork(model: Option<&str>, effort: Option<&str>) -> NativeCall {
        NativeCall::Fork { session: sid("t1"), point: "u2".into(), model: model.map(Into::into), effort: effort.map(Into::into) }
    }

    #[test]
    fn a_fork_keeps_the_turn_and_asks_for_no_turns_back() {
        let line = request(&fork(None, None));
        let sent: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(sent, json!({"id": 2, "method": "thread/fork", "params": {"threadId": "t1", "lastTurnId": "u2", "excludeTurns": true}}));
        let made = done(&fork(None, None), &json!({"thread": {"id": "f9"}}));
        assert_eq!(made, Ok(NativeDone::Forked(sid("f9"))));
    }

    #[test]
    fn a_fork_names_the_model_and_effort_it_goes_on_with() {
        let params = |call: &NativeCall| serde_json::from_str::<Value>(&request(call)).unwrap_or_else(|e| panic!("{e}"))["params"].take();
        let both = params(&fork(Some("gpt-6-luna"), Some("medium")));
        assert_eq!((&both["model"], &both["config"]), (&json!("gpt-6-luna"), &json!({"model_reasoning_effort": "medium"})));
        let model = params(&fork(Some("gpt-6-luna"), None));
        assert_eq!((&model["model"], model.get("config")), (&json!("gpt-6-luna"), None));
    }

    #[test]
    fn a_thread_held_elsewhere_says_where_to_go() {
        let archive = NativeCall::Archive { session: sid("t1") };
        let held = RpcError { code: -32600, message: "thread t1 already has an active writer".into(), data: None };
        assert_eq!(refusal(&archive, &held), HELD_ELSEWHERE);
        assert_eq!(refusal(&fork(None, None), &held), FORK_HELD_ELSEWHERE);
        let other = RpcError { code: -32600, message: "turn not found: u9".into(), data: None };
        assert_eq!(refusal(&fork(None, None), &other), "turn not found: u9");
    }
}
