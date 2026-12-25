//! Agy sessions as sidebar rows: one per `conversations/<uuid>.db`, joined with what `conversation_summaries.db`
//! knows of it. One `agy` has not summarised yet (a fresh fork, one with no steps) is listed from its own files.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

use anyhow::{anyhow, Result};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use uuid::Uuid;

use super::payload::read_missing;
use super::{
    agy_step_uuid, annotation_title, api_error_progress, conversation_name, last_step, lenient, lenient_each, open_db_ro, pick_title, presence,
    read_meta, split_model_effort, stat,
    summaries, tool_name, typed_prompt, user_text, DbMeta, LastStep, Progress, SessionFiles, Stat, StepKind, StepLine, SummaryRow,
};
use crate::session::summary::{truncate_title, SessionSummary};
use crate::store::watcher::DbStamp;
use crate::store::{par, paths, ActivitySample, External, Found, Provider};

const FACT_WORKERS: usize = 4;

/// The files a running session writes, as last seen: the key its cached [`Facts`] are valid for. The database counts by
/// what a reader can see of it, since its WAL's own time moves before the commit is readable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct FileSig {
    db: DbStamp,
    transcript: Stat,
    annotation: Stat,
}

impl FileSig {
    fn of(files: &SessionFiles) -> FileSig {
        FileSig {
            db: DbStamp::of(&files.db),
            transcript: stat(&files.transcript()),
            annotation: stat(&files.annotation()),
        }
    }

    /// When the session last changed. `agy` writes through the WAL, so the database file alone
    /// stays old for as long as a session runs.
    fn mtime(&self) -> SystemTime {
        self.db.mtime().max(self.transcript.map(|(t, _)| t)).unwrap_or(SystemTime::UNIX_EPOCH)
    }
}

/// What a session's own files say about it. Nothing here comes from the summaries database or
/// from whether a process holds the session open, so it is valid for as long as the files are.
#[derive(Debug, Default)]
struct Facts {
    meta: DbMeta,
    latest_prompt: Option<String>,
    total_tokens: u64,
    /// The last planner step's model, split from the effort `agy` appends to its id.
    model: Option<String>,
    effort: Option<String>,
    last_event_at: Option<SystemTime>,
    awaiting_input: bool,
    tools: HashMap<String, usize>,
    /// The first prompt typed after the fork point.
    fork_label: Option<String>,
    /// A `/rename` named it, which the summaries database does not tell from a generated title.
    renamed: bool,
    /// Why the database could not be read.
    warning: Option<String>,
    /// Neither the database nor an export could be read: there is nothing to list.
    unreadable: bool,
}

/// A line of the export, with only what discovery reads. Tool arguments and reasoning are skipped
/// unparsed, which is most of a long session.
#[derive(Deserialize)]
struct Slim<'a> {
    step_index: u64,
    #[serde(rename = "type", default, borrow)]
    kind: Cow<'a, str>,
    #[serde(default, borrow)]
    status: Cow<'a, str>,
    #[serde(default, deserialize_with = "lenient")]
    created_at: Option<DateTime<Utc>>,
    #[serde(default, borrow)]
    content: Cow<'a, str>,
    #[serde(default, borrow)]
    model: Cow<'a, str>,
    #[serde(default, deserialize_with = "lenient")]
    input_tokens: u64,
    #[serde(default, deserialize_with = "lenient")]
    cache_read_tokens: u64,
    #[serde(default, deserialize_with = "lenient_each")]
    tool_calls: Vec<SlimCall>,
    #[serde(default, deserialize_with = "lenient")]
    error: Option<String>,
}

#[derive(Default, Deserialize)]
struct SlimCall {
    #[serde(default)]
    name: String,
}

impl From<StepLine> for Slim<'_> {
    fn from(l: StepLine) -> Self {
        Slim {
            step_index: l.step_index,
            kind: Cow::Owned(l.kind),
            status: Cow::Owned(l.status),
            created_at: l.created_at,
            content: Cow::Owned(l.content),
            model: Cow::Owned(l.model),
            input_tokens: l.input_tokens,
            cache_read_tokens: l.cache_read_tokens,
            tool_calls: l.tool_calls.into_iter().map(|c| SlimCall { name: c.name }).collect(),
            error: l.error,
        }
    }
}

