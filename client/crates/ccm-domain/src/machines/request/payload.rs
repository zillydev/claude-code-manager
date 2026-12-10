//! A `RequestAnswer` as what each wire sends back for its card, checked against the card: the driver only encodes it.

use std::fmt;

use crate::backend::request::{Answer, Permission, PermissionKind, Question, RequestAnswer, RequestBody, RequestCard, RequestSource};

use super::build::{CLAUDE_ALLOW, CLAUDE_DENY};
use super::codex::CODEX_CANCEL;

/// What the driver writes for an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnswerPayload {
    /// Claude `{behavior: "allow", updatedInput: input + {answers}}`, each answer keyed by its question's text.
    ClaudeAnswers { answers: Vec<(String, String)> },
    /// Claude `{behavior: "allow", updatedInput: input}`.
    ClaudeAllow,
    /// Claude `{behavior: "deny", message}`.
    ClaudeDeny { message: String },
    /// ACP `{outcome: {outcome: "selected", optionId}}`.
    AgySelected { option: String },
    /// ACP `{outcome: {outcome: "cancelled"}}`.
    AgyCancelled,
    /// Elicitation `{action: "accept", content}`, fields in question order: a choice under `qN`, typed text under `qN_other`.
    AgyFormAccept { content: Vec<(String, FormValue)> },
    /// Elicitation `{action: "decline"}`.
    AgyFormDecline,
    /// Codex's `{decision}` to an approval (an MCP tool's as `{action}`): one of `machines::request::CODEX_DECISIONS` or
    /// `cancel`.
    CodexDecision { decision: String },
    /// Codex's `{answers: {<question id>: {answers}}}`: each answered question's chosen labels, then its typed text.
    /// Empty for a dismissed card, which Codex reads as no answer.
    CodexAnswers { answers: Vec<(String, Vec<String>)> },
}

/// One form field's value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormValue {
    Text(String),
    /// A multi-select's chosen values.
    List(Vec<String>),
}

/// The answer does not fit its card (an unknown question or option, typed text where none is taken).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PayloadError(pub String);

impl fmt::Display for PayloadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PayloadError {}

/// What Claude reads when the user dismisses a question.
pub const QUESTION_DISMISSED: &str = "The user dismissed the question without answering.";
/// What Claude reads for a deny without words.
pub const PERMISSION_DENIED: &str = "The user denied this.";

/// A deny carrying what the user said to do instead, in the TUI's own words.
pub fn deny_message(text: &str) -> String {
    format!(
        "The user doesn't want to proceed with this tool use. The tool use was rejected (eg. if it was a file edit, the new_string was NOT \
         written to the file). To tell you how to proceed, the user said:\n{text}"
    )
}

fn err<T>(why: impl Into<String>) -> Result<T, PayloadError> {
    Err(PayloadError(why.into()))
}

/// The payload for `answer` to `card`. `Dismiss`'s `interrupt` is the driver's to act on after sending it.
pub fn payload(card: &RequestCard, answer: &RequestAnswer) -> Result<AnswerPayload, PayloadError> {
    match (&card.body, answer) {
        (RequestBody::Questions { questions }, RequestAnswer::Answers { answers }) => {
            let ordered = in_question_order(questions, answers)?;
            questions_payload(card.source, ordered)
        }
        (RequestBody::Questions { .. }, RequestAnswer::Dismiss { .. }) => Ok(match card.source {
            RequestSource::AgyForm => AnswerPayload::AgyFormDecline,
            RequestSource::AgyInteraction => AnswerPayload::AgyCancelled,
            RequestSource::CodexQuestion => AnswerPayload::CodexAnswers { answers: Vec::new() },
            _ => AnswerPayload::ClaudeDeny { message: QUESTION_DISMISSED.into() },
        }),
        (RequestBody::Permission(p), RequestAnswer::Permit { option, reason }) => permit(card.source, p, option, reason.as_deref()),
        (RequestBody::Permission(p), RequestAnswer::Dismiss { reason, .. }) => match card.source {
            RequestSource::ClaudePermission => permit(card.source, p, CLAUDE_DENY, reason.as_deref()),
            RequestSource::CodexApproval => Ok(AnswerPayload::CodexDecision {
                decision: p
                    .options
                    .iter()
                    .find(|o| o.kind == PermissionKind::RejectOnce)
                    .map_or(CODEX_CANCEL, |o| o.id.as_str())
                    .to_owned(),
            }),
            _ => Ok(p
                .options
                .iter()
                .find(|o| o.kind == PermissionKind::RejectOnce)
                .map_or(AnswerPayload::AgyCancelled, |o| AnswerPayload::AgySelected { option: o.id.clone() })),
        },
        (RequestBody::Questions { .. }, RequestAnswer::Permit { .. }) => err("a question is answered, not permitted"),
        (RequestBody::Permission(_), RequestAnswer::Answers { .. }) => err("a permission is permitted or denied, not answered"),
    }
}

