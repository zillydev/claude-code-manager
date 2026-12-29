//! The facts of a session whose CLI records them by turn and call: models, efforts and tokens, each call's times, exit
//! code and answers, how long each completed turn ran, and what compacted it.

use std::collections::HashMap;

use serde_json::json;

use claude_code_manager_core::session::reader::{tool, Doc, Turn};
use claude_code_manager_core::store::recorded::Recorded;

use super::{CallFacts, Facts, KeySaid, TurnFacts};
use crate::rows::{iso, EventRow};

pub fn recorded(doc: &Doc, r: &Recorded) -> Facts {
    let turns = r
        .turns
        .iter()
        .map(|t| TurnFacts {
            interrupted: t.interrupted,
            model: t.model.clone(),
            effort: t.effort.clone(),
            version: r.version.clone(),
            key_ts: t.key.as_ref().map(|key| key.at),
            key_said: t.key.as_ref().map_or(KeySaid::Nothing, |key| KeySaid::First(key.said.clone())),
            tokens: t.usage.map(|u| u.columns().map(Some)),
            ..TurnFacts::default()
        })
        .collect();
    let mut calls = r
        .calls
        .iter()
        .map(|(id, c)| {
            let exit = c.exit_code.map(|code| ("exit_code".to_string(), json!(code)));
            let agent = c.agent.as_ref().map(|agent| ("agentId".to_string(), json!(agent)));
            let meta = exit.into_iter().chain(agent).collect();
            let facts = CallFacts { called: c.started, answered: c.completed, rejected: Some(c.declined), meta, answers: None };
            (id.clone(), facts)
        })
        .collect::<HashMap<_, _>>();
    for c in doc.turns.iter().flat_map(Turn::calls) {
        if let (Some(facts), Some(answers)) = (calls.get_mut(&c.id), tool::call_answers(c)) {
            facts.answers = Some(answers.values);
        }
    }
    let n = |turn: usize| doc.turns[turn].n;
    let compactions = r.compactions.iter().map(|c| EventRow {
        n: c.after.map(n),
        ts: c.at.map(iso),
        kind: "compaction",
        data: json!({ "trigger": c.trigger, "preTokens": c.context, "postTokens": null, "durationMs": null }).to_string(),
    });
    let events = r
        .completions
        .iter()
        .map(|c| EventRow {
            n: Some(n(c.turn)),
            ts: c.at.map(iso),
            kind: "turn_duration",
            data: json!({ "durationMs": c.duration_ms }).to_string(),
        })
        .chain(compactions)
        .collect();
    Facts {
        cwd: r.cwd.clone(),
        branch: r.branch.clone(),
        stamp: r.forked_from.clone(),
        versions: r.version.iter().cloned().collect(),
        turns,
        calls,
        events,
        tokens: r.loose.columns().map(Some),
    }
}