fn load_facts(files: &SessionFiles) -> Facts {
    let mut facts = Facts { renamed: annotation_title(&files.annotation()).is_some(), ..Facts::default() };
    let export = std::fs::read(files.transcript()).ok();
    let mut lines: Vec<Slim<'_>> = Vec::new();
    super::for_each_line(export.as_deref().unwrap_or_default(), |line| lines.push(line));
    // The same lines the transcript reads: the database fills in the steps the export lacks.
    let in_export: BTreeSet<u64> = lines.iter().map(|l| l.step_index).collect();
    let db = open_db_ro(&files.db).and_then(|conn| Ok((read_meta(&conn)?, last_step(&conn)?, read_missing(&conn, &in_export)?)));
    let mut last: Option<LastStep> = None;
    match db {
        Ok((meta, newest, rebuilt)) => {
            facts.meta = meta;
            last = newest;
            if !rebuilt.is_empty() {
                lines.extend(rebuilt.into_iter().map(Slim::from));
                lines.sort_by_key(|l| l.step_index);
            }
        }
        Err(e) => facts.warning = Some(format!("{}: {e}", files.db.display())),
    }

    facts.unreadable = facts.warning.is_some() && export.is_none();
    let fork_step = facts.meta.fork.map(|(_, step)| step);
    let mut any_prompt: Option<String> = None;
    let mut exported: Option<LastStep> = None;
    let mut fold = |line: Slim<'_>| {
        let kind = StepKind::of_line(&line.kind);
        match kind {
            StepKind::UserInput => {
                if let Some(prompt) = typed_prompt(&line.content) {
                    if facts.fork_label.is_none() && fork_step.is_some_and(|k| line.step_index > k) {
                        facts.fork_label = Some(truncate_title(prompt.to_string()));
                    }
                    facts.latest_prompt = Some(prompt.to_string());
                } else if !user_text(&line.content).is_empty() {
                    any_prompt = Some(user_text(&line.content).to_string());
                }
            }
            StepKind::Planner => {
                // A step agy is still writing has no usage yet: it reads as 0 and keeps the last size.
                let request = line.input_tokens.saturating_add(line.cache_read_tokens);
                if request > 0 {
                    facts.total_tokens = request;
                }
                // A step rebuilt from the database has no model id: the last exported one stands.
                let (model, effort) = split_model_effort(&line.model);
                if !model.is_empty() {
                    facts.model = Some(model.to_string());
                    facts.effort = effort.map(str::to_string);
                }
                for call in &line.tool_calls {
                    *facts.tools.entry(tool_name(&call.name).to_string()).or_insert(0) += 1;
                }
            }
            _ => {}
        }
        if kind != StepKind::Checkpoint {
            exported = Some(LastStep {
                kind,
                progress: match kind {
                    StepKind::ApiError => api_error_progress(line.error.as_deref()),
                    _ => Progress::of_line(&line.status),
                },
                tools: line.tool_calls.iter().map(|c| c.name.clone()).collect(),
                at: line.created_at,
            });
        }
    };
    lines.into_iter().for_each(&mut fold);
    if facts.latest_prompt.is_none() {
        facts.latest_prompt = any_prompt;
    }

    // The database knows of steps the export never gets; the export stands in when it can't be read.
    if let Some(step) = last.or(exported.filter(|_| facts.warning.is_some())) {
        facts.awaiting_input = step.hands_turn_to_user();
        facts.last_event_at = step.at.map(SystemTime::from);
    }
    facts
}

type FactsCache = HashMap<PathBuf, (FileSig, Arc<Facts>)>;

/// A session's facts, read again only when one of its files changed.
fn facts(files: &SessionFiles, sig: FileSig) -> Arc<Facts> {
    static CACHE: OnceLock<Mutex<FactsCache>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some((_, cached)) = cache.lock().unwrap_or_else(PoisonError::into_inner).get(&files.db).filter(|(s, _)| *s == sig) {
        return cached.clone();
    }
    let loaded = Arc::new(load_facts(files));
    cache.lock().unwrap_or_else(PoisonError::into_inner).insert(files.db.clone(), (sig, loaded.clone()));
    loaded
}

