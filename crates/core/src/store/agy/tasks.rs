//! What an `agy` session runs in the background, as its files say while its CLI lives: a generic step agy still runs
//! (`status` 2) with `task_details` (a command, timer or workflow), and a subagent whose manifest sits under the brain
//! and whose summary row says it still works. A manifest says `ALIVE` long after its child ends, so only the row counts.

use std::path::Path;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;
use uuid::Uuid;

use super::proto::Message;
use super::{SessionFiles, Summaries, GENERIC, RUNNING};
use crate::store::sqlite::open_db_ro;

/// A command, timer or workflow step agy runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskStep {
    pub idx: i64,
    /// `task_details` 1: `<trajectory>/task-N`.
    pub id: String,
    /// 4: the literal command, or a timer's prompt.
    pub description: String,
    /// 7.
    pub title: Option<String>,
    /// 6: a long-lived process the turn never waits for.
    pub daemon: bool,
    /// `metadata` 1, else `task_details` 8 (when it moved to the background).
    pub started: Option<DateTime<Utc>>,
    /// `metadata` 4.1 and 4.2: the ACP call id and its tool (`run_command`, `schedule`, `run_workflow`).
    pub call_id: Option<String>,
    pub tool: Option<String>,
}

/// A subagent the session spawned that still works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveSubagent {
    pub id: Uuid,
    /// `subagentDescriptor.typeName` (`self`, a named agent).
    pub type_name: Option<String>,
    /// `subagentDescriptor.role`: what it was asked to be.
    pub role: Option<String>,
    /// The parent's step that spawned it.
    pub spawned: Option<i64>,
    pub started: Option<DateTime<Utc>>,
    pub running: bool,
}

/// Everything `files`' session runs in the background, steps after `after` only (a dead host's rows stay `RUNNING`).
pub fn background(files: &SessionFiles, summaries: &Summaries, after: Option<i64>) -> rusqlite::Result<(Vec<TaskStep>, Vec<LiveSubagent>)> {
    let conn = if files.db.is_file() { Some(open_db_ro(&files.db)?) } else { None };
    let steps = match &conn {
        Some(conn) => task_steps(conn, after)?,
        None => Vec::new(),
    };
    let mut subagents = Vec::new();
    for mut child in manifests(&files.subagents_dir()) {
        let Some(row) = summaries.children.get(&child.id).filter(|r| r.live() && r.parent == files.id) else { continue };
        if after.zip(child.spawned).is_some_and(|(after, at)| at <= after) {
            continue;
        }
        child.running = row.running;
        if let (Some(conn), Some(at)) = (&conn, child.spawned) {
            child.started = step_created(conn, at)?;
        }
        subagents.push(child);
    }
    subagents.sort_by_key(|c| (c.spawned, c.id));
    Ok((steps, subagents))
}

fn task_steps(conn: &Connection, after: Option<i64>) -> rusqlite::Result<Vec<TaskStep>> {
    let mut stmt = conn.prepare(
        "SELECT idx, metadata, task_details FROM steps \
         WHERE step_type = ?1 AND status = ?2 AND length(task_details) > 0 AND idx > ?3 ORDER BY idx",
    )?;
    let rows = stmt.query_map((GENERIC, RUNNING, after.unwrap_or(i64::MIN)), |row| {
        let (idx, metadata, details): (i64, Option<Vec<u8>>, Vec<u8>) = (row.get(0)?, row.get(1)?, row.get(2)?);
        Ok(task_step(idx, metadata.as_deref(), &details))
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?.into_iter().flatten().collect())
}

fn task_step(idx: i64, metadata: Option<&[u8]>, details: &[u8]) -> Option<TaskStep> {
    let task = Message::parse(details)?;
    let meta = metadata.and_then(Message::parse);
    let call = meta.as_ref().and_then(|m| m.message(4));
    let text = |m: &Message, n| m.str(n).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    Some(TaskStep {
        idx,
        id: text(&task, 1)?,
        description: text(&task, 4).unwrap_or_default(),
        title: text(&task, 7),
        daemon: task.varint(6).is_some_and(|d| d != 0),
        started: meta.as_ref().and_then(|m| m.timestamp(1)).or_else(|| task.timestamp(8)),
        call_id: call.as_ref().and_then(|c| text(c, 1)),
        tool: call.as_ref().and_then(|c| text(c, 2)),
    })
}

fn step_created(conn: &Connection, idx: i64) -> rusqlite::Result<Option<DateTime<Utc>>> {
    let meta: Option<Option<Vec<u8>>> = conn.query_row("SELECT metadata FROM steps WHERE idx = ?1", [idx], |r| r.get(0)).optional()?;
    Ok(meta.flatten().as_deref().and_then(Message::parse).and_then(|m| m.timestamp(1)))
}

/// Every readable manifest under `dir`, unjoined.
fn manifests(dir: &Path) -> Vec<LiveSubagent> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let read = |path: &Path| -> Option<LiveSubagent> {
        let v: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        let descriptor = v.get("subagentDescriptor");
        let text = |key: &str| descriptor.and_then(|d| d.get(key)).and_then(Value::as_str).map(str::to_owned);
        Some(LiveSubagent {
            id: Uuid::parse_str(v.get("conversationId")?.as_str()?).ok()?,
            type_name: text("typeName"),
            role: text("role"),
            spawned: v.get("spawnStepIndex").and_then(Value::as_i64),
            started: None,
            running: false,
        })
    };
    entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).filter_map(|p| read(&p)).collect()
}

