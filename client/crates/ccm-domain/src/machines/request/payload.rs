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
    /// OpenCode's `{decision, message}` to a permission request. A `reject` without a message ends the whole turn.
    OpenCodeReply { decision: String, message: Option<String> },
    /// OpenCode's `{answer: {<field>: value}}`: typed text goes under its field's own key, beside what was chosen.
    OpenCodeForm { answer: Vec<(String, FormValue)> },
    /// OpenCode's form cancelled with why. Without a message the whole turn ends.
    OpenCodeFormCancel { message: Option<String> },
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

/// OpenCode's reply that refuses a permission request.
const OPENCODE_REJECT: &str = "reject";

/// A deny carrying what the user said to do instead, in the TUI's own words.
pub fn deny_message(text: &str) -> String {
    format!(
        "The user doesn't want to proceed with this tool use. The tool use was rejected (eg. if it was a file edit, the new_string was NOT \
         written to the file). To tell you how to proceed, the user said:\n{text}"
    )
}

const ASKS_PERMISSION: &str = "this source asks permissions, never questions";
const ASKS_QUESTIONS: &str = "this source asks questions, never permissions";
const TAKES_A_PROMPT: &str = "this source is answered by a prompt, never on its request";

fn err<T>(why: impl Into<String>) -> Result<T, PayloadError> {
    Err(PayloadError(why.into()))
}

/// The payload for `answer` to `card`. `Dismiss`'s `interrupt` is the driver's to act on after sending it, but for
/// OpenCode, whose turn ends with a refusal that says nothing.
pub fn payload(card: &RequestCard, answer: &RequestAnswer) -> Result<AnswerPayload, PayloadError> {
    match (&card.body, answer) {
        (RequestBody::Questions { questions }, RequestAnswer::Answers { answers }) => {
            let ordered = in_question_order(questions, answers)?;
            questions_payload(card.source, ordered)
        }
        (RequestBody::Questions { .. }, RequestAnswer::Dismiss { interrupt, .. }) => match card.source {
            RequestSource::ClaudeQuestion => Ok(AnswerPayload::ClaudeDeny { message: QUESTION_DISMISSED.into() }),
            RequestSource::AgyForm => Ok(AnswerPayload::AgyFormDecline),
            RequestSource::AgyInteraction => Ok(AnswerPayload::AgyCancelled),
            RequestSource::CodexQuestion => Ok(AnswerPayload::CodexAnswers { answers: Vec::new() }),
            RequestSource::OpenCodeForm => {
                Ok(AnswerPayload::OpenCodeFormCancel { message: (!interrupt).then(|| QUESTION_DISMISSED.to_owned()) })
            }
            RequestSource::CodexAsk => err(TAKES_A_PROMPT),
            RequestSource::ClaudePermission
            | RequestSource::AgyPermission
            | RequestSource::CodexApproval
            | RequestSource::OpenCodePermission => err(ASKS_PERMISSION),
        },
        (RequestBody::Permission(p), RequestAnswer::Permit { option, reason }) => permit(card.source, p, option, reason.as_deref()),
        (RequestBody::Permission(p), RequestAnswer::Dismiss { reason, interrupt }) => {
            let reject = p.options.iter().find(|o| o.kind == PermissionKind::RejectOnce).map(|o| o.id.as_str());
            match card.source {
                RequestSource::ClaudePermission => permit(card.source, p, CLAUDE_DENY, reason.as_deref()),
                RequestSource::CodexApproval => Ok(AnswerPayload::CodexDecision { decision: reject.unwrap_or(CODEX_CANCEL).to_owned() }),
                RequestSource::AgyPermission => {
                    Ok(reject.map_or(AnswerPayload::AgyCancelled, |id| AnswerPayload::AgySelected { option: id.to_owned() }))
                }
                RequestSource::OpenCodePermission if *interrupt => {
                    Ok(AnswerPayload::OpenCodeReply { decision: OPENCODE_REJECT.to_owned(), message: None })
                }
                RequestSource::OpenCodePermission => permit(card.source, p, OPENCODE_REJECT, reason.as_deref()),
                RequestSource::ClaudeQuestion
                | RequestSource::AgyInteraction
                | RequestSource::AgyForm
                | RequestSource::CodexQuestion
                | RequestSource::CodexAsk
                | RequestSource::OpenCodeForm => err(ASKS_QUESTIONS),
            }
        }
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
        RequestSource::ClaudePermission => Ok(match (option, words) {
            (CLAUDE_ALLOW, _) => AnswerPayload::ClaudeAllow,
            (_, Some(words)) => AnswerPayload::ClaudeDeny { message: deny_message(words) },
            (_, None) => AnswerPayload::ClaudeDeny { message: PERMISSION_DENIED.into() },
        }),
        RequestSource::AgyPermission => Ok(AnswerPayload::AgySelected { option: option.to_string() }),
        RequestSource::CodexApproval => Ok(AnswerPayload::CodexDecision { decision: option.to_string() }),
        RequestSource::OpenCodePermission => Ok(AnswerPayload::OpenCodeReply {
            decision: option.to_owned(),
            message: (option == OPENCODE_REJECT).then(|| words.unwrap_or(PERMISSION_DENIED).to_owned()),
        }),
        RequestSource::ClaudeQuestion
        | RequestSource::AgyInteraction
        | RequestSource::AgyForm
        | RequestSource::CodexQuestion
        | RequestSource::CodexAsk
        | RequestSource::OpenCodeForm => err(ASKS_QUESTIONS),
    }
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
        RequestSource::ClaudeQuestion => Ok(AnswerPayload::ClaudeAnswers {
            answers: ordered
                .into_iter()
                .map(|(q, a)| {
                    let mut parts: Vec<&str> = q.options.iter().filter(|o| a.chosen.contains(&o.value)).map(|o| o.label.as_str()).collect();
                    parts.extend(typed(a));
                    (q.key.clone(), parts.join(", "))
                })
                .collect(),
        }),
        RequestSource::OpenCodeForm => {
            Ok(AnswerPayload::OpenCodeForm { answer: ordered.into_iter().map(|(q, a)| (q.key.clone(), field_value(q, a))).collect() })
        }
        RequestSource::CodexAsk => err(TAKES_A_PROMPT),
        RequestSource::ClaudePermission
        | RequestSource::AgyPermission
        | RequestSource::CodexApproval
        | RequestSource::OpenCodePermission => err(ASKS_PERMISSION),
    }
}

/// The one value an OpenCode field takes: what was chosen, in option order, then the typed text.
fn field_value(q: &Question, a: &Answer) -> FormValue {
    let mut said: Vec<String> = q.options.iter().filter(|o| a.chosen.contains(&o.value)).map(|o| o.value.clone()).collect();
    said.extend(typed(a).map(str::to_owned));
    if q.multi_select { FormValue::List(said) } else { FormValue::Text(said.join(", ")) }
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
