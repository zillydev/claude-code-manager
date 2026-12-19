//! What Claude says about itself: `initialize`'s answer (version, models, commands, plan), `system/commands_changed`,
//! and `get_settings`' `applied` (the model, effort and ultracode that answer next) and whether the user's settings ask for
//! thinking summaries. The account's email and organization are never read.

use ccm_domain::Provider;
use ccm_domain::backend::chat::{Applied, ChatInfo, ModelChoice, SlashCommand};
use serde_json::Value;

use crate::util::str_at;

/// The info in an `initialize` answer; none for an answer without `claude_code_version`.
pub(super) fn from_initialize(answer: &Value) -> Option<ChatInfo> {
    let version = str_at(answer, "claude_code_version")?.to_string();
    let models = items(answer, "models")
        .filter_map(|m| {
            let id = str_at(m, "value")?.to_string();
            let label = str_at(m, "displayName").unwrap_or(&id).to_string();
            let supports = m.get("supportsEffort").and_then(Value::as_bool).unwrap_or(false);
            let efforts = if supports { strings(m.get("supportedEffortLevels")) } else { Vec::new() };
            let description = str_at(m, "description").filter(|d| !d.is_empty()).map(str::to_string);
            let resolved = str_at(m, "resolvedModel").filter(|r| !r.is_empty()).map(str::to_string);
            Some(ModelChoice {
                id,
                label,
                efforts,
                description,
                resolved,
                default_effort: None,
                fast_description: None,
                default_fast: None,
            })
        })
        .collect();
    Some(ChatInfo {
        provider: Provider::Claude,
        version: Some(version),
        models,
        commands: commands(answer.get("commands")),
        modes: Vec::new(),
        account: answer.get("account").and_then(|a| str_at(a, "subscriptionType")).map(str::to_string),
        // Claude runs under the id the client chose (`--session-id`), so there is nothing to rekey.
        session: None,
        // `get_settings` names it.
        default_model: None,
        mid_turn: None,
    })
}

/// A command list (`initialize`'s or `commands_changed`'s), whole; an item without a name is dropped.
pub(super) fn commands(list: Option<&Value>) -> Vec<SlashCommand> {
    list.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| {
            Some(SlashCommand {
                name: str_at(c, "name")?.to_string(),
                description: str_at(c, "description").unwrap_or_default().to_string(),
                argument_hint: str_at(c, "argumentHint").filter(|h| !h.is_empty()).map(str::to_string),
                aliases: strings(c.get("aliases")),
                builtin: c.get("builtin").and_then(Value::as_bool).unwrap_or(false),
            })
        })
        .collect()
}

/// `get_settings`' `applied`: the model, effort and ultracode that answer next (no mode, which it never names);
/// none for any other answer. Ultracode is none unless `ultracodeAvailable` says hosts should offer it.
pub(super) fn applied(answer: &Value) -> Option<Applied> {
    let applied = answer.get("applied")?;
    let offered = applied.get("ultracodeAvailable").and_then(Value::as_bool) == Some(true);
    Some(Applied {
        model: str_at(applied, "model").map(str::to_string),
        effort: str_at(applied, "effort").map(str::to_string),
        mode: None,
        ultracode: offered.then(|| applied.get("ultracode").and_then(Value::as_bool).unwrap_or(false)),
        fast: None,
    })
}

/// `get_settings`' `effective.showThinkingSummaries`: the user's settings ask for thinking summaries.
pub(super) fn wants_summaries(answer: &Value) -> bool {
    answer.get("effective").and_then(|e| e.get("showThinkingSummaries")).and_then(Value::as_bool).unwrap_or(false)
}

fn items<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    v.get(key).and_then(Value::as_array).into_iter().flatten()
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}
