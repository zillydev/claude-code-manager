//! JSON-RPC over newline-delimited stdio, as agy (ACP, `"jsonrpc": "2.0"` on every line) and `codex app-server` (no
//! `jsonrpc` member) speak it: both sides send requests, and a reply echoes the id exactly as it came (agy's are strings
//! such as `"1"`, Codex's numbers from `0`). Each dialect builds its own lines (`agy::rpc`, `codex::rpc`).

use serde_json::Value;

/// The code a request the client does not serve is refused with (`fs/*`, `terminal/*`, anything unknown).
pub const METHOD_NOT_FOUND: i64 = -32601;

/// One line from the CLI.
#[derive(Clone, Debug, PartialEq)]
pub enum Incoming {
    /// The agent asks the client (agy's `session/request_permission`, Codex's `item/fileChange/requestApproval`, …).
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
    /// The reply to one of the client's requests, in whatever order the CLI finishes them.
    Response {
        id: Value,
        outcome: Result<Value, RpcError>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    pub data: Option<Value>,
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

/// Classifies one line; `None` for anything that is not a JSON-RPC object (a stray log line, a blank).
pub fn parse(line: &str) -> Option<Incoming> {
    let Value::Object(mut obj) = serde_json::from_str::<Value>(line.trim()).ok()? else {
        return None;
    };
    let id = obj.remove("id");
    let params = obj.remove("params").unwrap_or(Value::Null);
    match (obj.remove("method"), id) {
        (Some(Value::String(method)), Some(id)) if !id.is_null() => Some(Incoming::Request { id, method, params }),
        (Some(Value::String(method)), _) => Some(Incoming::Notification { method, params }),
        (None, Some(id)) => {
            let outcome = match obj.remove("error") {
                Some(err) => Err(RpcError {
                    code: err.get("code").and_then(Value::as_i64).unwrap_or(0),
                    message: err.get("message").and_then(Value::as_str).unwrap_or("unknown error").to_string(),
                    data: err.get("data").cloned(),
                }),
                None => Ok(obj.remove("result").unwrap_or(Value::Null)),
            };
            Some(Incoming::Response { id, outcome })
        }
        _ => None,
    }
}

/// An id as a card names it: a string id as is, any other as its JSON text.
pub fn id_text(id: &Value) -> String {
    match id {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn classifies_every_shape() {
        let req = parse(r#"{"jsonrpc":"2.0","id":"1","method":"session/request_permission","params":{"a":1}}"#);
        assert!(matches!(req, Some(Incoming::Request { ref id, .. }) if id == &json!("1")));
        let note = parse(r#"{"jsonrpc":"2.0","method":"session/update","params":{}}"#);
        assert!(matches!(note, Some(Incoming::Notification { ref method, .. }) if method == "session/update"));
        let err = parse(r#"{"jsonrpc":"2.0","error":{"code":-32602,"message":"Unknown mode: yolo"},"id":5}"#);
        let Some(Incoming::Response { id, outcome: Err(e) }) = err else { panic!("an error reply") };
        assert_eq!((id, e.code, e.message.as_str()), (json!(5), -32602, "Unknown mode: yolo"));
        let ok = parse(r#"{"jsonrpc":"2.0","result":{},"id":3}"#);
        assert!(matches!(ok, Some(Incoming::Response { outcome: Ok(_), .. })));
        let codex = parse(r#"{"id":0,"method":"item/fileChange/requestApproval","params":{}}"#);
        assert!(matches!(codex, Some(Incoming::Request { ref id, .. }) if id == &json!(0)), "Codex's ids start at 0");
        assert_eq!(parse("not json"), None);
        assert_eq!(parse("[1]"), None);
    }

    #[test]
    fn an_id_reads_as_a_card_names_it() {
        assert_eq!(id_text(&serde_json::json!("1")), "1");
        assert_eq!(id_text(&serde_json::json!(7)), "7");
    }
}
