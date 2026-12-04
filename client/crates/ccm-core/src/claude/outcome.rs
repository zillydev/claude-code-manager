//! How a turn ends: the interrupt marker and each call's result on main-thread `user` lines, a local command's printed
//! output, Claude's synthetic error message (`is_api_error_message`) and the `result` line.

use std::collections::HashSet;

use ccm_domain::backend::chat::{ChatEvent, PromptId, TurnFailure};
use claude_code_manager_core::session::local_command;
use serde_json::Value;

use crate::util::str_at;

/// What Claude replays as the user's line when a turn is interrupted.
const INTERRUPT_MARKER: &str = "[Request interrupted by user";

#[derive(Default)]
pub(super) struct Outcome {
    /// The marker was seen this turn.
    interrupted: bool,
    /// A `Failure` was sent this turn; the failed `result` that follows adds nothing.
    failed: bool,
    /// Command outputs already sent: after `compact_boundary` Claude replays the kept tail, an earlier output with it.
    outputs: HashSet<String>,
}

impl Outcome {
    /// The failure an `assistant` line stands for, when it is Claude's synthetic error message; false for any other.
    pub(super) fn api_error(&mut self, v: &Value, out: &mut Vec<ChatEvent>) -> bool {
        if v.get("is_api_error_message").and_then(Value::as_bool) != Some(true) {
            return false;
        }
        let message = v.get("message").map(text_blocks).unwrap_or_default();
        let limit = v.get("api_error_params").and_then(|p| p.get("rate_limit_info"));
        let failure = TurnFailure {
            kind: str_at(v, "error").unwrap_or("unknown").to_string(),
            status: status(v),
            message,
            resets_at: limit.and_then(|l| l.get("resetsAt")).and_then(Value::as_i64),
            action_url: None,
            prompts: prompts(v),
            texts: Vec::new(),
            stop_reason: v.get("message").and_then(|m| str_at(m, "stop_reason")).map(str::to_string),
            limit: limit.and_then(|l| str_at(l, "rateLimitType")).map(str::to_string),
        };
        self.failed = true;
        out.push(ChatEvent::Failure { failure });
        true
    }

    /// A local command's output, once per uuid.
    pub(super) fn command_output(&mut self, uuid: &str, text: String, out: &mut Vec<ChatEvent>) {
        if self.outputs.insert(uuid.to_string()) {
            out.push(ChatEvent::CommandOutput { uuid: Some(uuid.to_string()), text });
        }
    }

    /// A main-thread `user` line: a prompt Claude replays, the interrupt marker, a local command's output and each
    /// call's result.
    pub(super) fn user(&mut self, v: &Value, out: &mut Vec<ChatEvent>) {
        let content = v.get("message").and_then(|m| m.get("content"));
        let texts: Vec<&str> = match content {
            Some(Value::String(s)) => vec![s.as_str()],
            Some(Value::Array(blocks)) => blocks.iter().filter_map(|b| str_at(b, "text")).collect(),
            _ => Vec::new(),
        };
        if texts.iter().any(|t| t.starts_with(INTERRUPT_MARKER)) {
            self.interrupted = true;
        }
        if let (Some(printed), Some(uuid)) = (local_command::output(&texts.concat()), str_at(v, "uuid")) {
            self.command_output(uuid, printed.to_string(), out);
        }
        let blocks = content.and_then(Value::as_array).into_iter().flatten();
        for b in blocks.filter(|b| str_at(b, "type") == Some("tool_result")) {
            if let Some(id) = str_at(b, "tool_use_id") {
                let is_error = b.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                out.push(ChatEvent::ToolDone { tool_id: id.to_string(), is_error });
            }
        }
    }

    /// The `result` line: a `Failure` when the turn failed with no synthetic message before it, then `TurnEnded`. An
    /// interrupt (`error_during_execution` after the marker, or an aborted stream or tools) is a Stop, never an error.
    pub(super) fn result(&mut self, v: &Value, out: &mut Vec<ChatEvent>) {
        let ok = !v.get("is_error").and_then(Value::as_bool).unwrap_or(false);
        let local = v.get("num_turns").and_then(Value::as_u64) == Some(0);
        let interrupted = !ok
            && str_at(v, "subtype") == Some("error_during_execution")
            && (self.interrupted || matches!(str_at(v, "terminal_reason"), Some("aborted_streaming" | "aborted_tools")));
        let result = str_at(v, "result").filter(|t| !t.is_empty()).map(str::to_string);
        let text = if ok {
            result.filter(|_| local)
        } else if interrupted {
            None
        } else {
            result.or_else(|| {
                let errors: Vec<&str> = v
                    .get("errors")
                    .and_then(Value::as_array)
                    .map(|e| e.iter().filter_map(Value::as_str).filter(|t| !t.is_empty()).collect())
                    .unwrap_or_default();
                (!errors.is_empty()).then(|| errors.join("\n"))
            })
        };
        if !ok && !interrupted && !local && !self.failed {
            let status = status(v);
            let kind = kind_of(v, status);
            let message = text.clone().unwrap_or_default();
            let stop_reason = str_at(v, "stop_reason").map(str::to_string);
            let failure = TurnFailure {
                kind,
                status,
                message,
                resets_at: None,
                action_url: None,
                prompts: prompts(v),
                texts: Vec::new(),
                stop_reason,
                limit: None,
            };
            out.push(ChatEvent::Failure { failure });
        }
        self.interrupted = false;
        self.failed = false;
        out.push(ChatEvent::TurnEnded { ok, interrupted, local, text });
    }
}

/// A failed `result`'s kind when no synthetic message named one, in the synthetic message's words: from its
/// `api_error_type`, else its HTTP status, else a failing subtype (`error_max_turns`, …).
fn kind_of(v: &Value, status: Option<u16>) -> String {
    let by_type = match str_at(v, "api_error_type") {
        Some("rate_limit_error") => Some("rate_limit"),
        Some("authentication_error") => Some("authentication_failed"),
        Some("invalid_request_error") => Some("invalid_request"),
        Some("api_error" | "overloaded_error") => Some("server_error"),
        _ => None,
    };
    let by_status = match status {
        Some(429) => Some("rate_limit"),
        Some(401) => Some("authentication_failed"),
        Some(400) => Some("invalid_request"),
        Some(s) if s >= 500 => Some("server_error"),
        _ => None,
    };
    let by_subtype = str_at(v, "subtype").filter(|s| s.starts_with("error_"));
    by_type.or(by_status).or(by_subtype).unwrap_or("unknown").to_string()
}

fn status(v: &Value) -> Option<u16> {
    v.get("api_error_status").and_then(Value::as_u64).and_then(|s| u16::try_from(s).ok())
}

fn prompts(v: &Value) -> Vec<PromptId> {
    let ids = v.get("user_message_uuids").and_then(Value::as_array).into_iter().flatten();
    ids.filter_map(Value::as_str).map(|u| PromptId(u.to_string())).collect()
}

/// A message's text blocks, joined by newlines.
pub(super) fn text_blocks(message: &Value) -> String {
    let blocks = message.get("content").and_then(Value::as_array).into_iter().flatten();
    blocks.filter(|b| str_at(b, "type") == Some("text")).filter_map(|b| str_at(b, "text")).collect::<Vec<_>>().join("\n")
}