#[cfg(test)]
mod tests {
    use super::super::testkit::*;
    use super::super::{summaries, CANCELED};
    use super::*;

    fn task(description: &str, title: &str, daemon: bool) -> Task {
        Task { description: description.into(), title: title.into(), daemon }
    }

    #[test]
    fn running_task_steps_and_live_subagents_are_read_and_the_rest_left() {
        let root = temp_root("bg-tasks");
        let cid = Uuid::new_v4();
        let mut f = Fixture::new(&root, cid, "/work/app");
        f.user("run the tests and watch CI");
        f.background("call_1", "run_command", task("cargo test --workspace", "Workspace unit tests", false));
        f.background("call_2", "schedule", task("*/5 * * * * Poll GitHub Actions status", "Every 5m · check CI", true));
        f.background("call_3", "run_command", task("sleep 1", "Finished", false));
        f.step(|s| s.status = CANCELED);
        f.result("plain result");
        let files = f.write();
        let (live, ended, killed, stranger) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        for (child, role) in [(live, "Codebase Researcher"), (ended, "Done"), (killed, "Killed"), (stranger, "Other parent")] {
            f.subagent(child, "self", role, 1);
        }
        let row = |id, status, not_fully_idle, killed, parent| SummaryFixture {
            id,
            status,
            not_fully_idle,
            killed,
            parent: Some(parent),
            nesting_depth: 1,
            ..Default::default()
        };
        write_summaries(
            &root,
            &[
                SummaryFixture { id: cid, ..Default::default() },
                row(live, "CASCADE_RUN_STATUS_IDLE", true, false, cid),
                row(ended, "CASCADE_RUN_STATUS_IDLE", false, false, cid),
                row(killed, "CASCADE_RUN_STATUS_RUNNING", false, true, cid),
                row(stranger, "CASCADE_RUN_STATUS_RUNNING", false, false, Uuid::new_v4()),
            ],
        );
        let sums = summaries(&root).unwrap();
        let (steps, subagents) = background(&files, &sums, None).unwrap();
        let shown: Vec<(&str, Option<&str>, bool, Option<&str>)> =
            steps.iter().map(|s| (s.description.as_str(), s.title.as_deref(), s.daemon, s.tool.as_deref())).collect();
        assert_eq!(
            shown,
            [
                ("cargo test --workspace", Some("Workspace unit tests"), false, Some("run_command")),
                ("*/5 * * * * Poll GitHub Actions status", Some("Every 5m · check CI"), true, Some("schedule")),
            ]
        );
        assert_eq!(steps[0].id, format!("{}/task-1", f.trajectory_id));
        assert_eq!((steps[0].call_id.as_deref(), steps[0].started), (Some("call_1"), Some(f.created_at(1))));
        let roles: Vec<Option<&str>> = subagents.iter().map(|s| s.role.as_deref()).collect();
        assert_eq!(roles, [Some("Codebase Researcher")], "only a not-fully-idle, unkilled child of this session");
        assert_eq!((subagents[0].running, subagents[0].started), (false, Some(f.created_at(1))));

        let (steps, subagents) = background(&files, &sums, Some(1)).unwrap();
        assert_eq!((steps.len(), subagents.len()), (1, 0), "a host's rows start after its baseline");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_session_with_no_database_yet_runs_nothing() {
        let root = temp_root("bg-none");
        let files = SessionFiles { root: root.clone(), id: Uuid::new_v4(), db: root.join("conversations/none.db") };
        assert_eq!(background(&files, &Summaries::default(), None).unwrap(), (Vec::new(), Vec::new()));
        let _ = std::fs::remove_dir_all(&root);
    }
}
