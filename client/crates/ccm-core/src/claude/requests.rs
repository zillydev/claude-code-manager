//! What Claude asks the user (`can_use_tool`), parsed into the domain's raw asks and built into `RequestCard`s by
//! `ccm_domain::machines::request`, and the domain's answer payloads written as `control_response` lines. Every request
//! is matched by its `request_id`: Claude answers in the order it finishes, not the order asked.

use std::collections::HashSet;

use ccm_domain::backend::chat::ChatEvent;
use ccm_domain::backend::request::{RequestAnswer, RequestCard};
use ccm_domain::machines::request::{
    AnswerPayload, RawClaudePermission, RawQuestion, RawToolInput, claude_permission, claude_question, payload,
};
use serde_json::{Map, Value, json};

use super::wire;
use crate::driver::DriverError;
use crate::util::str_at;

/// A card Claude waits on, with the input its answer echoes back.
struct Pending {
    card: RequestCard,
    input: Value,
}

/// Cards stay pending until Claude withdraws them (`control_cancel_request`) or they are answered: a background
/// subagent's ask outlives the main turn's `result`, and Claude waits on it until then.
#[derive(Default)]
pub(super) struct Requests {
    /// Oldest first.
    pending: Vec<Pending>,
    /// Answers written whose echo has not come back yet.
    answered: HashSet<String>,
}

impl Requests {
    /// A `can_use_tool` request: a card, or an error reply when it names no tool.
    pub(super) fn ask(&mut self, v: &Value, out: &mut Vec<ChatEvent>, replies: &mut Vec<String>) {
        let (Some(id), Some(request)) = (str_at(v, "request_id"), v.get("request")) else { return };
        let Some(tool) = str_at(request, "tool_name") else {
            return replies.push(wire::error(id, "can_use_tool without a tool_name"));
        };
        if self.pending.iter().any(|p| p.card.id == id) {
            return;
        }
        let input = input_of(request);
        let agent = str_at(request, "agent_id").map(str::to_string);
        let question = (tool == "AskUserQuestion").then(|| questions(&input)).flatten().and_then(|q| claude_question(id, q, agent));
        let card = question.unwrap_or_else(|| claude_permission(id, permission(tool, request), tool_input(&input), input.to_string()));
        self.pending.push(Pending { card: card.clone(), input });
        out.push(ChatEvent::Request { card });
    }

    /// `control_cancel_request`: Claude withdrew a card (an interrupt over it).
    pub(super) fn withdrawn(&mut self, id: &str, out: &mut Vec<ChatEvent>) {
        if self.take(id).is_some() {
            out.push(ChatEvent::RequestCancelled { request: id.to_string() });
        }
    }

    /// The line answering `card`, which must be one Claude still waits on; the card as asked, not as passed, is what
    /// the answer is checked against.
    pub(super) fn answer(&mut self, card: &RequestCard, answer: &RequestAnswer) -> Result<String, DriverError> {
        let Some(pending) = self.pending.iter().find(|p| p.card.id == card.id) else {
            return Err(DriverError::Unsupported(format!("an answer to request {}, which Claude is not waiting on", card.id)));
        };
        let line = answer_line(pending, answer)?;
        self.take(&card.id);
        self.answered.insert(card.id.clone());
        Ok(line)
    }

    /// Notes an answer written around the translator (a recorded session's), so its echo settles it.
    pub(super) fn answered_elsewhere(&mut self, id: &str) {
        if self.take(id).is_some() {
            self.answered.insert(id.to_string());
        }
    }

    /// Claude's echo of an answer it took; false when `id` is no answer of ours.
    pub(super) fn echo(&mut self, id: &str, response: &Value, out: &mut Vec<ChatEvent>) -> bool {
        if !self.answered.remove(id) {
            return false;
        }
        let ok = str_at(response, "subtype") != Some("error");
        let error = (!ok).then(|| str_at(response, "error").unwrap_or("Claude refused the answer").to_string());
        out.push(ChatEvent::RequestSettled { request: id.to_string(), ok, error });
        true
    }

    fn take(&mut self, id: &str) -> Option<Pending> {
        let at = self.pending.iter().position(|p| p.card.id == id)?;
        Some(self.pending.remove(at))
    }
}

/// Allows a `can_use_tool` request with no card, as the user's Allow would answer it; `grantable` says which may be.
pub(super) fn grant(v: &Value, replies: &mut Vec<String>) {
    if let (Some(id), Some(request)) = (str_at(v, "request_id"), v.get("request")) {
        replies.push(wire::allow(id, input_of(request)));
    }
}

/// Whether a `can_use_tool` request is a tool permission ccm may answer for the user: never a question, a plan, a
/// tool Claude marks as needing the user, or one the user's own `permissions.ask` rule asks about.
pub(super) fn grantable(request: &Value) -> bool {
    const INTERACTIVE: [&str; 3] = ["AskUserQuestion", "EnterPlanMode", "ExitPlanMode"];
    str_at(request, "tool_name").is_some_and(|tool| !INTERACTIVE.contains(&tool))
        && request.get("requires_user_interaction").and_then(Value::as_bool) != Some(true)
        && str_at(request, "decision_reason_type") != Some("rule")
        && str_at(request, "matched_ask_rule").is_none_or(str::is_empty)
}

fn input_of(request: &Value) -> Value {
    request.get("input").filter(|i| i.is_object()).cloned().unwrap_or_else(|| json!({}))
}

fn answer_line(pending: &Pending, answer: &RequestAnswer) -> Result<String, DriverError> {
    let id = pending.card.id.as_str();
    let interrupt = matches!(answer, RequestAnswer::Dismiss { interrupt: true, .. });
    match payload(&pending.card, answer).map_err(|e| DriverError::Unsupported(e.to_string()))? {
        AnswerPayload::ClaudeAnswers { answers } => {
            let mut updated = pending.input.as_object().cloned().unwrap_or_default();
            let said: Map<String, Value> = answers.into_iter().map(|(key, said)| (key, Value::String(said))).collect();
            updated.insert("answers".into(), Value::Object(said));
            Ok(wire::allow(id, Value::Object(updated)))
        }
        AnswerPayload::ClaudeAllow => Ok(wire::allow(id, pending.input.clone())),
        AnswerPayload::ClaudeDeny { message } => Ok(wire::deny(id, &message, interrupt)),
        other => Err(DriverError::Unsupported(format!("{other:?} is no answer Claude takes"))),
    }
}

/// `AskUserQuestion`'s questions; none when they do not parse, and the ask is then a permission.
fn questions(input: &Value) -> Option<Vec<RawQuestion>> {
    serde_json::from_value(input.get("questions")?.clone()).ok()
}

/// The request's own fields; one of an unexpected type leaves the rest unread rather than losing the card.
fn permission(tool: &str, request: &Value) -> RawClaudePermission {
    serde_json::from_value(request.clone()).unwrap_or_else(|_| RawClaudePermission { tool_name: tool.to_string(), ..Default::default() })
}

fn tool_input(input: &Value) -> RawToolInput {
    let text = |key| str_at(input, key).map(str::to_string);
    RawToolInput {
        description: text("description"),
        command: text("command"),
        file_path: text("file_path"),
        path: text("path"),
        url: text("url"),
    }
}
