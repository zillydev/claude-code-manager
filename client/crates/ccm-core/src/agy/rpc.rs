//! ACP's JSON-RPC 2.0 lines: every line carries `"jsonrpc": "2.0"`; the parsing is shared (`crate::rpc`).

use serde_json::{Value, json};

pub use crate::rpc::{Incoming, METHOD_NOT_FOUND, RpcError, id_text, parse};

pub fn request(id: u64, method: &str, params: Value) -> String {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string()
}

pub fn notification(method: &str, params: Value) -> String {
    json!({"jsonrpc": "2.0", "method": method, "params": params}).to_string()
}

pub fn result(id: &Value, result: Value) -> String {
    json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string()
}

pub fn error(id: &Value, code: i64, message: &str) -> String {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_echo_the_agents_id_as_it_came() {
        let line = result(&json!("1"), json!({}));
        assert_eq!(serde_json::from_str::<Value>(&line).ok(), Some(json!({"jsonrpc": "2.0", "id": "1", "result": {}})));
    }
}
