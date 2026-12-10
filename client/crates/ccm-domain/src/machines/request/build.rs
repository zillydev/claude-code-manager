//! Raw asks, as a driver parsed them off the wire, turned into `RequestCard`s. The raw question and option shapes
//! deserialize straight from the CLIs' JSON; fields that need JSON text (a tool's input) are passed in beside them.

use std::sync::OnceLock;

use regex::Regex;
use serde::Deserialize;

use crate::backend::request::{
    Permission, PermissionKind, PermissionOption, Question, QuestionOption, RequestBody, RequestCard, RequestSource, SecurityWarning,
    form_field,
};

/// One question of Claude's `AskUserQuestion` input (Agy's `ask_question` spells `multiSelect` as `is_multi_select`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct RawQuestion {
    #[serde(default)]
    pub question: String,
    #[serde(default)]
    pub header: Option<String>,
    #[serde(default, rename = "multiSelect")]
    pub multi_select: Option<bool>,
    #[serde(default)]
    pub is_multi_select: Option<bool>,
    #[serde(default)]
    pub options: Vec<RawOption>,
}

/// An option as an object, or a bare string that is its label (Agy).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum RawOption {
    Label(String),
    Object {
        label: String,
        #[serde(default)]
        description: Option<String>,
        /// Claude's markdown preview, shown while the option is highlighted.
        #[serde(default)]
        preview: Option<String>,
    },
}

/// The `request` object of Claude's `can_use_tool` for any tool but a parseable `AskUserQuestion`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct RawClaudePermission {
    #[serde(default)]
    pub tool_name: String,
    #[serde(default)]
    pub decision_reason: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub default_to_no: bool,
    #[serde(default)]
    pub requires_user_interaction: bool,
    #[serde(default)]
    pub agent_id: Option<String>,
}

/// The parts of a tool call's input that say what it would do, read as strings by the driver.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RawToolInput {
    pub description: Option<String>,
    pub command: Option<String>,
    pub file_path: Option<String>,
    pub path: Option<String>,
    pub url: Option<String>,
}

/// `session/request_permission`'s `toolCall`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawAgyToolCall {
    #[serde(default)]
    pub tool_call_id: String,
    /// agy's own tool name (`run_command`), shown before ACP's generic `kind`.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    /// ACP's tool kind (`execute`, `edit`, `read`, …).
    #[serde(default)]
    pub kind: Option<String>,
}

/// One of `session/request_permission`'s `options`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawAgyOption {
    pub option_id: String,
    #[serde(default)]
    pub name: String,
    /// `allow_once`, `allow_always`, `reject_once`, `reject_always`.
    #[serde(default)]
    pub kind: String,
    #[serde(default, rename = "_meta")]
    pub meta: Option<RawAgyOptionMeta>,
}

/// An option's `_meta`: only the security warning is read.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct RawAgyOptionMeta {
    #[serde(default, rename = "agy.security.warning")]
    pub warning: Option<SecurityWarning>,
}

/// One property of an Agy `elicitation` form's schema, keyed `qN` or `qN_other`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RawFormField {
    pub key: String,
    pub title: Option<String>,
    pub description: Option<String>,
    /// The schema `type`: `array` is a multi-select, anything else picks one value or takes text.
    pub kind: String,
    /// The `enum` values (or `oneOf` consts with their titles).
    pub options: Vec<RawFormChoice>,
}

/// One allowed value of a form field: what is sent back, and what the card shows when it differs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RawFormChoice {
    pub value: String,
    pub label: Option<String>,
}

/// Claude's `AskUserQuestion`; `None` when it carries no question or one without its text, which the driver then asks
/// as a permission.
pub fn claude_question(id: &str, questions: Vec<RawQuestion>, agent: Option<String>) -> Option<RequestCard> {
    if questions.is_empty() || questions.iter().any(|q| q.question.is_empty()) {
        return None;
    }
    let questions = questions
        .into_iter()
        .map(|q| Question {
            multi_select: q.multi_select.or(q.is_multi_select).unwrap_or(false),
            // Claude takes typed text as the question's own answer, stored under the question.
            other: Some(q.question.clone()),
            key: q.question.clone(),
            header: q.header.filter(|h| !h.is_empty()),
            text: q.question,
            options: q.options.into_iter().map(option).collect(),
            secret: false,
        })
        .collect();
    Some(RequestCard { id: id.to_string(), source: RequestSource::ClaudeQuestion, body: RequestBody::Questions { questions }, agent })
}

fn option(raw: RawOption) -> QuestionOption {
    match raw {
        RawOption::Label(label) => QuestionOption { value: label.clone(), label, description: None, preview: None },
        RawOption::Object { label, description, preview } => {
            QuestionOption { value: label.clone(), label, description: description.filter(|d| !d.is_empty()), preview }
        }
    }
}

/// The option id of a Claude permission's Allow.
pub const CLAUDE_ALLOW: &str = "allow";
/// The option id of a Claude permission's Deny.
pub const CLAUDE_DENY: &str = "deny";

/// Claude's `can_use_tool` permission; `input_json` is the raw input. Its summary is the first of Claude's own title or
/// description, then the input's description, command, path or URL, else the tool's name.
pub fn claude_permission(id: &str, raw: RawClaudePermission, input: RawToolInput, input_json: String) -> RequestCard {
    let said = [raw.title, raw.description, input.description, input.command, input.file_path, input.path, input.url];
    let summary = said.into_iter().flatten().map(|s| first_line(&s)).find(|l| !l.is_empty()).unwrap_or_else(|| raw.tool_name.clone());
    let options = vec![
        PermissionOption { id: CLAUDE_ALLOW.into(), label: "Allow".into(), kind: PermissionKind::AllowOnce, warning: None },
        PermissionOption { id: CLAUDE_DENY.into(), label: "Deny".into(), kind: PermissionKind::RejectOnce, warning: None },
    ];
    let permission = Permission {
        tool: raw.tool_name,
        summary,
        input_json,
        reason: raw.decision_reason.map(|r| strip_ansi(&r)).filter(|r| !r.trim().is_empty()),
        default_deny: raw.default_to_no || raw.requires_user_interaction,
        options,
    };
    RequestCard {
        id: id.to_string(),
        source: RequestSource::ClaudePermission,
        body: RequestBody::Permission(permission),
        agent: raw.agent_id,
    }
}

