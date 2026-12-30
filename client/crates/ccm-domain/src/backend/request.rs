//! One card model for everything a CLI asks the user: Claude's `AskUserQuestion` and permission `can_use_tool`
//! requests, Agy's `interaction_*` single-choice questions and permissions on `session/request_permission`, and Agy's
//! `elicitation` forms (`qN` / `qN_other`), Codex's approvals and `requestUserInput` questions, and OpenCode's permission
//! requests and forms. `machines::request` turns raw asks into these and locks their answers.

use serde::{Deserialize, Serialize};

/// Where a card came from, so the driver answers it on the right wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestSource {
    /// `can_use_tool` for `AskUserQuestion`.
    ClaudeQuestion,
    /// `can_use_tool` for any other tool.
    ClaudePermission,
    /// `session/request_permission` whose tool call id starts with `interaction_`: a question, not an approval.
    AgyInteraction,
    /// `session/request_permission` for a tool call.
    AgyPermission,
    /// `elicitation` with `mode: "form"` (`ask_question`).
    AgyForm,
    /// A command, file change or MCP tool call Codex asks to run; the option ids are its decisions.
    CodexApproval,
    /// `item/tool/requestUserInput`.
    CodexQuestion,
    /// `request_user_input_async`: Codex works on and takes the next prompt as the answer. Only a window makes this card.
    CodexAsk,
    /// `permission.asked`; the option ids are its replies (`once`, `always`, `reject`).
    OpenCodePermission,
    /// `form.created`.
    OpenCodeForm,
}

impl RequestSource {
    /// A deny can carry the user's words to the CLI: Claude's `{behavior: "deny", message}`, OpenCode's `reject` with a
    /// `message`. Codex's decisions and ACP's `optionId` carry none, so their cards never ask for any.
    pub fn supports_deny_reason(self) -> bool {
        match self {
            RequestSource::ClaudePermission | RequestSource::OpenCodePermission => true,
            RequestSource::ClaudeQuestion
            | RequestSource::AgyInteraction
            | RequestSource::AgyPermission
            | RequestSource::AgyForm
            | RequestSource::CodexApproval
            | RequestSource::CodexQuestion
            | RequestSource::CodexAsk
            | RequestSource::OpenCodeForm => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestCard {
    /// The wire id: Claude's `request_id`, Agy's JSON-RPC id (as text), OpenCode's `per_…` or `frm_…`.
    pub id: String,
    pub source: RequestSource,
    pub body: RequestBody,
    /// A subagent asked (Claude `agent_id`).
    pub agent: Option<String>,
    /// Background work owns this request, so a turn ending cannot withdraw it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub detached: bool,
}

impl RequestCard {
    /// Requests belong to the turn unless the driver identifies detached work.
    pub fn new(id: &str, source: RequestSource, body: RequestBody, agent: Option<String>) -> Self {
        Self { id: id.to_owned(), source, body, agent, detached: false }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RequestBody {
    /// One or more questions, answered part by part.
    Questions {
        questions: Vec<Question>,
    },
    Permission(Permission),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    /// The key its answer is stored under: the question text (Claude), the option set's id (Agy interaction), `qN` (form).
    pub key: String,
    pub header: Option<String>,
    pub text: String,
    pub options: Vec<QuestionOption>,
    pub multi_select: bool,
    /// A free-text answer is allowed; for a form, the paired `qN_other` field it is written back to.
    pub other: Option<String>,
    /// Its typed answer is a secret (Codex `isSecret`): drawn masked and never kept outside the card.
    #[serde(default)]
    pub secret: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionOption {
    /// What the answer sends: Claude the label, Agy the `optionId`.
    pub value: String,
    pub label: String,
    pub description: Option<String>,
    /// Claude's markdown preview of the option.
    pub preview: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Permission {
    pub tool: String,
    /// A one-line summary of what the tool would do.
    pub summary: String,
    /// The raw input, as JSON text, for the details view.
    pub input_json: String,
    /// Why the CLI asks (Claude `decision_reason`, ANSI stripped).
    pub reason: Option<String>,
    /// The card starts on Deny and refuses a bare `1` (Claude `default_to_no` / `requires_user_interaction`).
    pub default_deny: bool,
    /// Agy's options (`allow_once`, `allow_always`, `reject_once`, …); Claude's are Allow and Deny.
    pub options: Vec<PermissionOption>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionOption {
    pub id: String,
    pub label: String,
    pub kind: PermissionKind,
    /// `_meta["agy.security.warning"]` on an `allow_always` option, shown on the card.
    pub warning: Option<SecurityWarning>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionKind {
    AllowOnce,
    AllowAlways,
    RejectOnce,
    RejectAlways,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecurityWarning {
    pub title: Option<String>,
    pub message: Option<String>,
}

/// The user's answer to a card.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RequestAnswer {
    /// Each question's answer by its `key`: chosen option values (several for multi-select), and typed text.
    Answers { answers: Vec<(String, Answer)> },
    /// Pick a permission option by id (Claude: `allow` or `deny`).
    Permit { option: String, reason: Option<String> },
    /// Dismiss without answering (deny; the turn goes on unless `interrupt`).
    Dismiss { reason: Option<String>, interrupt: bool },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    pub chosen: Vec<String>,
    pub typed: Option<String>,
}

/// Where an Agy form field belongs: `q3` is question 3, `q3_other` its free-text answer. Fields arrive in lexical
/// order (`q1`, `q10`, `q2`), so callers order questions by this number, never by key. `None` for any other key.
pub fn form_field(key: &str) -> Option<(u32, bool)> {
    let rest = key.strip_prefix('q')?;
    let (digits, other) = match rest.strip_suffix("_other") {
        Some(digits) => (digits, true),
        None => (rest, false),
    };
    let valid = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) && !digits.starts_with('0');
    if valid { digits.parse().ok().map(|n| (n, other)) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_fields_are_numbered_not_lexical() {
        let mut keys = vec!["q10", "q2_other", "q1", "q2", "q10_other", "title", "q0", "q01", "q_other", "qx"];
        keys.retain(|k| form_field(k).is_some());
        keys.sort_by_key(|k| form_field(k));
        assert_eq!(keys, ["q1", "q2", "q2_other", "q10", "q10_other"]);
        assert_eq!(form_field("q7_other"), Some((7, true)));
    }
}