fn permit(source: RequestSource, p: &Permission, option: &str, reason: Option<&str>) -> Result<AnswerPayload, PayloadError> {
    if !p.options.iter().any(|o| o.id == option) {
        return err(format!("no option `{option}` on this permission"));
    }
    let words = reason.map(str::trim).filter(|r| !r.is_empty());
    if words.is_some() && !source.supports_deny_reason() {
        return err("this permission's answer takes no words: they would never reach the CLI");
    }
    match source {
        RequestSource::ClaudePermission => {}
        RequestSource::CodexApproval => return Ok(AnswerPayload::CodexDecision { decision: option.to_string() }),
        _ => return Ok(AnswerPayload::AgySelected { option: option.to_string() }),
    }
    Ok(match (option, words) {
        (CLAUDE_ALLOW, _) => AnswerPayload::ClaudeAllow,
        (_, Some(words)) => AnswerPayload::ClaudeDeny { message: deny_message(words) },
        (_, None) => AnswerPayload::ClaudeDeny { message: PERMISSION_DENIED.into() },
    })
}

/// Each answered question with its answer, in the card's order; every chosen value must be one of its options.
fn in_question_order<'a>(
    questions: &'a [Question],
    answers: &'a [(String, Answer)],
) -> Result<Vec<(&'a Question, &'a Answer)>, PayloadError> {
    for (i, (key, _)) in answers.iter().enumerate() {
        if !questions.iter().any(|q| &q.key == key) {
            return err(format!("no question `{key}` on this card"));
        }
        if answers[..i].iter().any(|(k, _)| k == key) {
            return err(format!("question `{key}` answered twice"));
        }
    }
    let mut ordered = Vec::new();
    for q in questions {
        let Some((_, a)) = answers.iter().find(|(k, _)| k == &q.key) else { continue };
        if let Some(bad) = a.chosen.iter().find(|v| !q.options.iter().any(|o| &o.value == *v)) {
            return err(format!("`{bad}` is not an option of `{}`", q.key));
        }
        if !q.multi_select && a.chosen.len() > 1 {
            return err(format!("`{}` takes one option", q.key));
        }
        if typed(a).is_some() && q.other.is_none() {
            return err(format!("`{}` takes no typed answer", q.key));
        }
        if a.chosen.is_empty() && typed(a).is_none() {
            return err(format!("`{}` has an empty answer", q.key));
        }
        ordered.push((q, a));
    }
    if ordered.is_empty() {
        return err("no question answered");
    }
    Ok(ordered)
}

fn typed(a: &Answer) -> Option<&str> {
    a.typed.as_deref().map(str::trim).filter(|t| !t.is_empty())
}

fn questions_payload(source: RequestSource, ordered: Vec<(&Question, &Answer)>) -> Result<AnswerPayload, PayloadError> {
    match source {
        RequestSource::AgyInteraction => match ordered.as_slice() {
            [(_, a)] if a.chosen.len() == 1 => Ok(AnswerPayload::AgySelected { option: a.chosen[0].clone() }),
            _ => err("an interaction takes exactly one option"),
        },
        RequestSource::AgyForm => {
            Ok(AnswerPayload::AgyFormAccept { content: ordered.into_iter().flat_map(|(q, a)| form_values(q, a)).collect() })
        }
        RequestSource::CodexQuestion => Ok(AnswerPayload::CodexAnswers {
            answers: ordered
                .into_iter()
                .map(|(q, a)| {
                    let mut said: Vec<String> = q.options.iter().filter(|o| a.chosen.contains(&o.value)).map(|o| o.value.clone()).collect();
                    said.extend(typed(a).map(str::to_owned));
                    (q.key.clone(), said)
                })
                .collect(),
        }),
        // Claude reads one string per question: the chosen labels, then the typed text, joined ", ".
        _ => Ok(AnswerPayload::ClaudeAnswers {
            answers: ordered
                .into_iter()
                .map(|(q, a)| {
                    let mut parts: Vec<&str> = q.options.iter().filter(|o| a.chosen.contains(&o.value)).map(|o| o.label.as_str()).collect();
                    parts.extend(typed(a));
                    (q.key.clone(), parts.join(", "))
                })
                .collect(),
        }),
    }
}

fn form_values(q: &Question, a: &Answer) -> Vec<(String, FormValue)> {
    let mut out = Vec::new();
    if !a.chosen.is_empty() {
        // In option order, as a multi-select's ticks are kept.
        let chosen: Vec<String> = q.options.iter().filter(|o| a.chosen.contains(&o.value)).map(|o| o.value.clone()).collect();
        let value = if q.multi_select { FormValue::List(chosen) } else { FormValue::Text(chosen.concat()) };
        out.push((q.key.clone(), value));
    }
    if let (Some(text), Some(other)) = (typed(a), &q.other) {
        out.push((other.clone(), FormValue::Text(text.to_string())));
    }
    out
}
