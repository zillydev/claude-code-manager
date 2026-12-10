//! `codex app-server`'s lines: JSON-RPC without the `jsonrpc` member, one object a line. The parsing is shared
//! (`crate::rpc`); a server request has both `method` and `id`, and its id may be `0`.

use serde_json::{Map, Value, json};

pub use crate::rpc::{Incoming, METHOD_NOT_FOUND, RpcError, id_text, parse};

pub fn request(id: u64, method: &str, params: Value) -> String {
    json!({"id": id, "method": method, "params": params}).to_string()
}

/// A notification; `Value::Null` params are left out (`initialized`).
pub fn notification(method: &str, params: Value) -> String {
    let mut line = Map::new();
    line.insert("method".into(), method.into());
    if !params.is_null() {
        line.insert("params".into(), params);
    }
    Value::Object(line).to_string()
}

pub fn result(id: &Value, result: Value) -> String {
    json!({"id": id, "result": result}).to_string()
}

pub fn error(id: &Value, code: i64, message: &str) -> String {
    json!({"id": id, "error": {"code": code, "message": message}}).to_string()
}

/// `initialize`, first of all: `experimentalApi` opts into the thread queue and plan mode's questions.
pub fn initialize(id: u64) -> String {
    let params = json!({
        "clientInfo": {"name": "claude-code-manager", "version": env!("CARGO_PKG_VERSION")},
        "capabilities": {"experimentalApi": true},
    });
    request(id, "initialize", params)
}

/// `initialized`, once `initialize` is answered.
pub fn initialized() -> String {
    notification("initialized", Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(line: &str) -> Value {
        serde_json::from_str(line).unwrap_or_else(|e| panic!("{line}: {e}"))
    }

    #[test]
    fn lines_carry_no_jsonrpc_member() {
        assert_eq!(parsed(&request(2, "model/list", json!({}))), json!({"id": 2, "method": "model/list", "params": {}}));
        assert_eq!(parsed(&initialized()), json!({"method": "initialized"}));
        assert_eq!(parsed(&result(&json!(0), json!({"decision": "accept"}))), json!({"id": 0, "result": {"decision": "accept"}}));
        assert_eq!(parsed(&error(&json!(3), METHOD_NOT_FOUND, "no")), json!({"id": 3, "error": {"code": -32601, "message": "no"}}));
        assert_eq!(parsed(&initialize(1))["params"]["capabilities"], json!({"experimentalApi": true}));
    }
}