/// Every `conversations/<uuid>.db` under `root`; `Ok` and empty when the directory does not exist.
fn sessions_in(root: &Path) -> std::io::Result<Vec<SessionFiles>> {
    let entries = match std::fs::read_dir(paths::agy_conversations_dir(root)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    Ok(entries.flatten().filter_map(|e| SessionFiles::from_db(&e.path())).collect())
}

fn summary_of(
    files: &SessionFiles,
    facts: &Facts,
    row: Option<&SummaryRow>,
    name: Option<&str>,
    mtime: SystemTime,
) -> SessionSummary {
    let cwd = facts.meta.cwd.clone().or_else(|| row.and_then(|r| r.workspace.clone()));
    let step_id = |session: Uuid, step: u64| Some(agy_step_uuid(session, step).to_string());
    let (forked_from, forked_from_message, fork_boundary) = match facts.meta.fork {
        // The fork point is one step, with one id in the parent and another in this copy of it.
        Some((parent, step)) => (Some(parent.to_string()), step_id(parent, step), step_id(files.id, step)),
        None => (None, None, None),
    };
    SessionSummary {
        id: files.id,
        file_path: files.db.clone(),
        project_label: cwd.as_deref().map_or_else(|| "(unknown)".to_string(), paths::label_from_cwd),
        cwd,
        git_branch: facts.meta.git_branch.clone(),
        title: truncate_title(pick_title(name, facts.latest_prompt.as_deref())),
        has_generated_title: !facts.renamed && row.is_some_and(|r| !r.title.trim().is_empty()),
        latest_prompt: facts.latest_prompt.clone().map(truncate_title),
        mtime,
        last_event_at: facts.last_event_at,
        awaiting_input: facts.awaiting_input,
        total_tokens: facts.total_tokens,
        model: facts.model.clone(),
        effort: facts.effort.clone(),
        forked_from,
        copied_from: None,
        copied_overlap: None,
        forked_from_message,
        copied_from_message: None,
        fork_boundary,
        fork_label: facts.fork_label.clone().filter(|_| facts.meta.fork.is_some()),
        provider: Provider::Agy,
    }
}

/// The conversations `sessions` started as subagents, named by the manifests `agy` writes into the spawner's
/// `brain/` as it starts one. They mark a subagent before its summary row does, and its own database never does.
fn spawned(sessions: &[SessionFiles]) -> HashSet<Uuid> {
    let manifests = sessions.iter().filter_map(|s| std::fs::read_dir(s.subagents_dir()).ok()).flatten().flatten();
    manifests
        .filter_map(|e| {
            let path = e.path();
            (path.extension()? == "json").then(|| Uuid::parse_str(path.file_stem()?.to_str()?).ok()).flatten()
        })
        .collect()
}

/// The Antigravity CLI sessions under `root`, and the summaries database's warning: no desktop app import and no
/// subagent, by its summary row, a spawner's manifest, or (opened only while unsummarised) its `parent_references`.
pub fn cli_sessions(root: &Path) -> Result<(Vec<SessionFiles>, Option<String>)> {
    let dir = paths::agy_conversations_dir(root);
    let sessions = sessions_in(root).map_err(|e| anyhow!("could not read {}: {}", dir.display(), e))?;
    let (known, warning) = match summaries(root) {
        Ok(known) => (known, None),
        Err(e) => (Arc::default(), Some(e)),
    };
    let subagents = spawned(&sessions);
    // A subagent spawned moments ago has no row yet, but its own database names its parent.
    let names_parent = |f: &SessionFiles| open_db_ro(&f.db).and_then(|c| read_meta(&c)).is_ok_and(|m| m.subagent);
    let mut out: Vec<SessionFiles> = sessions
        .into_iter()
        .filter(|f| !known.excluded.contains(&f.id) && !subagents.contains(&f.id))
        .filter(|f| known.rows.contains_key(&f.id) || !names_parent(f))
        .collect();
    out.sort_by(|a, b| a.db.cmp(&b.db));
    Ok((out, warning))
}

pub(crate) fn discover(root: &Path) -> Result<Found> {
    let mut found = Found::default();
    let (sessions, warning) = cli_sessions(root)?;
    found.warnings.extend(warning);
    let known = summaries(root).unwrap_or_default();
    // Reading a session's facts opens its database and its export, so a cold start reads a few at once.
    let read: Vec<_> = par::map(&sessions, FACT_WORKERS, |files| {
        let sig = FileSig::of(files);
        (sig, facts(files, sig))
    });
    let read: Vec<_> = sessions.into_iter().zip(read).map(|(files, (sig, facts))| (files, sig, facts)).collect();
    let parents: HashMap<Uuid, Uuid> =
        read.iter().filter_map(|(f, _, facts)| Some((f.id, facts.meta.fork?.0))).collect();
    for (files, sig, facts) in read {
        found.warnings.extend(facts.warning.clone());
        if facts.unreadable {
            continue;
        }
        for (name, n) in &facts.tools {
            *found.tools.entry(name.clone()).or_insert(0) += n;
        }
        let name = conversation_name(root, &known.rows, files.id, |id| parents.get(&id).copied());
        found.sessions.push(summary_of(&files, &facts, known.rows.get(&files.id), name.as_deref(), sig.mtime()));
    }
    Ok(found)
}

/// A hash that changes when a session appears, goes, changes or is renamed. Of `conversation_summaries.db` only
/// the titles count: `agy` rewrites it on every run-state change, which must not re-discover every few seconds.
pub(crate) fn signature(root: &Path) -> u64 {
    let mut sessions: Vec<(PathBuf, FileSig)> =
        sessions_in(root).unwrap_or_default().into_iter().map(|f| (f.db.clone(), FileSig::of(&f))).collect();
    sessions.sort_by(|a, b| a.0.cmp(&b.0));
    let mut titles: Vec<(Uuid, String)> = summaries(root)
        .map(|s| s.rows.iter().map(|(id, row)| (*id, row.title.clone())).collect())
        .unwrap_or_default();
    titles.sort();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (sessions, titles).hash(&mut h);
    h.finish()
}

/// The sessions that may be doing something: touched within `recent_secs`, held open by an `agy`
/// process, or recorded as mid-run. The last catches a process that died with its run unfinished.
pub(crate) fn scan_activity(root: &Path, recent_secs: u64) -> Vec<ActivitySample> {
    let known = summaries(root).unwrap_or_default();
    let now = SystemTime::now();
    let mut out = Vec::new();
    for files in cli_sessions(root).map(|(s, _)| s).unwrap_or_default() {
        let sig = FileSig::of(&files);
        let recent = now.duration_since(sig.mtime()).map_or(u64::MAX, |d| d.as_secs()) <= recent_secs;
        let locked = presence::is_locked(&files.presence_lock());
        let running = known.rows.get(&files.id).is_some_and(|r| r.running);
        if !(recent || locked || running) {
            continue;
        }
        let facts = facts(&files, sig);
        if facts.unreadable {
            continue;
        }
        let external = match (locked, running) {
            (true, true) => External::Running,
            (true, false) => External::Parked,
            (false, _) => External::Free,
        };
        out.push(ActivitySample {
            id: files.id,
            last_event_at: facts.last_event_at,
            awaiting_input: facts.awaiting_input,
            external: Some(external),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::testkit::*;
    use super::super::{DONE, RUNNING};
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    fn by_id(found: &Found, id: Uuid) -> &SessionSummary {
        found.sessions.iter().find(|s| s.id == id).unwrap_or_else(|| panic!("{id} was not discovered"))
    }

    fn ids(found: &Found) -> Vec<Uuid> {
        let mut ids: Vec<Uuid> = found.sessions.iter().map(|s| s.id).collect();
        ids.sort();
        ids
    }

    fn sorted(mut ids: Vec<Uuid>) -> Vec<Uuid> {
        ids.sort();
        ids
    }

    /// Age every file of a session, as if nothing had touched it for `secs`.
    fn age(files: &SessionFiles, secs: u64) {
        let then = SystemTime::now() - Duration::from_secs(secs);
        for path in [files.db.clone(), files.wal(), files.transcript()] {
            if let Ok(f) = std::fs::File::options().write(true).open(&path) {
                f.set_modified(then).unwrap();
            }
        }
    }

    #[test]
    fn a_session_is_listed_from_its_own_files_and_joined_with_its_summary() {
        let root = temp_root("discover");
        let (summarised, bare) = (Uuid::new_v4(), Uuid::new_v4());
        let mut a = Fixture::new(&root, summarised, "/work/my app");
        a.git_branch = Some("feat/agy".into());
        a.user("fix the test")
            .planner("", &[("default_api:read_file", json!({})), ("run_command", json!({}))])
            .result("contents")
            .result("ok")
            .planner("Fixed.", &[("read_file", json!({}))])
            .result("more")
            .planner("Done.", &[]);
        let a_files = a.write();
        let mut b = Fixture::new(&root, bare, "/work/other");
        b.user("a session agy has not summarised yet");
        b.write();
        write_summaries(&root, &[SummaryFixture { id: summarised, title: "Renamed Session", workspace: "/elsewhere", ..Default::default() }]);

        let found = discover(&root).unwrap();
        assert!(found.warnings.is_empty(), "{:?}", found.warnings);
        assert_eq!(ids(&found), sorted(vec![summarised, bare]));

        let s = by_id(&found, summarised);
        assert_eq!(s.provider, Provider::Agy);
        assert_eq!(s.file_path, a_files.db, "the database is the session's path");
        assert_eq!((s.title.as_str(), s.project_label.as_str()), ("Renamed Session", "my app"));
        assert_eq!((s.cwd.as_deref(), s.git_branch.as_deref()), (Some("/work/my app"), Some("feat/agy")), "the database's workspace, not the summary's");
        assert_eq!(s.total_tokens, 1006 + 200, "the last response's request");
        assert!(s.awaiting_input, "a reply with no calls left");
        // The fixture finishes a step two seconds after creating it.
        assert_eq!(s.last_event_at, Some(SystemTime::from(a.created_at(6) + chrono::Duration::seconds(2))));
        assert_eq!((&s.forked_from, &s.fork_boundary, &s.fork_label), (&None, &None, &None));
        let mut tools: Vec<(&str, usize)> = found.tools.iter().map(|(n, c)| (n.as_str(), *c)).collect();
        tools.sort();
        assert_eq!(tools, vec![("read_file", 2), ("run_command", 1)], "counted without the api prefix");

        let s = by_id(&found, bare);
        assert_eq!((s.title.as_str(), s.project_label.as_str()), ("a session agy has not summarised yet", "other"));
        assert!(!s.awaiting_input, "a prompt hands agy the move");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_row_names_the_model_and_effort_of_its_last_planner_step() {
        let root = temp_root("discover-model");
        let (switched, plain, unexported) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        fn model(id: &'static str) -> impl FnOnce(&mut serde_json::Value) {
            move |l| l["model"] = json!(id)
        }
        let mut a = Fixture::new(&root, switched, "/work/app");
        a.user("go").planner("one", &[]).user("again").planner("two", &[]).line(model("gemini-4-carbon-medium"));
        a.write();
        Fixture::new(&root, plain, "/work/app").user("go").planner("one", &[]).line(model("gemini-4-neon")).write();
        let mut c = Fixture::new(&root, unexported, "/work/app");
        c.user("go").planner("one", &[]).user("again").planner("two", &[]).step(|st| st.line = None).write();

        let found = discover(&root).unwrap();
        let ran = |id| {
            let s = by_id(&found, id);
            (s.model.as_deref(), s.effort.as_deref())
        };
        assert_eq!(ran(switched), (Some("gemini-4-carbon"), Some("medium")), "the newest step's id, its level split off");
        assert_eq!(ran(plain), (Some("gemini-4-neon"), None), "an id with no level");
        assert_eq!(ran(unexported), (Some("gemini-4-neon"), Some("high")), "a step only the database holds names no model");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_row_reads_the_steps_its_export_lacks_from_the_database() {
        let root = temp_root("discover-no-export");
        let id = Uuid::new_v4();
        let mut s = Fixture::new(&root, id, "/work/app");
        s.user("list the files").planner("", &[("run_command", json!({ "CommandLine": "ls" }))]).result("a.rs").planner("Done.", &[]);
        let files = s.write();
        let export = std::fs::read_to_string(files.transcript()).unwrap();
        let lines: Vec<&str> = export.lines().collect();
        let (first, call) = (lines[0], lines[1]);
        let row = |export: Option<String>| {
            match export {
                Some(text) => std::fs::write(files.transcript(), text).unwrap(),
                None => std::fs::remove_file(files.transcript()).unwrap(),
            }
            let found = discover(&root).unwrap();
            let row = by_id(&found, id);
            (row.title.clone(), row.total_tokens, found.tools.get("run_command").copied())
        };
        let want = ("list the files".to_string(), 1003 + 200, Some(1));
        assert_eq!(row(Some(export.clone())), want, "the whole export");
        assert_eq!(row(Some(format!("{first}\n"))), want, "an export that stops short");
        assert_eq!(row(Some(call.to_string())), want, "a lone line with no newline is read once");
        assert_eq!(row(Some("not json\n{\"half\n".to_string())), want, "an export with no readable line");
        assert_eq!(row(None), want, "no export");
        std::fs::remove_dir_all(&root).ok();
    }

    /// A planner row reports no usage until its reply finishes, whether the export has its line yet or only the
    /// database has the row: the row keeps the last finished request's size, and a smaller one after a compaction
    /// still replaces it.
    #[test]
    fn a_reply_still_generating_keeps_the_last_context_size() {
        let root = temp_root("discover-generating");
        let (exported, db_only, compacted) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let session = |id, still_generating: bool| {
            let mut s = Fixture::new(&root, id, "/work/app");
            s.user("first").planner("one", &[("run_command", json!({}))]).line(|l| l["input_tokens"] = json!(150_000));
            s.result("ok").checkpoint("So far: one answer.").user("second").planner("Half a rep", &[]);
            if still_generating {
                s.generating();
            } else {
                s.line(|l| l["input_tokens"] = json!(15_000));
            }
            s
        };
        session(exported, true).write();
        session(db_only, true).step(|st| st.line = None).write();
        session(compacted, false).write();

        let found = discover(&root).unwrap();
        assert!(found.warnings.is_empty(), "{:?}", found.warnings);
        assert_eq!(by_id(&found, exported).total_tokens, 150_000 + 200, "the finished reply's request, not 0");
        assert_eq!(by_id(&found, db_only).total_tokens, 150_000 + 200, "a row the export lacks reads no usage either");
        assert_eq!(by_id(&found, compacted).total_tokens, 15_000 + 200, "the compacted request, smaller but not 0");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn desktop_and_subagent_conversations_are_not_sessions() {
        let root = temp_root("discover-hidden");
        let (cli, by_row, by_parent_ref, desktop) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        Fixture::new(&root, cli, "/work/app").user("hello").write();
        // Excluded by its summary row: the database is never opened, so it need not even be one.
        let excluded = Fixture::new(&root, by_row, "/work/app").write();
        std::fs::write(&excluded.db, "never read").unwrap();
        // Spawned moments ago: agy has not written its row yet, but its own database names a parent.
        let mut fresh = Fixture::new(&root, by_parent_ref, "/work/app");
        fresh.parents = vec![(cli, 3, 1)];
        fresh.user("subagent prompt").write();
        // As agy 1.5.16 starts one: no row yet, no parent in its database, only the spawner's manifest names it.
        let unlinked = Uuid::new_v4();
        let spawner = Fixture::new(&root, cli, "/work/app").files();
        std::fs::create_dir_all(spawner.subagents_dir()).unwrap();
        std::fs::write(spawner.subagents_dir().join(format!("{unlinked}.json")), "{}").unwrap();
        Fixture::new(&root, unlinked, "/work/app").system("[Message] sender=parent content=go").write();
        write_summaries(
            &root,
            &[
                SummaryFixture { id: cli, ..Default::default() },
                SummaryFixture { id: by_row, parent: Some(cli), nesting_depth: 1, ..Default::default() },
                // The desktop app's conversations are imported as rows with no database here.
                SummaryFixture { id: desktop, app_data_dir: "antigravity", ..Default::default() },
            ],
        );
        let found = discover(&root).unwrap();
        assert_eq!(ids(&found), vec![cli]);
        assert_eq!(cli_sessions(&root).unwrap().0.iter().map(|f| f.id).collect::<Vec<_>>(), vec![cli], "the store's sessions too");
        assert!(found.warnings.is_empty(), "{:?}", found.warnings);
        assert!(scan_activity(&root, 60).iter().all(|a| a.id == cli));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_fork_agy_never_titled_goes_by_its_nearest_named_ancestor() {
        let root = temp_root("discover-fork-name");
        let [titled, fork, fork_of_fork, renamed, unnamed, unnamed_fork] = [(); 6].map(|_| Uuid::new_v4());
        Fixture::new(&root, titled, "/work/app").user("the opening prompt").write();
        let forked = |id: Uuid, parent: Uuid, prompt: &str| {
            let mut f = Fixture::new(&root, id, "/work/app");
            f.parents = vec![(parent, 0, 2)];
            f.user("the opening prompt").user(prompt).write();
        };
        forked(fork, titled, "a fork's own question");
        forked(fork_of_fork, fork, "a question two forks down");
        forked(renamed, titled, "a renamed fork's question");
        std::fs::create_dir_all(root.join("annotations")).unwrap();
        std::fs::write(root.join("annotations").join(format!("{renamed}.pbtxt")), "title:\"Its Own Name\"\n").unwrap();
        Fixture::new(&root, unnamed, "/work/app").user("nobody named me").write();
        forked(unnamed_fork, unnamed, "nor my parent");
        write_summaries(&root, &[SummaryFixture { id: titled, title: "Backend Gaps", workspace: "/work/app", ..Default::default() }]);

        let found = discover(&root).unwrap();
        let heading = |id| {
            let s = by_id(&found, id);
            (s.title.clone(), s.latest_prompt.clone().unwrap_or_default())
        };
        let pair = |t: &str, p: &str| (t.to_string(), p.to_string());
        assert_eq!(heading(fork), pair("Backend Gaps", "a fork's own question"));
        assert_eq!(heading(fork_of_fork), pair("Backend Gaps", "a question two forks down"), "through an untitled fork");
        assert_eq!(heading(renamed), pair("Its Own Name", "a renamed fork's question"), "its own /rename wins");
        assert_eq!(heading(unnamed_fork), pair("nor my parent", "nor my parent"), "no name up the chain: its prompt");
        let generated = |found: &Found| -> Vec<Uuid> { found.sessions.iter().filter(|s| s.has_generated_title).map(|s| s.id).collect() };
        assert_eq!(generated(&found), [titled], "never a prompt, an inherited name or a rename");
        // A `/rename` sets the summary row too, so its annotation is what tells the two apart.
        std::fs::write(root.join("annotations").join(format!("{titled}.pbtxt")), "title:\"Backend Gaps\"\n").unwrap();
        assert!(generated(&discover(&root).unwrap()).is_empty());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_fork_names_its_parent_and_the_step_it_was_cut_at() {
        let root = temp_root("discover-fork");
        let (parent, child) = (Uuid::new_v4(), Uuid::new_v4());
        let mut b = Fixture::new(&root, child, "/work/app");
        b.parents = vec![(parent, 1, 2)];
        b.user("copied prompt").planner("copied reply", &[]).user("/rename fork").user(&format!("my own {}", "question ".repeat(12)));
        b.write();
        let found = discover(&root).unwrap();
        let s = by_id(&found, child);
        assert_eq!(s.forked_from, Some(parent.to_string()));
        assert_eq!(s.forked_from_message, Some(agy_step_uuid(parent, 1).to_string()), "the cut step, as the parent numbers it");
        assert_eq!(s.fork_boundary, Some(agy_step_uuid(child, 1).to_string()), "the same step, as this session numbers it");
        let label = s.fork_label.as_deref().unwrap();
        assert!(label.starts_with("my own question") && label.chars().count() == 60, "the first prompt typed after the cut: {label:?}");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_session_with_no_steps_is_listed_untitled_and_without_a_turn() {
        let root = temp_root("discover-empty");
        let id = Uuid::new_v4();
        Fixture::new(&root, id, "/work/app").write();
        let found = discover(&root).unwrap();
        let s = by_id(&found, id);
        assert_eq!((s.title.as_str(), s.last_event_at, s.awaiting_input, s.total_tokens), ("(untitled)", None, false, 0));
        assert_eq!(s.project_label, "app");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_root_that_is_not_there_holds_no_sessions() {
        let root = temp_root("discover-missing");
        let found = discover(&root.join("nope")).unwrap();
        assert!(found.sessions.is_empty() && found.warnings.is_empty());
        assert!(scan_activity(&root.join("nope"), 60).is_empty());
        // Files beside the databases are not sessions.
        let conversations = root.join("conversations");
        std::fs::create_dir_all(&conversations).unwrap();
        for name in ["notes.db", "11111111-2222-3333-4444-555555555555.db-wal", "11111111-2222-3333-4444-555555555555.pb"] {
            std::fs::write(conversations.join(name), "").unwrap();
        }
        assert!(discover(&root).unwrap().sessions.is_empty());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_database_that_cannot_be_read_falls_back_to_the_export() {
        let root = temp_root("discover-fallback");
        let (with_export, without) = (Uuid::new_v4(), Uuid::new_v4());
        let mut a = Fixture::new(&root, with_export, "/work/app");
        a.user("still listed").planner("yes", &[]);
        let files = a.write();
        std::fs::write(&files.db, "not a database").unwrap();
        let gone = Fixture::new(&root, without, "/work/app").write();
        std::fs::write(&gone.db, "not a database").unwrap();
        write_summaries(&root, &[SummaryFixture { id: with_export, workspace: "/work/from summary", ..Default::default() }]);

        let found = discover(&root).unwrap();
        assert_eq!(ids(&found), vec![with_export], "nothing to show for a broken database with no export");
        assert_eq!(found.warnings.len(), 2, "{:?}", found.warnings);
        let s = by_id(&found, with_export);
        assert_eq!((s.title.as_str(), s.project_label.as_str()), ("still listed", "from summary"));
        assert!(s.awaiting_input);
        assert_eq!(s.last_event_at, Some(SystemTime::from(a.exported_at(1))));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn whose_move_it_is_comes_from_the_newest_step() {
        let root = temp_root("discover-turn");
        let awaiting = |build: &dyn Fn(&mut Fixture)| {
            let id = Uuid::new_v4();
            let mut s = Fixture::new(&root, id, "/work/app");
            build(&mut s);
            s.write();
            by_id(&discover(&root).unwrap(), id).awaiting_input
        };
        assert!(!awaiting(&|s| {
            s.user("go").planner("", &[("run_command", json!({}))]);
        }));
        assert!(awaiting(&|s| {
            s.user("go").planner("", &[("ask_question", json!({}))]);
        }));
        // A step Esc canceled exists only in the database, and it is the newest one.
        assert!(awaiting(&|s| {
            s.user("go").planner("", &[("run_command", json!({}))]).canceled_result();
        }));
        assert!(!awaiting(&|s| {
            s.user("go").planner("", &[("run_command", json!({}))]).result("ok");
        }));
        assert!(awaiting(&|s| {
            s.user("go").planner("answer", &[]).checkpoint("so far");
        }));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_signature_follows_sessions_and_titles_but_not_run_state() {
        let root = temp_root("signature");
        let id = Uuid::new_v4();
        let mut s = Fixture::new(&root, id, "/work/app");
        s.user("hello");
        let files = s.write();
        let row = |title: &'static str, status: &'static str| SummaryFixture { id, title, status, ..Default::default() };
        write_summaries(&root, &[row("First", "CASCADE_RUN_STATUS_IDLE")]);
        let base = signature(&root);
        assert_eq!(signature(&root), base);

        write_summaries(&root, &[row("First", "CASCADE_RUN_STATUS_RUNNING")]);
        assert_eq!(signature(&root), base, "agy flips this every few seconds");
        write_summaries(&root, &[row("Renamed", "CASCADE_RUN_STATUS_RUNNING")]);
        let renamed = signature(&root);
        assert_ne!(renamed, base);

        // A step appended to the export, as the session runs.
        let mut export = std::fs::OpenOptions::new().append(true).open(files.transcript()).unwrap();
        std::io::Write::write_all(&mut export, b"{\"step_index\":1,\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\"}\n").unwrap();
        drop(export);
        let grown = signature(&root);
        assert_ne!(grown, renamed);

        Fixture::new(&root, Uuid::new_v4(), "/work/app").write();
        let added = signature(&root);
        assert_ne!(added, grown);
        std::fs::create_dir_all(files.annotation().parent().unwrap()).unwrap();
        std::fs::write(files.annotation(), "title:\"Annotated\"\n").unwrap();
        assert_ne!(signature(&root), added, "a rename agy has only annotated so far");
        assert_ne!(signature(&root.join("nope")), base);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn discovery_rereads_a_session_only_when_its_files_change() {
        let root = temp_root("discover-cache");
        let id = Uuid::new_v4();
        let mut s = Fixture::new(&root, id, "/work/app");
        s.user("first prompt");
        let files = s.write();
        let sig = FileSig::of(&files);
        let first = facts(&files, sig);
        assert!(Arc::ptr_eq(&first, &facts(&files, FileSig::of(&files))), "unchanged files are served from the cache");

        s.planner("reply", &[]).user("second prompt");
        s.write();
        let again = facts(&files, FileSig::of(&files));
        assert!(!Arc::ptr_eq(&first, &again));
        assert_eq!(again.latest_prompt.as_deref(), Some("second prompt"));
        assert_eq!(by_id(&discover(&root).unwrap(), id).title, "second prompt");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_commit_that_leaves_the_wals_size_and_time_alone_is_read_again() {
        let root = temp_root("discover-wal-index");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("go").planner("reply", &[]);
        let files = s.write();
        let writer = rusqlite::Connection::open(&files.db).unwrap();
        let set = |status: i64| format!("UPDATE steps SET status = {status} WHERE idx = 1");
        writer.execute_batch(&format!("PRAGMA journal_mode = WAL; {}; PRAGMA wal_checkpoint(RESTART);", set(RUNNING))).unwrap();
        assert!(!facts(&files, FileSig::of(&files)).awaiting_input, "still replying");
        let stats = || (stat(&files.db), stat(&files.wal()));
        let before = stats();
        writer.execute(&set(DONE), []).unwrap();
        std::fs::File::options().write(true).open(files.wal()).unwrap().set_modified(before.1.unwrap().0).unwrap();
        assert_eq!(stats(), before, "only the WAL index tells the commit apart");
        assert!(facts(&files, FileSig::of(&files)).awaiting_input);
        drop(writer);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_newest_of_the_database_its_wal_and_the_export_dates_a_session() {
        let root = temp_root("discover-mtime");
        let id = Uuid::new_v4();
        let mut s = Fixture::new(&root, id, "/work/app");
        s.user("hello");
        let files = s.write();
        age(&files, 3600);
        let old = by_id(&discover(&root).unwrap(), id).mtime;
        assert!(SystemTime::now().duration_since(old).unwrap() > Duration::from_secs(3000));
        // A running session writes only to its WAL.
        std::fs::write(files.wal(), "").unwrap();
        let live = by_id(&discover(&root).unwrap(), id).mtime;
        assert!(SystemTime::now().duration_since(live).unwrap() < Duration::from_secs(60));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn activity_covers_recent_sessions_and_ones_recorded_as_running() {
        let root = temp_root("activity");
        let (recent, quiet, ghost) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let mut a = Fixture::new(&root, recent, "/work/app");
        a.user("go").planner("done", &[]);
        a.write();
        let mut b = Fixture::new(&root, quiet, "/work/app");
        b.user("long ago");
        age(&b.write(), 3600);
        // A process that died mid-run: the summary still says running, and nothing holds the lock.
        let mut c = Fixture::new(&root, ghost, "/work/app");
        c.user("crashed here");
        age(&c.write(), 3600);
        write_summaries(
            &root,
            &[
                SummaryFixture { id: recent, ..Default::default() },
                SummaryFixture { id: quiet, ..Default::default() },
                SummaryFixture { id: ghost, status: "CASCADE_RUN_STATUS_RUNNING", ..Default::default() },
            ],
        );
        let mut got = scan_activity(&root, 60);
        got.sort_by_key(|a| a.id);
        let mut want = vec![
            ActivitySample {
                id: recent,
                last_event_at: Some(SystemTime::from(a.created_at(1) + chrono::Duration::seconds(2))),
                awaiting_input: true,
                external: Some(External::Free),
            },
            ActivitySample {
                id: ghost,
                last_event_at: Some(SystemTime::from(c.created_at(0) + chrono::Duration::seconds(2))),
                awaiting_input: false,
                external: Some(External::Free),
            },
        ];
        want.sort_by_key(|a| a.id);
        assert_eq!(got, want);
        std::fs::remove_dir_all(&root).ok();
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn a_held_lock_reads_as_running_or_parked_by_the_recorded_run_state() {
        use std::os::unix::io::AsRawFd;
        let root = temp_root("activity-lock");
        let (working, parked) = (Uuid::new_v4(), Uuid::new_v4());
        let mut locks = Vec::new();
        for id in [working, parked] {
            let mut s = Fixture::new(&root, id, "/work/app");
            s.user("go").planner("", &[("run_command", json!({}))]);
            let files = s.write();
            // Quiet for an hour: only the lock says a process still has it open.
            age(&files, 3600);
            let lock = std::fs::File::open(files.presence_lock()).unwrap();
            // SAFETY: the descriptor is open for the call.
            assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) }, 0);
            locks.push(lock);
        }
        write_summaries(
            &root,
            &[
                SummaryFixture { id: working, status: "CASCADE_RUN_STATUS_RUNNING", ..Default::default() },
                SummaryFixture { id: parked, ..Default::default() },
            ],
        );
        let state = |id: Uuid| scan_activity(&root, 60).into_iter().find(|a| a.id == id).and_then(|a| a.external);
        assert_eq!(state(working), Some(External::Running));
        assert_eq!(state(parked), Some(External::Parked));
        drop(locks);
        assert_eq!(state(working), Some(External::Free), "the lock is gone: the recorded run is a ghost");
        assert_eq!(state(parked), None, "and a quiet, idle session is not scanned at all");
        std::fs::remove_dir_all(&root).ok();
    }
}
