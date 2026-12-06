//! What a Codex rollout says beyond its `Doc`: models, efforts and tokens from its turn contexts and usage records,
//! each call's times and exit code, and how long each completed Codex turn ran.

use serde_json::json;

use claude_code_manager_core::store::codex::Reading;

use super::{CallFacts, Facts, TurnFacts};
use crate::rows::{iso, EventRow};

pub fn codex(r: &Reading) -> Facts {
    let turns = r
        .turns
        .iter()
        .map(|t| TurnFacts {
            interrupted: t.interrupted,
            model: t.model.clone(),
            effort: t.effort.clone(),
            version: r.meta.version.clone(),
            tokens: t.usage.map(|u| u.columns().map(Some)),
            ..TurnFacts::default()
        })
        .collect();
    let calls = r
        .calls
        .iter()
        .map(|(id, c)| {
            let meta = c.exit_code.map(|code| [("exit_code".to_string(), json!(code))].into_iter().collect()).unwrap_or_default();
            (id.clone(), CallFacts { called: c.started, answered: c.completed, rejected: Some(false), meta, answers: None })
        })
        .collect();
    let events = r
        .completions
        .iter()
        .map(|c| EventRow {
            n: Some(r.doc.turns[c.turn].n),
            ts: c.at.map(iso),
            kind: "turn_duration",
            data: json!({ "durationMs": c.duration_ms }).to_string(),
        })
        .collect();
    Facts {
        cwd: r.meta.cwd.clone(),
        branch: r.meta.branch.clone(),
        stamp: r.meta.forked_from.clone(),
        versions: r.meta.version.iter().cloned().collect(),
        turns,
        calls,
        events,
        tokens: [Some(0); 4],
    }
}
