use std::collections::BTreeMap;

use ccm_domain::backend::automations::*;
use claude_code_manager_core::automations::config::Snapshot;
use claude_code_manager_core::automations::history::Entry;
use claude_code_manager_core::automations::plan::{Active, Outcome, Phase, Record, SessionLink, Slot};
use serde_json::json;
use uuid::Uuid;

use super::runs::History;

const RUN: Uuid = Uuid::from_u128(14);

fn link(session: &str, canonical: Option<&str>, attempt: u32) -> SessionLink {
    SessionLink { session: session.into(), canonical_id: canonical.map(str::to_owned), attempt, extra: Default::default() }
}

fn entry(number: u64, attempt: u32, transition: &str, at_ms: i64, outcome: Option<Outcome>) -> Entry {
    let run_id = Uuid::from_u128(u128::from(number));
    let slot = Some(Slot::new(Uuid::nil(), 1, 1_000 * number as i64, None));
    let sessions = vec![];
    Entry { number, run_id, attempt, transition: transition.into(), at_ms, slot, outcome, sessions, extra: Default::default() }
}

fn with(mut entry: Entry, extra: serde_json::Value) -> Entry {
    let Some(extra) = extra.as_object().cloned() else { panic!("extra is an object") };
    entry.extra.extend(extra);
    entry
}

fn active(run: Uuid, phase: Phase, attempt: u32) -> Active {
    let config = "command=['true']\n[policy]\nretries=2";
    let config = Snapshot::parse(config, Default::default()).unwrap_or_else(|e| panic!("{e:#}"));
    let mut record = Record { applied: Some(config), ..Record::default() };
    record.manual(run).unwrap_or_else(|e| panic!("{e:#}"));
    let Some(mut active) = record.active else { panic!("no active run") };
    (active.phase, active.attempt) = (phase, attempt);
    active
}

#[test]
fn a_history_folds_into_runs_and_their_attempts() {
    let fetch = json!({"reports": [], "reason": "exit 128"});
    let merged = json!({"reports": [{"summary": "Updated", "key": null, "outcome": "attention"}, {"summary": "later", "key": null, "outcome": "quiet"}]});
    let mut done = with(entry(14, 2, "settled", 60, Some(Outcome::Attention)), merged);
    done.sessions = vec![link("minted", Some("renamed"), 2)];
    let history = History::new(&[
        entry(13, 1, "settled", 5, Some(Outcome::Missed)),
        entry(14, 1, "started", 10, None),
        with(entry(14, 1, "settled", 20, Some(Outcome::Failed)), fetch),
        entry(14, 2, "started", 50, None),
        done,
    ]);
    let runs = history.with(None);
    assert_eq!(runs.iter().map(|r| (r.number, r.status)).collect::<Vec<_>>(), [(14, RunStatus::Attention), (13, RunStatus::Missed)]);
    assert!(runs[1].attempts.is_empty(), "a missed slot ran nothing");
    assert_eq!((runs[0].due_ms(), runs[0].says()), (14_000, Some("Updated")), "the report that says how it ended speaks for it");
    let [first, second] = runs[0].attempts.as_slice() else { panic!("{:?}", runs[0].attempts) };
    assert_eq!((first.says(), first.started_ms, first.ended_ms), (Some("exit 128"), Some(10), Some(20)));
    assert_eq!((second.sessions[0].as_str(), second.status), ("renamed", RunStatus::Attention));

    let mut linked = BTreeMap::new();
    history.link(Uuid::nil(), None, &mut linked);
    for id in ["minted", "renamed"] {
        assert_eq!(linked[id].run.as_ref().map(|r| (r.number, r.attempt)), Some((14, 2)), "{id}");
    }
}

#[test]
fn the_active_run_stands_as_its_record_says_over_its_past_attempts() {
    let failed = with(entry(14, 1, "settled", 20, Some(Outcome::Failed)), json!({"reports": [], "reason": "timeout"}));
    let history = History::new(&[entry(14, 1, "started", 10, None), failed]);
    let mut retrying = active(RUN, Phase::RetryWait, 1);
    retrying.retry_at = Some(99);
    let run = history.active(&retrying);
    assert_eq!((run.status, run.retry_ms, run.attempts.len()), (RunStatus::Retrying, Some(99), 1));
    assert_eq!(run.attempts[0].status, RunStatus::Failed);

    let mut waiting = active(RUN, Phase::Waiting, 2);
    waiting.sessions = vec![link("one", None, 1), link("two", None, 2)];
    let run = history.active(&waiting);
    let sessions: Vec<_> = run.sessions().map(|s| s.as_str()).collect();
    assert_eq!((run.number, run.status, sessions), (14, RunStatus::Waiting, vec!["two"]), "the history keeps the first attempt's");
    let fresh = history.active(&active(Uuid::from_u128(15), Phase::Pending, 1));
    assert_eq!((fresh.number, fresh.slot_ms), (15, None), "one not started yet takes the next number");
    assert_eq!(history.with(Some(&waiting)).len(), 1, "a run is listed once");
    assert_eq!(history.latest(Some(&waiting)), None);
}

