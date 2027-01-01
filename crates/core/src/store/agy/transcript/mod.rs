//! An Agy session as the transcript the app shows. The JSONL export carries each step's text, and the database
//! rebuilds the lines of the steps it lacks (all of them for `agy -p` and ACP runs). The database also adds what lines
//! leave out: a step's settled status, a backgrounded command's final status, the id pairing a result with its call.
//!
//! Reading a session off disk and pairing its calls lives here; turning its steps into turns in `render`, the
//! `<SYSTEM_MESSAGE>` notices in `system`, spawned subagents in `subagents`, and find and previews in `search`.

mod render;
mod search;
mod subagents;
mod system;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};

use super::payload::read_missing;
use super::{read_meta, read_steps, stat, DbMeta, DbStep, Progress, SessionFiles, StepKind, StepLine};
use crate::store::sqlite::open_db_ro;

pub use render::{open, read, render, Reading};
pub(crate) use search::{previews, search_lines, search_turns};
pub(crate) use subagents::{read_manifests, Manifest};
pub use system::{backgrounded, hook_injection, spawned_conversation, system_body};

pub const CANCELED_TEXT: &str = "[Canceled by user]";

/// A step's progress. The row is updated in place after the line was exported, so where it has settled it wins.
pub fn progress(line: Option<&StepLine>, row: Option<&DbStep>) -> Progress {
    match row.map(|d| Progress::of_db(d.status)) {
        Some(p) if p != Progress::Pending => p,
        _ => line.map_or(Progress::Pending, |l| Progress::of_line(&l.status)),
    }
}

/// What the database added to the export.
#[derive(Debug, Clone, Default)]
pub struct Db {
    pub meta: DbMeta,
    pub steps: BTreeMap<u64, DbStep>,
}

/// A session read off disk, before rendering.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub files: SessionFiles,
    /// Every step's line, in index order: the export's, and those the database rebuilt where it had none.
    pub lines: Vec<StepLine>,
    /// `None` when the database could not be read; the export then stands alone.
    pub db: Option<Db>,
}

pub fn load(db_path: &Path) -> Result<Loaded> {
    let files = SessionFiles::from_db(db_path)
        .ok_or_else(|| anyhow!("{} is not an Antigravity CLI session (conversations/<uuid>.db)", db_path.display()))?;
    if !files.db.is_file() {
        return Err(anyhow!("no session at {}", files.db.display()));
    }
    let mut lines: Vec<StepLine> = Vec::new();
    let export = std::fs::read(files.transcript()).ok();
    if let Some(buf) = &export {
        super::for_each_line(buf, |l| lines.push(l));
    }
    let db = open_db_ro(&files.db).and_then(|conn| {
        let exported: BTreeSet<u64> = lines.iter().map(|l| l.step_index).collect();
        let rebuilt = read_missing(&conn, &exported)?;
        if !rebuilt.is_empty() {
            lines.extend(rebuilt);
            lines.sort_by_key(|l| l.step_index);
        }
        Ok(Db { meta: read_meta(&conn)?, steps: read_steps(&conn)? })
    });
    let db = match db {
        Ok(db) => Some(db),
        // Without its export there is nothing to fall back on.
        Err(e) if export.is_none() => return Err(e).with_context(|| format!("could not read {}", files.db.display())),
        Err(_) => None,
    };
    Ok(Loaded { files, lines, db })
}

/// A step as rendering sees it: its exported line, its database row, or both.
#[derive(Clone, Copy)]
struct StepView<'a> {
    idx: u64,
    line: Option<&'a StepLine>,
    db: Option<&'a DbStep>,
}

impl StepView<'_> {
    fn kind(&self) -> StepKind {
        match (self.line, self.db) {
            (Some(l), _) => l.step_kind(),
            (None, Some(d)) => d.kind(),
            (None, None) => StepKind::ToolResult,
        }
    }

    fn progress(&self) -> Progress {
        progress(self.line, self.db)
    }

    fn timestamp(&self) -> Option<DateTime<Utc>> {
        self.line.and_then(|l| l.created_at).or_else(|| self.db.and_then(|d| d.created_at))
    }
}

impl Loaded {
    /// The export, the database and its WAL together.
    pub fn file_bytes(&self) -> u64 {
        [self.files.db.clone(), self.files.wal(), self.files.transcript()]
            .iter()
            .filter_map(|p| stat(p))
            .map(|(_, len)| len)
            .sum()
    }

