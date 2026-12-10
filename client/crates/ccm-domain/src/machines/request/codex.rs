//! Codex's asks as cards: `item/commandExecution/requestApproval`, `item/fileChange/requestApproval` and an MCP tool's
//! approval (`mcpServer/elicitation/request` of kind `mcp_tool_call`) are permissions whose option ids are Codex's own
//! decisions; `item/tool/requestUserInput` is a question card whose answers are option labels or typed text.

use serde::Deserialize;

use crate::backend::request::{
    Permission, PermissionKind, PermissionOption, Question, QuestionOption, RequestBody, RequestCard, RequestSource,
};

/// Run it this once.
pub const CODEX_ACCEPT: &str = "accept";
/// Run it, and what it covers for the rest of the session without asking.
pub const CODEX_ACCEPT_FOR_SESSION: &str = "acceptForSession";
/// Refuse it; the turn goes on.
pub const CODEX_DECLINE: &str = "decline";
/// Refuse it and stop the turn.
pub const CODEX_CANCEL: &str = "cancel";

/// What a permission offers when Codex names no `availableDecisions` (a file change always): allow once, allow for the
/// session, deny.
pub const CODEX_DECISIONS: [&str; 3] = [CODEX_ACCEPT, CODEX_ACCEPT_FOR_SESSION, CODEX_DECLINE];

/// One question of `item/tool/requestUserInput`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawCodexQuestion {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub header: Option<String>,
    #[serde(default)]
    pub question: String,
    /// A typed answer is taken beside the options.
    #[serde(default)]
    pub is_other: bool,
    /// The typed answer is a secret (a password or token).
    #[serde(default)]
    pub is_secret: bool,
    #[serde(default)]
    pub options: Option<Vec<RawCodexOption>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct RawCodexOption {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// What a Codex permission asks about, as the transcript draws the call.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RawCodexApproval {
    /// The call's name as its row has it (`exec_command`, `apply_patch`, `mcp__<server>__<tool>`).
    pub tool: String,
    pub summary: String,
    pub input_json: String,
    pub reason: Option<String>,
    /// The decisions Codex lets the client offer, in its order; empty for the default three.
    pub decisions: Vec<String>,
}

/// A permission card offering the decisions Codex lists that the client knows, in Codex's order, ending on a deny:
/// `decline` when listed, else `cancel`, which every approval takes and which also stops the turn.
pub fn codex_permission(id: &str, raw: RawCodexApproval, agent: Option<String>) -> RequestCard {
    let listed: Vec<&str> =
        if raw.decisions.is_empty() { CODEX_DECISIONS.to_vec() } else { raw.decisions.iter().map(String::as_str).collect() };
    let option = |id: &str, label: &str, kind| PermissionOption { id: id.to_owned(), label: label.to_owned(), kind, warning: None };
    let mut options: Vec<PermissionOption> = listed
        .into_iter()
        .filter_map(|decision| match decision {
            CODEX_ACCEPT => Some(option(decision, "Allow", PermissionKind::AllowOnce)),
            CODEX_ACCEPT_FOR_SESSION => Some(option(decision, "Allow for this session", PermissionKind::AllowAlways)),
            CODEX_DECLINE => Some(option(decision, "Deny", PermissionKind::RejectOnce)),
            _ => None,
        })
        .collect();
    if !options.iter().any(|o| o.kind == PermissionKind::RejectOnce) {
        options.push(option(CODEX_CANCEL, "Deny and stop", PermissionKind::RejectOnce));
    }
    let permission = Permission {
        tool: raw.tool,
        summary: raw.summary,
        input_json: raw.input_json,
        reason: raw.reason.filter(|r| !r.trim().is_empty()),
        default_deny: false,
        options,
    };
    RequestCard { id: id.to_owned(), source: RequestSource::CodexApproval, body: RequestBody::Permission(permission), agent }
}

/// `item/tool/requestUserInput`'s questions as one card, each answered by its `id`; `None` when it asks nothing.
pub fn codex_questions(id: &str, questions: Vec<RawCodexQuestion>, agent: Option<String>) -> Option<RequestCard> {
    let questions: Vec<Question> = questions
        .into_iter()
        .filter(|q| !q.id.is_empty() && !q.question.is_empty())
        .map(|q| {
            let options: Vec<QuestionOption> = q
                .options
                .unwrap_or_default()
                .into_iter()
                .filter(|o| !o.label.is_empty())
                .map(|o| QuestionOption {
                    value: o.label.clone(),
                    label: o.label,
                    description: o.description.filter(|d| !d.is_empty()),
                    preview: None,
                })
                .collect();
            Question {
                other: (q.is_other || options.is_empty()).then(|| q.id.clone()),
                key: q.id,
                header: q.header.filter(|h| !h.is_empty()),
                text: q.question,
                options,
                multi_select: false,
                secret: q.is_secret,
            }
        })
        .collect();
    if questions.is_empty() {
        return None;
    }
    Some(RequestCard { id: id.to_owned(), source: RequestSource::CodexQuestion, body: RequestBody::Questions { questions }, agent })
}