#[test]
fn a_settled_rekey_marks_the_canonical_session_in_another_workspace() -> Result<(), Box<dyn std::error::Error>> {
    use crate::persist::ConfigDir;
    use ccm_domain::{Provider, SessionId, SessionRow};
    use claude_code_manager_core::registry::{RegistryStore, testkit};

    let temp = tempfile::tempdir()?;
    let dir = ConfigDir::new(temp.path().join("config"));
    let registry = RegistryStore::new(dir.path());
    testkit::space(&registry, "dev", &temp.path().join("space"))?;
    let (id, _) = registry.init_automation("dev", "scheduled", None)?;
    let (_, other) = registry.create("dev", "regular", &[])?;
    let history = registry.automations().history(id);
    let mut done = entry(14, 1, "settled", 40, Some(Outcome::Quiet));
    done.sessions = vec![link("provisional", None, 1)];
    history.append(&done)?;

    let mut rows = [SessionRow {
        id: SessionId::new("canonical")?,
        machine: Default::default(),
        title: String::new(),
        has_generated_title: false,
        project: other.name,
        state: Default::default(),
        provider: Provider::Codex,
        cwd: Some(other.path.display().to_string()),
        git_branch: None,
        file_path: String::new(),
        mtime_ms: 50,
        last_event_ms: None,
        latest_prompt: None,
        awaiting_input: false,
        open_asks: Vec::new(),
        total_tokens: 0,
        model: None,
        effort: None,
        spawned_by: None,
        automation: None,
        lineage: Default::default(),
    }];
    let automations = super::Automations::new(&dir);
    let mut seen = super::Seen::default();
    automations.read(&mut seen, 50)?.1.mark(&mut rows);
    assert!(rows[0].automation.is_none());
    history.rekey(RUN, 1, "provisional", "canonical")?;
    let (doc, links) = automations.read(&mut seen, 50)?;
    links.mark(&mut rows);
    let owner = rows[0].automation.as_ref().expect("the settled run owns the canonical id regardless of cwd");
    assert_eq!(owner.id, id.to_string());
    assert_eq!(owner.run.as_ref().map(|r| r.id.as_str()), Some(RUN.to_string().as_str()));
    let latest = doc.automations[0].latest.as_ref().expect("a settled run");
    assert_eq!(latest.sessions().collect::<Vec<_>>(), [&rows[0].id]);
    Ok(())
}

/// One automation's broken history leaves every other one listed, with its runs and its sessions, and itself with what was
/// last read of it.
#[test]
fn an_unreadable_history_is_its_own_automations_error_alone() -> Result<(), Box<dyn std::error::Error>> {
    use crate::persist::ConfigDir;
    use claude_code_manager_core::registry::{RegistryStore, testkit};

    let temp = tempfile::tempdir()?;
    let dir = ConfigDir::new(temp.path().join("config"));
    let registry = RegistryStore::new(dir.path());
    testkit::space(&registry, "dev", &temp.path().join("space"))?;
    let (healthy, _) = registry.init_automation("dev", "healthy", None)?;
    let (broken, _) = registry.init_automation("dev", "broken", None)?;
    for (id, session) in [(healthy, "of-healthy"), (broken, "of-broken")] {
        let mut done = entry(14, 1, "settled", 40, Some(Outcome::Quiet));
        done.sessions = vec![link(session, None, 1)];
        registry.automations().history(id).append(&done)?;
    }
    let file = registry.automations().history(broken).path().to_owned();
    let held = std::fs::read(&file)?;
    let look = |automations: &super::Automations, seen: &mut super::Seen| {
        let (doc, links) = automations.read(seen, 50)?;
        let said = |id: Uuid| {
            let a = doc.get(&id.to_string()).unwrap_or_else(|| panic!("{id} is not listed"));
            (a.latest.as_ref().map(|r| r.number), a.history_error.clone())
        };
        let linked: Vec<String> = links.sessions.keys().cloned().collect();
        assert_eq!((doc.error.clone(), links.members.len()), (None, 2));
        Ok::<_, String>((said(healthy), said(broken), linked))
    };
    let page = |automations: &super::Automations, id: Uuid| automations.page(&id.to_string(), &RunsWanted::One { run: RUN.to_string() });
    let both = ["of-broken", "of-healthy"].map(str::to_owned).to_vec();

    let automations = super::Automations::new(&dir);
    let mut seen = super::Seen::default();
    assert_eq!(look(&automations, &mut seen)?, ((Some(1), None), (Some(1), None), both.clone()));

    std::fs::write(&file, "half a row\n")?;
    let (well, (latest, why), linked) = look(&automations, &mut seen)?;
    assert_eq!((well, latest, linked), ((Some(1), None), Some(1), both.clone()), "what was read of it stands");
    assert!(why.is_some_and(|why| why.contains("runs.jsonl line 1")));
    assert_eq!(page(&automations, healthy)?.0.len(), 1, "a healthy run is still read");
    assert!(page(&automations, broken).is_err(), "a page is never answered from what may be out of date");

    // Broken since before the daemon started: nothing of it is known.
    let mut fresh = super::Seen::default();
    let (well, (latest, why), linked) = look(&super::Automations::new(&dir), &mut fresh)?;
    assert_eq!((well, latest, linked), ((Some(1), None), None, vec!["of-healthy".to_owned()]));
    assert!(why.is_some());

    std::fs::write(&file, held)?;
    assert_eq!(look(&automations, &mut seen)?, ((Some(1), None), (Some(1), None), both));
    Ok(())
}
