//! Every scenario builds, deterministically, and holds together: ids valid and unique, a transcript per row, unique
//! line uuids per file, meta and scripts naming listed sessions, bookmarks naming turns, lineage refs resolving.

use std::collections::{BTreeSet, HashSet};

use ccm_core::fake::data::LIVE_CLOCK_MS;
use ccm_core::fake::{SCENARIOS, ScenarioData, scenario_data};
use ccm_domain::backend::transcript::{Transcript, Turn};
use ccm_domain::{Provider, SessionId, SessionRow};

fn scenario(name: &str) -> ScenarioData {
    scenario_data(name).unwrap_or_else(|| panic!("{name} is listed but not built"))
}

fn uuids(turns: &[Turn]) -> HashSet<&str> {
    turns.iter().flat_map(|t| t.uuids.iter().map(String::as_str)).collect()
}

/// A file's lines are unique, and each turn's head and fork cut are among its own lines.
fn check_turns(what: &str, transcript: &Transcript) {
    let mut seen = HashSet::new();
    for turn in &transcript.turns {
        assert!(turn.uuids.contains(&turn.uuid), "{what}: turn {} is not among its own lines", turn.uuid);
        assert!(turn.fork_uuid.as_ref().is_none_or(|f| turn.uuids.contains(f)), "{what}: fork cut of {} is not its line", turn.uuid);
        for uuid in &turn.uuids {
            assert!(seen.insert(uuid.as_str()), "{what}: line {uuid} twice");
        }
    }
}

fn check_lineage(data: &ScenarioData, row: &SessionRow) {
    let name = data.name;
    let file = |id: &SessionId| data.transcripts.get(id).map(|t| uuids(&t.turns)).unwrap_or_default();
    let refs = &row.lineage;
    for (parent, message) in [(&refs.forked_from, &refs.forked_from_message), (&refs.copied_from, &refs.copied_from_message)] {
        let Some(parent) = parent else {
            assert!(message.is_none(), "{name}: {} names a branch message with no parent", row.id);
            continue;
        };
        assert!(data.rows.iter().any(|r| r.id == *parent), "{name}: {}'s parent {parent} is not listed", row.id);
        let message = message.as_deref().unwrap_or_else(|| panic!("{name}: {} has a parent but no message", row.id));
        assert!(file(parent).contains(message), "{name}: {}'s branch message {message} is not in {parent}", row.id);
    }
    if let Some(boundary) = &refs.fork_boundary {
        assert!(file(&row.id).contains(boundary.as_str()), "{name}: {}'s fork boundary is not its own line", row.id);
    }
}

fn check(data: &ScenarioData) {
    let name = data.name;
    let ids: BTreeSet<&SessionId> = data.rows.iter().map(|r| &r.id).collect();
    assert_eq!(ids.len(), data.rows.len(), "{name}: a session is listed twice");
    assert_eq!(data.transcripts.len(), data.rows.len(), "{name}: a transcript per row, and no other");
    assert!(data.rows.windows(2).all(|w| w[0].mtime_ms >= w[1].mtime_ms), "{name}: rows are not newest first");
    for row in &data.rows {
        assert!(SessionId::new(row.id.as_str()).is_ok());
        let transcript = data.transcripts.get(&row.id).unwrap_or_else(|| panic!("{name}: {} has no transcript", row.id));
        assert_eq!((&transcript.session, transcript.provider), (&row.id, row.provider), "{name}");
        assert_eq!(transcript.title, row.title, "{name}");
        let api_ids = transcript.turns.iter().any(|t| !t.message_ids.is_empty());
        assert_eq!(api_ids, row.provider == Provider::Claude && transcript.turns.len() > 1, "{name}: only Claude lines carry API ids");
        check_turns(&format!("{name}/{}", row.id), transcript);
        let latest = transcript.turns.iter().filter_map(|t| t.at_ms).max().unwrap_or(LIVE_CLOCK_MS);
        assert!(latest < LIVE_CLOCK_MS, "{name}/{}: a scripted CLI's turns must be newer than the file's", row.id);
        check_lineage(data, row);
    }
    let tags: HashSet<&str> = data.meta.tags.iter().map(|t| t.name.as_str()).collect();
    for (key, meta) in &data.meta.sessions {
        let id = SessionId::new(key.as_str()).unwrap_or_else(|e| panic!("{name}: meta key {e}"));
        assert!(ids.contains(&id), "{name}: meta names {key}, which is not listed");
        assert!(meta.tags.iter().all(|t| tags.contains(t.as_str())), "{name}: {key} has an undefined tag");
        let heads: HashSet<&str> = data.transcripts[&id].turns.iter().map(|t| t.uuid.as_str()).collect();
        assert!(meta.bookmarks.iter().all(|b| heads.contains(b.as_str())), "{name}: {key} bookmarks a line that is no turn");
    }
    for (id, script) in &data.scripts {
        let row = data.rows.iter().find(|r| r.id == *id).unwrap_or_else(|| panic!("{name}: script for unlisted {id}"));
        assert_eq!(script.provider, row.provider, "{name}: {id}'s script is for the other CLI");
    }
    let mut prompts = HashSet::new();
    for start in &data.live {
        assert!(data.scripts.contains_key(&start.session), "{name}: {} starts live with no script", start.session);
        assert!(!start.prompts.is_empty(), "{name}: {} starts with no prompt", start.session);
        assert!(start.prompts.iter().all(|(p, _)| prompts.insert(p.clone())), "{name}: a prompt id twice");
    }
    for branch in &data.branches {
        assert!(ids.contains(&branch.session), "{name}: branch of an unlisted session");
        let leaf = branch.branch.as_deref().unwrap_or_else(|| panic!("{name}: a branch view names no leaf"));
        assert!(uuids(&branch.turns).contains(leaf), "{name}: branch leaf {leaf} is not in the branch");
        check_turns(&format!("{name}/branch"), branch);
    }
}

#[test]
fn every_scenario_builds_the_same_and_holds_together() {
    let names: BTreeSet<&str> = SCENARIOS.into_iter().collect();
    assert_eq!(names.len(), SCENARIOS.len());
    for name in SCENARIOS {
        let data = scenario(name);
        assert_eq!(data.name, name);
        assert_eq!(data, scenario(name), "{name} is not deterministic");
        check(&data);
    }
    assert!(scenario_data("nope").is_none());
    assert!(scenario("empty").rows.is_empty());
}

#[test]
fn every_scenario_serializes_through_the_contract() {
    for name in SCENARIOS {
        let data = scenario(name);
        let rows = serde_json::to_string(&data.rows).unwrap_or_else(|e| panic!("{name}: {e}"));
        let back: Vec<SessionRow> = serde_json::from_str(&rows).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(back, data.rows);
        for transcript in data.transcripts.values().chain(&data.branches) {
            let text = serde_json::to_string(transcript).unwrap_or_else(|e| panic!("{name}: {e}"));
            let back: Transcript = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(back, *transcript);
        }
    }
}
