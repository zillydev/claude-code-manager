//! What Codex asks the user, as cards, and the domain's answer payloads as replies. A command or file change to approve
//! is drawn as the call's transcript row draws it (`exec_command`, `apply_patch`); an MCP tool's approval comes as an
//! `mcpServer/elicitation/request` of kind `mcp_tool_call` and is answered as an elicitation; a question card answers
//! `item/tool/requestUserInput` by each question's id. Every reply goes to the request's own JSON-RPC id, which may be
//! `0`.

use ccm_domain::backend::request::{RequestAnswer, RequestCard};
use ccm_domain::machines::request::{
    AnswerPayload, CODEX_ACCEPT, CODEX_CANCEL, CODEX_DECLINE, RawCodexApproval, RawCodexQuestion, codex_permission, codex_questions,
    payload,
};
use serde_json::{Map, Value, json};

use super::items::{file_path, script};
use crate::codex::rpc;
use crate::driver::DriverError;
use crate::util::str_at;

/// How a card's answer goes back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// `{decision}`.
    Approval,
    /// An elicitation's `{action}`.
    Mcp,
    /// `{answers}`.
    Question,
}

/// A card Codex waits on.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::codex) struct OpenAsk {
    pub(super) card: RequestCard,
    /// The request's id exactly as Codex sent it.
    pub(super) wire: Value,
    pub(super) kind: Kind,
    /// The thread that asked: the session's own, or one of its subagents'.
    pub(super) thread: Option<String>,
}

fn open(card: RequestCard, id: &Value, kind: Kind, params: &Value) -> OpenAsk {
    OpenAsk { card, wire: id.clone(), kind, thread: str_at(params, "threadId").map(str::to_owned) }
}

/// `item/commandExecution/requestApproval`: the command as its row heads it, offering what `availableDecisions` lists.
pub(super) fn command(id: &Value, params: &Value, agent: Option<String>) -> OpenAsk {
    let cmd = script(str_at(params, "command").unwrap_or_default());
    let input = json!({"cmd": cmd, "cwd": file_path(str_at(params, "cwd").unwrap_or_default())});
    // A decision that carries an amendment is an object: the client offers none of those.
    let listed = params.get("availableDecisions").and_then(Value::as_array).into_iter().flatten();
    let raw = RawCodexApproval {
        tool: "exec_command".into(),
        summary: cmd,
        input_json: input.to_string(),
        reason: str_at(params, "reason").map(str::to_owned),
        decisions: listed.filter_map(Value::as_str).map(str::to_owned).collect(),
    };
    open(codex_permission(&rpc::id_text(id), raw, agent), id, Kind::Approval, params)
}

/// `item/fileChange/requestApproval`, which names only its item: the change is the `fileChange` item streamed before
/// it, drawn as its first path's patch, the summary naming every path.
pub(super) fn file_change(id: &Value, params: &Value, item: Option<&Value>, agent: Option<String>) -> OpenAsk {
    let mut changes: Vec<&Value> = item.and_then(|i| i.get("changes")).and_then(Value::as_array).into_iter().flatten().collect();
    changes.sort_by_key(|c| str_at(c, "path").unwrap_or_default().to_owned());
    let paths: Vec<&str> = changes.iter().filter_map(|c| str_at(c, "path")).collect();
    let input = changes.first().map_or_else(
        || json!({}),
        |c| {
            let kind = c.pointer("/kind/type").and_then(Value::as_str).unwrap_or_default();
            json!({"path": str_at(c, "path").unwrap_or_default(), "kind": kind, "unified_diff": str_at(c, "diff").unwrap_or_default()})
        },
    );
    let summary = match paths.as_slice() {
        [] | [_] => paths.first().map(|p| (*p).to_owned()).unwrap_or_default(),
        many => format!("{} files: {}", many.len(), many.join(", ")),
    };
    let grant = str_at(params, "grantRoot").map(|root| format!("Codex asks to write under {root} for the rest of the session."));
    let raw = RawCodexApproval {
        tool: "apply_patch".into(),
        summary,
        input_json: input.to_string(),
        reason: str_at(params, "reason").map(str::to_owned).or(grant),
        decisions: Vec::new(),
    };
    open(codex_permission(&rpc::id_text(id), raw, agent), id, Kind::Approval, params)
}

/// An MCP tool's approval; `None` for any other elicitation, which the client declines.
pub(super) fn mcp(id: &Value, params: &Value, agent: Option<String>) -> Option<OpenAsk> {
    let meta = params.get("_meta")?;
    if str_at(meta, "codex_approval_kind") != Some("mcp_tool_call") {
        return None;
    }
    let tool = format!("mcp__{}__{}", str_at(params, "serverName").unwrap_or_default(), str_at(meta, "tool_name").unwrap_or_default());
    let raw = RawCodexApproval {
        tool,
        summary: str_at(meta, "tool_description").unwrap_or_default().to_owned(),
        input_json: meta.get("tool_params").cloned().unwrap_or_else(|| json!({})).to_string(),
        reason: None,
        decisions: vec![CODEX_ACCEPT.into(), CODEX_DECLINE.into()],
    };
    Some(open(codex_permission(&rpc::id_text(id), raw, agent), id, Kind::Mcp, params))
}

/// `item/tool/requestUserInput`; `None` when it asks no question the card can show.
pub(super) fn question(id: &Value, params: &Value, agent: Option<String>) -> Option<OpenAsk> {
    let raw = params.get("questions").and_then(Value::as_array).into_iter().flatten();
    let raw: Vec<RawCodexQuestion> = raw.filter_map(|q| serde_json::from_value(q.clone()).ok()).collect();
    let card = codex_questions(&rpc::id_text(id), raw, agent)?;
    Some(open(card, id, Kind::Question, params))
}

/// An elicitation the client shows no card for.
pub(super) fn declined() -> Value {
    json!({"action": "decline"})
}

/// A question the client shows no card for, or one dismissed: no answer, which the model reads as the user's silence.
pub(super) fn unanswered() -> Value {
    json!({"answers": {}})
}

/// The reply to `ask` for `answer`.
pub(super) fn reply(ask: &OpenAsk, answer: &RequestAnswer) -> Result<Value, DriverError> {
    Ok(match payload(&ask.card, answer).map_err(|e| DriverError::Unsupported(e.to_string()))? {
        AnswerPayload::CodexDecision { decision } => decided(ask.kind, &decision),
        AnswerPayload::CodexAnswers { answers } => {
            let answers: Map<String, Value> = answers.into_iter().map(|(id, said)| (id, json!({"answers": said}))).collect();
            json!({"answers": answers})
        }
        other => return Err(DriverError::Unsupported(format!("{other:?} is no answer Codex takes"))),
    })
}

/// The reply to an ask the turn's Stop withdraws: a refusal that stops the turn, or no answer.
pub(super) fn cancel(ask: &OpenAsk) -> Value {
    match ask.kind {
        Kind::Question => unanswered(),
        kind => decided(kind, CODEX_CANCEL),
    }
}

fn decided(kind: Kind, decision: &str) -> Value {
    match kind {
        Kind::Mcp => {
            let action = match decision {
                CODEX_DECLINE => "decline",
                CODEX_CANCEL => "cancel",
                _ => "accept",
            };
            json!({"action": action, "content": null})
        }
        _ => json!({"decision": decision}),
    }
}
