//! What agy asks the user, parsed into the domain's raw asks and built into cards by `ccm_domain::machines::request`,
//! and the domain's answer payloads encoded as replies. `session/request_permission` is a single-choice question when
//! its tool call id starts with `interaction_`, else an approval; `elicitation/create` with `mode: "form"` is
//! `ask_question`'s multi-question form, whose `qN` fields arrive in lexical order.

use ccm_domain::backend::request::{RequestAnswer, RequestCard, RequestSource};
use ccm_domain::machines::request::{
    AnswerPayload, FormValue, RawAgyOption, RawAgyToolCall, RawFormChoice, RawFormField, agy_form, agy_request_permission, payload,
};
use serde_json::{Map, Value, json};

use super::raw_input;
use crate::agy::rpc;
use crate::driver::DriverError;
use crate::util::str_at;

/// A card agy waits on: the card as asked, which its answer is checked against.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct OpenAsk {
    pub card: RequestCard,
    /// The request's id exactly as agy sent it.
    pub wire: Value,
}

/// The reply to an elicitation ccm shows no card for.
pub(super) fn declined() -> Value {
    json!({"action": "decline"})
}

fn text(v: &Value, key: &str) -> Option<String> {
    str_at(v, key).filter(|s| !s.is_empty()).map(str::to_string)
}

/// A `session/request_permission` request as a card. A malformed option is left out rather than losing the card.
pub(super) fn permission(id: &Value, params: &Value) -> OpenAsk {
    let call = params.get("toolCall").unwrap_or(&Value::Null);
    let mut raw: RawAgyToolCall = serde_json::from_value(call.clone()).unwrap_or_default();
    raw.title = raw.title.filter(|t| !t.is_empty()).or_else(|| first_content_text(call));
    let options = params.get("options").and_then(Value::as_array).into_iter().flatten();
    let options: Vec<RawAgyOption> = options.filter_map(|o| serde_json::from_value(o.clone()).ok()).collect();
    let input = raw_input(call).cloned().unwrap_or(Value::Null);
    let card = agy_request_permission(&rpc::id_text(id), raw, input.to_string(), options);
    OpenAsk { card, wire: id.clone() }
}

fn first_content_text(call: &Value) -> Option<String> {
    let first = call.get("content")?.as_array()?.first()?;
    text(first.get("content").unwrap_or(first), "text")
}

/// An `elicitation/create` form as a card; `None` when it has no `qN` field to ask.
pub(super) fn form(id: &Value, params: &Value) -> Option<OpenAsk> {
    let props = params.pointer("/requestedSchema/properties").and_then(Value::as_object)?;
    let fields = props.iter().map(|(key, prop)| form_field(key, prop)).collect();
    let card = agy_form(&rpc::id_text(id), fields)?;
    Some(OpenAsk { card, wire: id.clone() })
}

fn form_field(key: &str, prop: &Value) -> RawFormField {
    let kind = prop.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
    let choices = if kind == "array" { prop.get("items").unwrap_or(&Value::Null) } else { prop };
    RawFormField {
        key: key.to_string(),
        title: text(prop, "title"),
        description: text(prop, "description"),
        kind,
        options: choices_of(choices),
    }
}

/// A schema's choices: `oneOf`/`anyOf` `{const, title}` (what agy sends) or a plain `enum`.
fn choices_of(schema: &Value) -> Vec<RawFormChoice> {
    if let Some(list) = schema.get("oneOf").or_else(|| schema.get("anyOf")).and_then(Value::as_array) {
        return list
            .iter()
            .filter_map(|c| {
                let value = c.get("const").map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))?;
                Some(RawFormChoice { value, label: text(c, "title") })
            })
            .collect();
    }
    let values = schema.get("enum").and_then(Value::as_array).into_iter().flatten();
    values.filter_map(Value::as_str).map(|v| RawFormChoice { value: v.to_string(), label: None }).collect()
}

/// The reply to `ask` for `answer`.
pub(super) fn reply(ask: &OpenAsk, answer: &RequestAnswer) -> Result<Value, DriverError> {
    Ok(match payload(&ask.card, answer).map_err(|e| DriverError::Unsupported(e.to_string()))? {
        AnswerPayload::AgySelected { option } => json!({"outcome": {"outcome": "selected", "optionId": option}}),
        AnswerPayload::AgyCancelled => cancelled(),
        AnswerPayload::AgyFormAccept { content } => {
            let content: Map<String, Value> = content
                .into_iter()
                .map(|(key, value)| match value {
                    FormValue::Text(text) => (key, json!(text)),
                    FormValue::List(values) => (key, json!(values)),
                })
                .collect();
            json!({"action": "accept", "content": content})
        }
        AnswerPayload::AgyFormDecline => declined(),
        other => return Err(DriverError::Unsupported(format!("{other:?} is no answer agy takes"))),
    })
}

fn cancelled() -> Value {
    json!({"outcome": {"outcome": "cancelled"}})
}

/// The reply ACP requires to every open ask when the turn is cancelled.
pub(super) fn cancel(ask: &OpenAsk) -> Value {
    match ask.card.source {
        RequestSource::AgyForm => json!({"action": "cancel"}),
        RequestSource::AgyInteraction | RequestSource::AgyPermission => cancelled(),
        // No card of another CLI's reaches this driver.
        RequestSource::ClaudeQuestion
        | RequestSource::ClaudePermission
        | RequestSource::CodexApproval
        | RequestSource::CodexQuestion
        | RequestSource::CodexAsk
        | RequestSource::OpenCodePermission
        | RequestSource::OpenCodeForm => cancelled(),
    }
}