    /// Uuids of the steps that end a turn: a reply that calls nothing, and whatever failed or was canceled.
    pub fn ends(&self) -> HashSet<String> {
        let over = |s: &StepView<'_>| {
            let calls = s.line.is_some_and(|l| !l.tool_calls.is_empty()) || s.db.is_some_and(|d| !d.calls.is_empty());
            match (s.kind(), s.progress()) {
                (StepKind::Planner, Progress::Done) => !calls,
                (StepKind::Planner, Progress::Error) | (StepKind::Planner | StepKind::ToolResult, Progress::Canceled) => true,
                _ => false,
            }
        };
        self.steps().iter().filter(|s| over(s)).map(|s| super::agy_step_uuid(self.files.id, s.idx).to_string()).collect()
    }

    /// Every step to render, in index order: those with a line, plus canceled and failed rows that have none (a
    /// step stored in a format the rebuild does not read).
    fn steps(&self) -> Vec<StepView<'_>> {
        let mut by_idx: BTreeMap<u64, StepView<'_>> = BTreeMap::new();
        for line in &self.lines {
            by_idx.insert(line.step_index, StepView { idx: line.step_index, line: Some(line), db: None });
        }
        for (&idx, row) in self.db.iter().flat_map(|d| &d.steps) {
            match by_idx.get_mut(&idx) {
                Some(view) => view.db = Some(row),
                None => {
                    let settled = matches!(Progress::of_db(row.status), Progress::Canceled | Progress::Error);
                    if settled && matches!(row.kind(), StepKind::ToolResult | StepKind::Planner) {
                        by_idx.insert(idx, StepView { idx, line: None, db: Some(row) });
                    }
                }
            }
        }
        by_idx.into_values().collect()
    }
}

/// Which call each planner step makes, and which call each result step answers.
pub struct Pairing {
    /// Planner step → its call ids, in `tool_calls` order.
    pub call_ids: HashMap<u64, Vec<String>>,
    /// Result step → the call it answers.
    pub result_call: HashMap<u64, String>,
}

impl Pairing {
    /// The database names each call; without it a call is named by its planner and position, and
    /// a result is matched to the call that many steps before it.
    pub fn of(loaded: &Loaded) -> Pairing {
        let rows = loaded.db.as_ref().map(|d| &d.steps);
        let mut order: BTreeMap<u64, (Option<&StepLine>, Option<&DbStep>)> = BTreeMap::new();
        for line in &loaded.lines {
            order.entry(line.step_index).or_default().0 = Some(line);
        }
        for (&idx, row) in rows.into_iter().flatten() {
            order.entry(idx).or_default().1 = Some(row);
        }

        let mut call_ids: HashMap<u64, Vec<String>> = HashMap::new();
        let mut known: HashSet<String> = HashSet::new();
        let mut result_call: HashMap<u64, String> = HashMap::new();
        let mut planner: Option<u64> = None;
        for (&idx, &(line, row)) in &order {
            let kind = line.map(StepLine::step_kind).or_else(|| row.map(DbStep::kind));
            match kind {
                Some(StepKind::Planner) => {
                    let named = row.map_or(&[][..], |r| &r.calls[..]);
                    let count = line.map_or(named.len(), |l| l.tool_calls.len());
                    let ids: Vec<String> = (0..count)
                        .map(|k| named.get(k).map_or_else(|| format!("agy_step_{idx}_{k}"), |c| c.id.clone()))
                        .collect();
                    known.extend(ids.iter().cloned());
                    call_ids.insert(idx, ids);
                    planner = Some(idx);
                }
                Some(StepKind::ToolResult) => {
                    let by_id = row.and_then(|r| r.call.as_ref()).map(|c| &c.id).filter(|id| known.contains(*id));
                    let by_position = planner
                        .filter(|_| line.is_none_or(|l| l.source == "MODEL"))
                        .and_then(|p| call_ids[&p].get(usize::try_from(idx - p - 1).ok()?));
                    if let Some(id) = by_id.or(by_position) {
                        result_call.insert(idx, id.clone());
                    }
                }
                _ => {}
            }
        }
        Pairing { call_ids, result_call }
    }
}

#[cfg(test)]
mod tests {
    use crate::store::agy::testkit::*;
    use super::*;
    use uuid::Uuid;

    #[test]
    fn a_step_keeps_its_run_and_where_it_was_first_written() {
        let root = temp_root("step-origin");
        let (parent, cid) = (Uuid::new_v4(), Uuid::new_v4());
        let mut s = Fixture::new(&root, cid, "/work/app");
        s.user("copied").step(|st| st.origin = Some((parent, 4))).planner("mine", &[]).user("next");
        let steps = load(&s.write().db).unwrap().db.unwrap().steps;
        assert_eq!(steps[&0].origin, Some((parent, 4)));
        assert_eq!(steps[&1].origin, Some((cid, 1)));
        assert_eq!(steps[&0].execution, steps[&1].execution, "a prompt and its reply are one run");
        assert_ne!(steps[&1].execution, steps[&2].execution, "the next prompt starts another");
        assert_eq!(steps[&1].created_at, Some(s.created_at(1)), "to the nanosecond, which the export cuts to the second");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_half_written_last_line_waits_for_the_next_read() {
        let root = temp_root("partial");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("go").planner("done", &[]);
        let files = s.write();
        let mut export = std::fs::read_to_string(files.transcript()).unwrap();
        export.push_str(r#"{"step_index":2,"source":"USER_EXPLICIT","type":"USER_INPUT","status":"DONE","content":"half wri"#);
        std::fs::write(files.transcript(), &export).unwrap();
        assert_eq!(load(&files.db).unwrap().lines.len(), 2);
        std::fs::remove_dir_all(&root).ok();
    }
}