/// Agy's `session/request_permission`: a tool call id starting `interaction_` is a single-choice question answered
/// with an option id, anything else an approval. `id` is the JSON-RPC id as text.
pub fn agy_request_permission(id: &str, call: RawAgyToolCall, input_json: String, options: Vec<RawAgyOption>) -> RequestCard {
    if call.tool_call_id.starts_with("interaction_") {
        let options = options
            .into_iter()
            .map(|o| QuestionOption {
                label: if o.name.is_empty() { o.option_id.clone() } else { o.name },
                value: o.option_id,
                description: None,
                preview: None,
            })
            .collect();
        let question = Question {
            text: call.title.unwrap_or_default(),
            key: call.tool_call_id,
            header: None,
            options,
            multi_select: false,
            other: None,
            secret: false,
        };
        let body = RequestBody::Questions { questions: vec![question] };
        return RequestCard { id: id.to_string(), source: RequestSource::AgyInteraction, body, agent: None };
    }
    let title = call.title.unwrap_or_default();
    let permission = Permission {
        tool: [call.name, call.kind].into_iter().flatten().find(|t| !t.is_empty()).unwrap_or_else(|| "tool".into()),
        summary: first_line(&title),
        input_json,
        reason: None,
        default_deny: false,
        options: options.into_iter().filter_map(agy_option).collect(),
    };
    RequestCard { id: id.to_string(), source: RequestSource::AgyPermission, body: RequestBody::Permission(permission), agent: None }
}

/// `None` for a kind ACP does not define: what selecting it means is unknown (it may approve), so it is never offered.
fn agy_option(o: RawAgyOption) -> Option<PermissionOption> {
    let kind = match o.kind.as_str() {
        "allow_once" => PermissionKind::AllowOnce,
        "allow_always" => PermissionKind::AllowAlways,
        "reject_once" => PermissionKind::RejectOnce,
        "reject_always" => PermissionKind::RejectAlways,
        _ => return None,
    };
    let label = if o.name.is_empty() { o.option_id.clone() } else { o.name };
    Some(PermissionOption { id: o.option_id, label, kind, warning: o.meta.and_then(|m| m.warning) })
}

/// Agy's `elicitation` form: one question per `qN` field in numeric order, each `qN_other` folded into its question's
/// `other`. A field with no choices takes text under its own key. `None` when the form has no `qN` field.
pub fn agy_form(id: &str, fields: Vec<RawFormField>) -> Option<RequestCard> {
    let mut numbered: Vec<(u32, bool, RawFormField)> =
        fields.into_iter().filter_map(|f| form_field(&f.key).map(|(n, other)| (n, other, f))).collect();
    numbered.sort_by_key(|(n, other, _)| (*n, *other));
    numbered.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
    let mut questions: Vec<(u32, Question)> = Vec::new();
    for (n, is_other, field) in numbered {
        if is_other {
            match questions.last_mut() {
                // A text field already takes its typed answer under its own key.
                Some((last, q)) if *last == n => {
                    if !q.options.is_empty() {
                        q.other = Some(field.key);
                    }
                }
                // A free-text field with no question of its own is a question of its own.
                _ => questions.push((n, form_question(field, true))),
            }
        } else {
            questions.push((n, form_question(field, false)));
        }
    }
    if questions.is_empty() {
        return None;
    }
    let questions = questions.into_iter().map(|(_, q)| q).collect();
    Some(RequestCard { id: id.to_string(), source: RequestSource::AgyForm, body: RequestBody::Questions { questions }, agent: None })
}

fn form_question(field: RawFormField, text_only: bool) -> Question {
    let options: Vec<QuestionOption> = if text_only {
        Vec::new()
    } else {
        field
            .options
            .into_iter()
            .map(|c| QuestionOption { label: c.label.unwrap_or_else(|| c.value.clone()), value: c.value, description: None, preview: None })
            .collect()
    };
    let text = field.title.or(field.description).unwrap_or_else(|| field.key.clone());
    Question {
        other: options.is_empty().then(|| field.key.clone()),
        multi_select: field.kind == "array",
        key: field.key,
        header: None,
        text,
        options,
        secret: false,
    }
}

fn first_line(text: &str) -> String {
    text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default().to_string()
}

/// Terminal text as a terminal shows it, unstyled: escapes (CSI, OSC, charset and other `ESC` sequences) dropped and a
/// `\r`-redrawn line reduced to its last redraw. `decision_reason` may carry both.
pub fn strip_ansi(text: &str) -> String {
    static ESCAPES: OnceLock<Option<Regex>> = OnceLock::new();
    let escapes = ESCAPES.get_or_init(|| Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]?|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)?|\x1b[ -/]*[0-~]?").ok());
    let plain = match escapes {
        Some(re) => re.replace_all(text, "").into_owned(),
        None => text.replace('\x1b', ""),
    };
    // A `\r` with nothing after it on its line redraws nothing.
    let lines: Vec<&str> = plain.split('\n').map(|line| line.split('\r').rev().find(|s| !s.is_empty()).unwrap_or_default()).collect();
    lines.join("\n")
}
