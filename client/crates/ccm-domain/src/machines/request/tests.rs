//! The request lock's tests: builders and payloads, the card's moves, the lock's flight, and proptest invariants.

mod asks;
mod build;
mod card;
mod codex;
mod invariants;
mod json;
mod lock;
mod payload;
mod secret_box;

use super::*;
use crate::backend::request::{RequestCard, SecurityWarning};

fn q(text: &str, options: &[&str], multi: bool) -> RawQuestion {
    RawQuestion {
        question: text.into(),
        header: Some("Hdr".into()),
        multi_select: Some(multi),
        is_multi_select: None,
        options: options.iter().map(|o| RawOption::Object { label: (*o).into(), description: None, preview: None }).collect(),
    }
}

/// A Claude question card of the given parts.
fn claude_q(id: &str, parts: &[(&str, &[&str], bool)]) -> RequestCard {
    let raw = parts.iter().map(|(t, o, m)| q(t, o, *m)).collect();
    claude_question(id, raw, None).unwrap_or_else(|| panic!("questions build a card"))
}

fn claude_perm(id: &str, default_to_no: bool) -> RequestCard {
    let raw = RawClaudePermission { tool_name: "Bash".into(), default_to_no, ..RawClaudePermission::default() };
    claude_permission(id, raw, RawToolInput { command: Some("rm -rf /tmp/x".into()), ..RawToolInput::default() }, "{}".into())
}

fn agy_opt(id: &str, kind: &str) -> RawAgyOption {
    RawAgyOption { option_id: id.into(), name: format!("{id} name"), kind: kind.into(), meta: None }
}

fn agy_perm(id: &str) -> RequestCard {
    let call = RawAgyToolCall { tool_call_id: "call_1".into(), title: Some("Run ls".into()), kind: Some("execute".into()), name: None };
    let mut always = agy_opt("allow_always", "allow_always");
    always.meta =
        Some(RawAgyOptionMeta { warning: Some(SecurityWarning { title: Some("Careful".into()), message: Some("Runs anything".into()) }) });
    let options = vec![agy_opt("allow_once", "allow_once"), always, agy_opt("reject_once", "reject_once")];
    agy_request_permission(id, call, "{\"cmd\":\"ls\"}".into(), options)
}

fn agy_interaction(id: &str, options: &[&str]) -> RequestCard {
    let call = RawAgyToolCall { tool_call_id: "interaction_7".into(), title: Some("Pick one".into()), kind: None, name: None };
    agy_request_permission(id, call, String::new(), options.iter().map(|o| agy_opt(o, "allow_once")).collect())
}

fn field(key: &str, options: &[&str], kind: &str) -> RawFormField {
    RawFormField {
        key: key.into(),
        title: Some(format!("title of {key}")),
        description: None,
        kind: kind.into(),
        options: options.iter().map(|o| RawFormChoice { value: (*o).into(), label: None }).collect(),
    }
}

/// A form of `n` choice questions, each with a `qN_other`, given in lexical key order as Agy sends them.
fn agy_form_card(id: &str, n: u32) -> RequestCard {
    let mut fields: Vec<RawFormField> =
        (1..=n).flat_map(|i| [field(&format!("q{i}"), &["a", "b", "c"], "string"), field(&format!("q{i}_other"), &[], "string")]).collect();
    fields.sort_by(|a, b| a.key.cmp(&b.key));
    agy_form(id, fields).unwrap_or_else(|| panic!("a form with fields builds a card"))
}

/// Shows the head at `t` with an empty composer and returns the first moment a sending input is taken.
fn shown(lock: &mut RequestLock, t: u64) -> u64 {
    lock.step(LockInput::Shown { now_ms: t, box_text: String::new() });
    t + ARRIVAL_DWELL_MS
}

/// The answers a step sent.
fn answers(step: &LockStep) -> Vec<(&RequestCard, &crate::backend::request::RequestAnswer)> {
    step.effects
        .iter()
        .filter_map(|e| match e {
            LockEffect::Answer { card, answer } => Some((&**card, answer)),
            _ => None,
        })
        .collect()
}
