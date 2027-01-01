//! Fork an `agy` session at any step: a new conversation of the source's steps up to the cut, linked to its parent
//! by a `parent_references` row the way `agy`'s own `/fork` links one. Subagents it started come along as history.
//! A session `agy` has open forks too: the copy is a snapshot SQLite takes, and the source is only read.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use chrono::Utc;
use rusqlite::backup::{Backup, StepResult};
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use super::proto::{self, Field, Message, Value};
use super::transcript::read_manifests;
use super::{
    agy_step_uuid, read_steps, tool_name, DbCall, DbStep, Progress, SessionFiles, StepKind, PLANNER_RESPONSE, REF_FORK, SPAWN_TOOL,
};
use crate::session::clone::{CommitResult, Violation};
use crate::store::sqlite::open_db_ro;
use crate::store::Provider;

/// Fork the session at `src_db` after the step whose id is `cut`. Returns the new session.
pub fn fork(src_db: &Path, cut: Uuid) -> Result<CommitResult> {
    let src = SessionFiles::from_db(src_db)
        .ok_or_else(|| anyhow!("{} is not an Antigravity CLI session (conversations/<uuid>.db)", src_db.display()))?;
    if !src.db.is_file() {
        bail!("no session at {}", src.db.display());
    }
    let new = src.sibling(Uuid::new_v4());
    let mut staging = Staging::new(&src, &new)?;

    let db = staging.db();
    snapshot(&src.db, &db)?;

    let mut conn = Connection::open(&db).context("could not open the fork's database")?;
    check_schema(&conn)?;
    let steps = read_steps(&conn)?;
    let k = cut_step(&steps, src.id, cut)?;
    let swaps = Swaps::new(&src, new.id, subagents(&conn, &steps, &src, k)?);
    let encoded: i64 =
        conn.query_row("SELECT COUNT(*) FROM steps WHERE idx <= ?1 AND step_format != 0", [k as i64], |r| r.get(0))?;
    if encoded != 0 {
        bail!("Cannot fork: this session stores steps in a format claude-manager does not know (step_format != 0).");
    }

    let tx = conn.transaction()?;
    let (src_trajectory, trajectory_type) = rewrite_identity(&tx, src.id, new.id)?;
    trim(&tx, k)?;
    rewrite_step_refs(&tx, &swaps)?;
    let ref_data = proto::encode(&[
        Field { number: 1, value: Value::Bytes(src_trajectory.as_bytes()) },
        Field { number: 2, value: Value::Varint(k) },
        Field { number: 3, value: Value::Varint(trajectory_type) },
        Field { number: 4, value: Value::Varint(steps[&k].step_type as u64) },
        Field { number: 5, value: Value::Varint(REF_FORK) },
        Field { number: 6, value: Value::Bytes(src.id.to_string().as_bytes()) },
    ]);
    tx.execute(
        "INSERT INTO parent_references (idx, data) VALUES ((SELECT COALESCE(MAX(idx), -1) + 1 FROM parent_references), ?1)",
        params![ref_data],
    )?;
    tx.commit()?;
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    conn.close().map_err(|(_, e)| e)?;

    copy_brain(&src, &staging.brain(), &swaps, k)?;
    // Discovery starts from `conversations/*.db`, so the database goes into place last, after its `brain/`.
    staging.place(&new)?;
    Ok(CommitResult {
        new_session_id: new.id.to_string(),
        new_path: new.db.to_string_lossy().into_owned(),
        repairs: open_calls(&steps, k).into_iter().map(open_call).collect(),
        provider: Provider::Agy,
    })
}

/// Copy the database at `src` to `to` as of one committed state, through SQLite: a running `agy` may be appending
/// to its WAL or checkpointing it, which a copy of the files could catch halfway.
fn snapshot(src: &Path, to: &Path) -> Result<()> {
    let from = open_db_ro(src).with_context(|| format!("could not open {}", src.display()))?;
    let mut dst = Connection::open(to).context("could not create the fork's database")?;
    // All pages in one step, under one read transaction.
    let step = Backup::new(&from, &mut dst)?.step(-1)?;
    match step {
        StepResult::Done => Ok(()),
        _ => bail!("Cannot fork: the session's database was busy; try again."),
    }
}

/// The fork's files while they are built, removed unless [`Staging::place`] moved them into place.
struct Staging {
    dir: PathBuf,
    brain: PathBuf,
    /// The final `brain/<new>`, once moved there, so a failure after it can take it back out.
    placed_brain: Option<PathBuf>,
}

impl Staging {
    fn new(src: &SessionFiles, new: &SessionFiles) -> Result<Staging> {
        let dir = src.db.with_file_name(format!(".ccm-fork-{}.tmp", new.id));
        let brain = src.root.join("brain").join(format!(".ccm-fork-{}.tmp", new.id));
        fs::create_dir(&dir).with_context(|| format!("could not create {}", dir.display()))?;
        Ok(Staging { dir, brain, placed_brain: None })
    }

    fn db(&self) -> PathBuf {
        self.dir.join("fork.db")
    }

    fn brain(&self) -> PathBuf {
        self.brain.clone()
    }

    fn place(&mut self, new: &SessionFiles) -> Result<()> {
        if self.brain.exists() {
            fs::rename(&self.brain, new.brain()).context("could not move the fork's brain/ into place")?;
            self.placed_brain = Some(new.brain());
        }
        let db = self.db();
        set_private(&db)?;
        fs::rename(&db, &new.db).context("could not move the fork's database into place")?;
        self.placed_brain = None;
        Ok(())
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
        let _ = fs::remove_dir_all(&self.brain);
        if let Some(brain) = &self.placed_brain {
            let _ = fs::remove_dir_all(brain);
        }
    }
}

#[cfg(unix)]
fn set_private(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).context("could not make the fork's database private")
}

#[cfg(not(unix))]
fn set_private(_path: &Path) -> Result<()> {
    Ok(())
}

/// The columns the fork reads or rewrites, by table. Anything else is carried over untouched.
const REQUIRED: [(&str, &[&str]); 6] = [
    ("trajectory_meta", &["trajectory_id", "cascade_id", "trajectory_type"]),
    (
        "steps",
        &["idx", "step_type", "has_subtrajectory", "step_payload", "task_details", "render_info", "error_details", "step_format"],
    ),
    ("gen_metadata", &["idx", "data"]),
    ("executor_metadata", &["idx", "data"]),
    ("parent_references", &["idx", "data"]),
    ("trajectory_metadata_blob", &["id", "data"]),
];

fn columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info(`{table}`)"))?;
    let names = stmt.query_map([], |r| r.get::<_, String>(1))?;
    Ok(names.collect::<rusqlite::Result<_>>()?)
}

/// Refuse a database whose layout is not the one this was written against, before changing anything.
fn check_schema(conn: &Connection) -> Result<()> {
    for (table, wanted) in REQUIRED {
        let have = columns(conn, table)?;
        if let Some(missing) = wanted.iter().find(|c| !have.iter().any(|h| h == *c)) {
            bail!("Cannot fork: Antigravity CLI changed its session format ({table}.{missing} is missing).");
        }
    }
    Ok(())
}

fn table_exists(conn: &Connection, table: &str) -> Result<bool> {
    Ok(conn
        .query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1", [table], |_| Ok(()))
        .optional()?
        .is_some())
}

/// The calls of the last reply up to step `k` that no finished step answers there.
fn open_calls(steps: &BTreeMap<u64, DbStep>, k: u64) -> Vec<&DbCall> {
    let asks = |s: &DbStep| matches!(s.kind(), StepKind::Planner | StepKind::UserInput);
    let Some((&p, planner)) = steps.range(..=k).rev().find(|(_, s)| asks(s)) else { return Vec::new() };
    let answers = || steps.range(p..=k).skip(1).filter(|(_, s)| s.kind() == StepKind::ToolResult && Progress::of_db(s.status) != Progress::Pending);
    let answered = |(at, call): &(u64, &DbCall)| answers().any(|(idx, s)| s.call.as_ref().map_or(idx == at, |c| c.id == call.id));
    (p + 1..).zip(&planner.calls).filter(|open| !answered(open)).map(|(_, call)| call).collect()
}

/// `agy` resumes such a fork: it cancels a call whose step was still running, and leaves out one that has no step.
fn open_call(call: &DbCall) -> Violation {
    let detail = format!("{} ({}) had no result yet, so the fork goes on without one", tool_name(&call.name), call.id);
    Violation { kind: "open_trailing_tool_use".into(), detail }
}

/// The step the fork ends on: the one `cut` names, carried past the results that answer it when it is a call.
fn cut_step(steps: &BTreeMap<u64, DbStep>, cid: Uuid, cut: Uuid) -> Result<u64> {
    let mut k = *steps
        .keys()
        .find(|&&idx| agy_step_uuid(cid, idx) == cut)
        .ok_or_else(|| anyhow!("Cannot fork: message {cut} is not in this session"))?;
    let planner = &steps[&k];
    if planner.step_type == PLANNER_RESPONSE {
        let answers = |s: &DbStep| match &s.call {
            Some(call) if !planner.calls.is_empty() => planner.calls.iter().any(|c| c.id == call.id),
            _ => true,
        };
        while steps.get(&(k + 1)).is_some_and(|s| s.kind() == StepKind::ToolResult && answers(s)) {
            k += 1;
        }
    }
    Ok(k)
}

/// The subagents started up to step `k`: each is a conversation of its own that still answers to the source, so the
/// fork must not be able to reach it. They are named by the source's manifests and by each spawn call's result.
fn subagents(conn: &Connection, steps: &BTreeMap<u64, DbStep>, src: &SessionFiles, k: u64) -> Result<Vec<Uuid>> {
    let mut ids: Vec<Uuid> = read_manifests(src)
        .into_iter()
        .filter(|m| m.spawn_step.is_some_and(|s| s <= k))
        .filter_map(|m| Uuid::parse_str(&m.conversation).ok())
        .collect();
    let named = regex::bytes::Regex::new(r#""conversationId":\s*"([0-9a-fA-F-]{36})""#)?;
    let results = steps.iter().filter(|(idx, s)| **idx <= k && s.call.as_ref().is_some_and(|c| tool_name(&c.name) == SPAWN_TOOL));
    for (idx, _) in results {
        let payload: Option<Vec<u8>> = conn.query_row("SELECT step_payload FROM steps WHERE idx = ?1", [*idx as i64], |r| r.get(0))?;
        let found = named.captures_iter(payload.as_deref().unwrap_or_default());
        ids.extend(found.filter_map(|c| std::str::from_utf8(&c[1]).ok().and_then(|s| Uuid::parse_str(s).ok())));
    }
    ids.sort();
    ids.dedup();
    ids.retain(|id| *id != src.id);
    Ok(ids)
}

/// Give the copy its own trajectory and conversation ids, and a creation time of now. Returns the source's
/// trajectory id and type, which the fork's parent reference names.
fn rewrite_identity(conn: &Connection, src: Uuid, new: Uuid) -> Result<(String, u64)> {
    // `agy` 1.5.18 adds a trajectory each time it resumes a session; every one of them names the session, and the
    // first is the one a fork's parent reference points at.
    let mut stmt =
        conn.prepare("SELECT trajectory_id, trajectory_type FROM trajectory_meta WHERE cascade_id = ?1 ORDER BY rowid")?;
    let trajectories: Vec<(String, i64)> =
        stmt.query_map([src.to_string()], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    let (trajectory, kind) = trajectories
        .first()
        .cloned()
        .ok_or_else(|| anyhow!("Cannot fork: the session's database does not name it (trajectory_meta)"))?;
    for (id, _) in &trajectories {
        conn.execute(
            "UPDATE trajectory_meta SET trajectory_id = ?1, cascade_id = ?2 WHERE trajectory_id = ?3",
            params![Uuid::new_v4().to_string(), new.to_string(), id],
        )?;
    }

    let blob: Option<Vec<u8>> = conn
        .query_row("SELECT data FROM trajectory_metadata_blob WHERE id = 'main'", [], |r| r.get(0))
        .optional()?
        .flatten()
        .filter(|b: &Vec<u8>| !b.is_empty());
    if let Some(blob) = blob {
        let created = proto::encode_timestamp(Utc::now());
        let meta_id = Uuid::new_v4().to_string();
        let cascade = new.to_string();
        let mut m = Message::parse(&blob).ok_or_else(|| anyhow!("Cannot fork: the session's metadata does not decode"))?;
        m.set(2, Value::Bytes(&created));
        m.set(3, Value::Bytes(meta_id.as_bytes()));
        m.set(6, Value::Bytes(cascade.as_bytes()));
        conn.execute("UPDATE trajectory_metadata_blob SET data = ?1 WHERE id = 'main'", params![proto::encode(&m.fields)])?;
    }
    Ok((trajectory, u64::try_from(kind).unwrap_or(0)))
}

/// Drop every step past `k`, and the bookkeeping that covers only those steps.
fn trim(conn: &Connection, k: u64) -> Result<()> {
    conn.execute("DELETE FROM steps WHERE idx > ?1", [k as i64])?;

    // Each generation lists the steps it produced (field 2).
    for (idx, data) in rows(conn, "gen_metadata")? {
        let steps = Message::parse(&data).map(|m| m.varints(2)).unwrap_or_default();
        if steps.iter().all(|&s| s <= k) {
            continue;
        }
        if steps.iter().all(|&s| s > k) {
            conn.execute("DELETE FROM gen_metadata WHERE idx = ?1", [idx])?;
            continue;
        }
        let kept: Vec<u64> = steps.into_iter().filter(|&s| s <= k).collect();
        let packed = proto::pack_varints(&kept);
        let Some(mut m) = Message::parse(&data) else { continue };
        m.replace_repeated(2, Value::Bytes(&packed));
        conn.execute("UPDATE gen_metadata SET data = ?1 WHERE idx = ?2", params![proto::encode(&m.fields), idx])?;
    }

    // Each execution names the last step it ran (field 3); one can span the whole conversation, so the one the
    // cut falls in is clamped rather than dropped, and only those starting past the cut go.
    let mut prev_last: Option<u64> = None;
    for (idx, data) in rows(conn, "executor_metadata")? {
        let Some(mut m) = Message::parse(&data) else { continue };
        if prev_last.is_some_and(|p| p >= k) {
            conn.execute("DELETE FROM executor_metadata WHERE idx = ?1", [idx])?;
            continue;
        }
        let Some(last) = m.varint(3) else { continue };
        prev_last = Some(last);
        if last > k {
            m.set(3, Value::Varint(k));
            conn.execute("UPDATE executor_metadata SET data = ?1 WHERE idx = ?2", params![proto::encode(&m.fields), idx])?;
        }
    }

    if table_exists(conn, "battle_mode_infos")? {
        conn.execute("DELETE FROM battle_mode_infos", [])?;
    }
    Ok(())
}

fn rows(conn: &Connection, table: &str) -> Result<Vec<(i64, Vec<u8>)>> {
    let mut stmt = conn.prepare(&format!("SELECT idx, data FROM `{table}` WHERE data IS NOT NULL ORDER BY idx"))?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The ids a fork's copy changes, all 36 bytes so protobuf lengths hold: `brain/<src>` to its own, and each subagent's
/// to a fresh id naming no conversation, so a message to one fails instead of reaching the source's subagent.
struct Swaps {
    brain: (String, String),
    subagents: Vec<(String, String)>,
}

impl Swaps {
    fn new(src: &SessionFiles, new: Uuid, subagents: Vec<Uuid>) -> Swaps {
        Swaps {
            brain: (format!("brain/{}", src.id), format!("brain/{new}")),
            subagents: subagents.into_iter().map(|id| (id.to_string(), Uuid::new_v4().to_string())).collect(),
        }
    }

    /// `buf` with every swap made; `None` when it holds none.
    fn apply(&self, buf: &[u8]) -> Option<Vec<u8>> {
        let mut out: Option<Vec<u8>> = replace_whole(buf, &self.brain.0, &self.brain.1, false);
        for (from, to) in &self.subagents {
            if let Some(o) = replace_whole(out.as_deref().unwrap_or(buf), from, to, true) {
                out = Some(o);
            }
        }
        out
    }
}

/// Make the swaps in the kept steps' payloads; `metadata` names where each step came from and is kept.
fn rewrite_step_refs(conn: &Connection, swaps: &Swaps) -> Result<()> {
    let mut stmt = conn.prepare("SELECT idx, step_payload, task_details, render_info, error_details FROM steps")?;
    let rows: Vec<(i64, [Option<Vec<u8>>; 4])> = stmt
        .query_map([], |r| Ok((r.get(0)?, [r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?])))?
        .collect::<rusqlite::Result<_>>()?;
    for (idx, blobs) in rows {
        let rewritten: Vec<Option<Vec<u8>>> = blobs.iter().map(|b| b.as_deref().and_then(|b| swaps.apply(b))).collect();
        if rewritten.iter().all(Option::is_none) {
            continue;
        }
        let [a, b, c, d] = [0, 1, 2, 3].map(|i| rewritten[i].clone().or_else(|| blobs[i].clone()));
        conn.execute(
            "UPDATE steps SET step_payload = ?1, task_details = ?2, render_info = ?3, error_details = ?4 WHERE idx = ?5",
            params![a, b, c, d, idx],
        )?;
    }
    Ok(())
}

/// `buf` with each `from` that is not the end of a longer id changed to `to` (and, when `bare`, not the start of
/// one either); `None` when there is none.
fn replace_whole(buf: &[u8], from: &str, to: &str, bare: bool) -> Option<Vec<u8>> {
    let id_byte = |b: &u8| b.is_ascii_hexdigit() || *b == b'-';
    let needle = from.as_bytes();
    let mut out: Option<Vec<u8>> = None;
    let (mut copied, mut at) = (0usize, 0usize);
    while let Some(pos) = buf[at..].windows(needle.len()).position(|w| w == needle) {
        let start = at + pos;
        let end = start + needle.len();
        let after = buf.get(end).is_none_or(|b| !id_byte(b));
        let before = !bare || start == 0 || !id_byte(&buf[start - 1]);
        if after && before {
            let o = out.get_or_insert_with(|| Vec::with_capacity(buf.len()));
            o.extend_from_slice(&buf[copied..start]);
            o.extend_from_slice(to.as_bytes());
            copied = end;
        }
        at = end;
    }
    let mut o = out?;
    o.extend_from_slice(&buf[copied..]);
    Some(o)
}

/// What of `brain/<src>/` a fork leaves behind: the session's chunked logs, messages and subagent manifests, and
/// the outputs of steps past the cut.
fn skipped(rel: &Path, k: u64) -> bool {
    let parts: Vec<&str> = rel.iter().filter_map(|p| p.to_str()).collect();
    match parts.as_slice() {
        [".system_generated", "logs", "chunks", ..] => true,
        [".system_generated", "messages", ..] | [".system_generated", "subagents", ..] => true,
        [".system_generated", "steps", n, ..] => n.parse::<u64>().is_ok_and(|n| n > k),
        _ => false,
    }
}

fn is_export(rel: &Path) -> bool {
    let parts: Vec<&str> = rel.iter().filter_map(|p| p.to_str()).collect();
    matches!(parts.as_slice(), [".system_generated", "logs", "transcript_full.jsonl" | "transcript.jsonl"])
}

/// Copy `brain/<src>/` to `dest`, keeping the exports' lines up to step `k` with the swaps made.
fn copy_brain(src: &SessionFiles, dest: &Path, swaps: &Swaps, k: u64) -> Result<()> {
    let root = src.brain();
    if !root.is_dir() {
        return Ok(());
    }
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let dir = root.join(&rel);
        fs::create_dir_all(dest.join(&rel))?;
        for entry in fs::read_dir(&dir).with_context(|| format!("could not read {}", dir.display()))? {
            let entry = entry?;
            let rel = rel.join(entry.file_name());
            if skipped(&rel, k) {
                continue;
            }
            let (path, target) = (entry.path(), dest.join(&rel));
            let kind = entry.file_type()?;
            if kind.is_dir() {
                stack.push(rel);
            } else if kind.is_symlink() {
                copy_link(&path, &target)?;
            } else if is_export(&rel) {
                let lines = fs::read(&path)?;
                fs::write(&target, export_prefix(&lines, k, swaps))?;
            } else {
                fs::copy(&path, &target).with_context(|| format!("could not copy {}", path.display()))?;
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
fn copy_link(path: &Path, target: &Path) -> Result<()> {
    std::os::unix::fs::symlink(fs::read_link(path)?, target)?;
    Ok(())
}

#[cfg(not(unix))]
fn copy_link(path: &Path, target: &Path) -> Result<()> {
    fs::copy(path, target)?;
    Ok(())
}

/// The export's lines for steps up to `k`, with the swaps made.
fn export_prefix(buf: &[u8], k: u64, swaps: &Swaps) -> Vec<u8> {
    #[derive(serde::Deserialize)]
    struct Index {
        step_index: u64,
    }
    let mut out = Vec::with_capacity(buf.len());
    for line in buf.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
        let Ok(Index { step_index }) = serde_json::from_slice::<Index>(line) else { continue };
        if step_index > k {
            continue;
        }
        match swaps.apply(line) {
            Some(l) => out.extend_from_slice(&l),
            None => out.extend_from_slice(line),
        }
        out.push(b'\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::testkit::*;
    use super::super::{discover, read_meta, transcript};
    use super::*;
    use crate::session::render::RenderedTurn;
    use crate::store::sqlite::sidecar;
    use rusqlite::Connection;
    use serde_json::json;

    fn bytes(number: u32, b: &[u8]) -> Field<'_> {
        Field { number, value: Value::Bytes(b) }
    }

    fn varint(number: u32, v: u64) -> Field<'static> {
        Field { number, value: Value::Varint(v) }
    }

    /// A session of three turns (steps 0-2, 3-5, 6-7) with the bookkeeping `agy` keeps beside its steps, and a
    /// result that points into its own `brain/`.
    fn session(root: &Path) -> SessionFiles {
        let cid = Uuid::new_v4();
        let mut f = Fixture::new(root, cid, "/work/app");
        let out = format!("{}/brain/{cid}/.system_generated/steps/2/output.txt", root.display());
        f.user("list files")
            .planner("", &[("run_command", json!({ "CommandLine": "ls" }))])
            .result(&format!("Output written to {out}"))
            .user("and again")
            .planner("", &[("run_command", json!({ "CommandLine": "ls -a" }))])
            .result("a b")
            .user("thanks")
            .planner("you're welcome", &[]);
        let files = f.write();
        let conn = Connection::open(&files.db).unwrap();
        let exec = |last: u64| proto::encode(&[varint(1, 4), varint(3, last), bytes(9, b"exec")]);
        // One execution spans the first two turns, as a long-running one does.
        for (idx, last) in [(0, 5), (1, 7)] {
            conn.execute("INSERT INTO executor_metadata VALUES (?1, ?2)", params![idx, exec(last)]).unwrap();
        }
        for (idx, steps) in [(0, vec![1, 2]), (1, vec![4, 5]), (2, vec![7])] {
            let data = proto::encode(&[bytes(2, &proto::pack_varints(&steps)), bytes(4, b"exec"), bytes(30, b"kept")]);
            conn.execute("INSERT INTO gen_metadata (idx, data) VALUES (?1, ?2)", params![idx, data]).unwrap();
        }
        let payload: Vec<u8> = conn.query_row("SELECT step_payload FROM steps WHERE idx = 2", [], |r| r.get(0)).unwrap();
        let mut payload = payload;
        payload.extend(proto::encode(&[bytes(25, out.as_bytes())]));
        conn.execute("UPDATE steps SET step_payload = ?1, render_info = ?2 WHERE idx = 2", params![payload, out.as_bytes()]).unwrap();
        conn.execute("INSERT INTO battle_mode_infos VALUES (0, x'01')", []).unwrap();
        drop(conn);

        let g = files.brain().join(".system_generated");
        for dir in ["steps/2", "steps/5", "logs/chunks", "messages", "subagents", "../.user_uploaded", "../scratch"] {
            std::fs::create_dir_all(g.join(dir)).unwrap();
        }
        std::fs::write(g.join("steps/2/output.txt"), "a\nb\n").unwrap();
        std::fs::write(g.join("steps/5/output.txt"), "later").unwrap();
        std::fs::write(g.join("logs/chunks/0.jsonl"), "{}").unwrap();
        std::fs::write(files.brain().join(".user_uploaded/shot.png"), [0x89, b'P']).unwrap();
        std::fs::write(files.brain().join("plan.md"), "# plan").unwrap();
        std::fs::create_dir_all(files.annotation().parent().unwrap()).unwrap();
        std::fs::write(files.annotation(), "title:\"mine\"").unwrap();
        files
    }

    fn step_ids(db: &Path) -> Vec<u64> {
        let conn = open_db_ro(db).unwrap();
        let mut stmt = conn.prepare("SELECT idx FROM steps ORDER BY idx").unwrap();
        let ids = stmt.query_map([], |r| r.get::<_, i64>(0)).unwrap();
        ids.map(|i| i.unwrap() as u64).collect()
    }

    fn blobs(db: &Path, table: &str) -> Vec<Vec<u8>> {
        rows(&open_db_ro(db).unwrap(), table).unwrap().into_iter().map(|(_, d)| d).collect()
    }

    fn leftovers(root: &Path) -> Vec<String> {
        ["conversations", "brain"]
            .iter()
            .flat_map(|d| std::fs::read_dir(root.join(d)).into_iter().flatten().flatten())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".ccm-fork-"))
            .collect()
    }

    #[test]
    fn a_session_agy_resumed_and_blanked_forks_under_its_own_name_and_workspace() {
        let root = temp_root("fork-resumed");
        let src = session(&root);
        // `agy` 1.5.18's shape: an empty metadata blob, a trajectory added on resume, the workspace left only in
        // each executor's config.
        let conn = Connection::open(&src.db).unwrap();
        conn.execute("UPDATE trajectory_metadata_blob SET data = x''", []).unwrap();
        conn.execute("INSERT INTO trajectory_meta VALUES (?1, ?2, 0, 0)", params![Uuid::new_v4().to_string(), src.id.to_string()])
            .unwrap();
        let config = proto::encode(&[bytes(12, proto::path_to_uri("/work/app").as_bytes())]);
        for (idx, data) in blobs(&src.db, "executor_metadata").into_iter().enumerate() {
            let data = [data, proto::encode(&[bytes(10, &config)])].concat();
            conn.execute("UPDATE executor_metadata SET data = ?1 WHERE idx = ?2", params![data, idx as i64]).unwrap();
        }
        drop(conn);
        assert_eq!(read_meta(&open_db_ro(&src.db).unwrap()).unwrap().cwd.as_deref(), Some("/work/app"));

        let r = fork(&src.db, agy_step_uuid(src.id, 4)).unwrap();
        let new = SessionFiles::from_db(Path::new(&r.new_path)).unwrap();
        let conn = open_db_ro(&new.db).unwrap();
        let mut stmt = conn.prepare("SELECT cascade_id FROM trajectory_meta").unwrap();
        let cascades: Vec<String> = stmt.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(cascades, vec![new.id.to_string(); 2], "no trajectory of the fork names its parent");
        let blob: Vec<u8> = conn.query_row("SELECT data FROM trajectory_metadata_blob", [], |r| r.get(0)).unwrap();
        assert!(blob.is_empty(), "an empty blob is not filled in");
        assert_eq!(read_meta(&conn).unwrap().cwd.as_deref(), Some("/work/app"));

        let found = discover::discover(&root).unwrap();
        let labels: Vec<(Uuid, &str)> = found.sessions.iter().map(|s| (s.id.parse().unwrap(), s.project_label.as_str())).collect();
        assert!(labels.contains(&(src.id, "app")) && labels.contains(&(new.id, "app")), "{labels:?}");
    }

    #[test]
    fn a_fork_keeps_the_steps_up_to_the_cut_and_links_to_its_parent() {
        let root = temp_root("fork");
        let src = session(&root);
        let before = std::fs::read(&src.db).unwrap();

        // Cut on the second turn's call: its result comes along.
        let r = fork(&src.db, agy_step_uuid(src.id, 4)).unwrap();
        let new = SessionFiles::from_db(Path::new(&r.new_path)).unwrap();
        assert_eq!(r.new_session_id, new.id.to_string());
        assert_eq!(r.provider, Provider::Agy);
        assert_eq!(step_ids(&new.db), vec![0, 1, 2, 3, 4, 5]);
        assert_eq!(std::fs::read(&src.db).unwrap(), before, "the source is untouched");
        assert!(leftovers(&root).is_empty());
        assert!(!sidecar(&new.db, "-wal").exists());

        let conn = open_db_ro(&new.db).unwrap();
        let meta = read_meta(&conn).unwrap();
        assert_eq!(meta.fork, Some((src.id, 5)));
        assert_eq!(meta.cwd.as_deref(), Some("/work/app"));
        let cascade: String = conn.query_row("SELECT cascade_id FROM trajectory_meta", [], |r| r.get(0)).unwrap();
        assert_eq!(cascade, new.id.to_string());
        let blob: Vec<u8> = conn.query_row("SELECT data FROM trajectory_metadata_blob", [], |r| r.get(0)).unwrap();
        let m = Message::parse(&blob).unwrap();
        assert_eq!(m.str(6), Some(new.id.to_string().as_str()));
        assert_eq!(m.bytes(18), Some(&b"default-cli-project"[..]), "fields it does not know are kept");
        let battles: i64 = conn.query_row("SELECT COUNT(*) FROM battle_mode_infos", [], |r| r.get(0)).unwrap();
        assert_eq!(battles, 0);

        let last = |b: &Vec<u8>| Message::parse(b).unwrap().varint(3);
        assert_eq!(blobs(&new.db, "executor_metadata").iter().map(last).collect::<Vec<_>>(), vec![Some(5)]);
        let gens: Vec<Vec<u64>> = blobs(&new.db, "gen_metadata").iter().map(|b| Message::parse(b).unwrap().varints(2)).collect();
        assert_eq!(gens, vec![vec![1, 2], vec![4, 5]]);

        // The kept result now points into the fork's own brain/, which has the output it names.
        let (payload, render): (Vec<u8>, Vec<u8>) =
            conn.query_row("SELECT step_payload, render_info FROM steps WHERE idx = 2", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        let (own, theirs) = (format!("brain/{}/", new.id), format!("brain/{}", src.id));
        for blob in [&payload, &render] {
            assert!(blob.windows(own.len()).any(|w| w == own.as_bytes()));
            assert!(!blob.windows(theirs.len()).any(|w| w == theirs.as_bytes()));
        }
        assert!(Message::parse(&payload).is_some(), "lengths still add up");
        let export = std::fs::read_to_string(new.transcript()).unwrap();
        assert_eq!(export.lines().count(), 6);
        assert!(export.contains(&own) && !export.contains(&src.id.to_string()));

        let g = new.brain().join(".system_generated");
        assert_eq!(std::fs::read_to_string(g.join("steps/2/output.txt")).unwrap(), "a\nb\n");
        assert!(g.join("steps/5/output.txt").is_file(), "the cut step's own output is kept");
        for gone in ["logs/chunks", "messages", "subagents"] {
            assert!(!g.join(gone).exists(), "{gone} is not copied");
        }
        assert!(new.brain().join(".user_uploaded/shot.png").is_file());
        assert!(new.brain().join("plan.md").is_file());
        assert!(!new.annotation().exists(), "the parent's title is not the fork's");

        // Discovery and the reader see it as a fork of the source.
        let found = discover::discover(&root).unwrap();
        let s = found.sessions.iter().find(|s| s.id == new.id.to_string()).unwrap();
        assert_eq!(s.forked_from, Some(src.id.to_string()));
        let rendered = transcript::open(&new.db, String::new(), crate::store::Generating::Draw).unwrap();
        assert_eq!(rendered.turns.len(), 4);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_fork_that_ends_on_an_open_call_says_so() {
        let root = temp_root("fork-open-call");
        let ls = |dir: &str| ("run_command", json!({ "CommandLine": format!("ls {dir}") }));
        let opens = |f: &mut Fixture, cut: u64| -> Vec<String> {
            let made = fork(&f.write().db, agy_step_uuid(f.cid, cut)).unwrap();
            made.repairs.into_iter().map(|v| format!("{}: {}", v.kind, v.detail)).collect()
        };
        let mut f = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        f.user("go").planner("", &[ls("a"), ls("b")]);
        let ids: Vec<String> = f.steps[1].calls.iter().map(|c| c.0.clone()).collect();
        let open = |id: &str| format!("open_trailing_tool_use: run_command ({id}) had no result yet, so the fork goes on without one");
        assert_eq!(opens(&mut f, 1), [open(&ids[0]), open(&ids[1])], "no result row at all");
        assert!(opens(&mut f, 0).is_empty(), "the prompt before the calls");

        f.result("a's files").result("b's files").step(|s| s.status = 2);
        assert_eq!(opens(&mut f, 1), [open(&ids[1])], "one answered, one whose row still runs");
        f.step(|s| s.status = 3);
        assert!(opens(&mut f, 1).is_empty(), "both answered");

        f.planner("", &[ls("c")]).canceled_result().user("next");
        assert!(opens(&mut f, 4).is_empty(), "a canceled call is settled");
        assert!(opens(&mut f, 6).is_empty(), "a prompt after settled calls");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_fork_at_a_slash_command_ends_on_it() {
        let root = temp_root("fork-command");
        let cid = Uuid::new_v4();
        let mut f = Fixture::new(&root, cid, "/work/app");
        f.user("hi").planner("hello", &[]).user("/rename better name").planner("Renamed.", &[]);
        let src = f.write();
        let r = fork(&src.db, agy_step_uuid(cid, 2)).unwrap();
        let new = SessionFiles::from_db(Path::new(&r.new_path)).unwrap();
        assert_eq!(step_ids(&new.db), vec![0, 1, 2]);
        let rendered = transcript::open(&new.db, String::new(), crate::store::Generating::Draw).unwrap();
        let last = rendered.turns.last().unwrap();
        assert!(matches!(last, RenderedTurn::Command { command, .. } if command == "/rename better name"), "{last:?}");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_fork_at_the_first_turn_drops_later_executions_and_their_outputs() {
        let root = temp_root("fork-first");
        let src = session(&root);
        let r = fork(&src.db, agy_step_uuid(src.id, 1)).unwrap();
        let new = SessionFiles::from_db(Path::new(&r.new_path)).unwrap();
        assert_eq!(step_ids(&new.db), vec![0, 1, 2], "the call's result comes along");
        let lasts: Vec<_> = blobs(&new.db, "executor_metadata").iter().map(|b| Message::parse(b).unwrap().varint(3)).collect();
        assert_eq!(lasts, vec![Some(2)], "the spanning execution is clamped and the next one dropped");
        let gen = blobs(&new.db, "gen_metadata");
        assert_eq!(gen.len(), 1);
        assert_eq!(Message::parse(&gen[0]).unwrap().bytes(30), Some(&b"kept"[..]));
        assert!(!new.brain().join(".system_generated/steps/5").exists());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_fork_of_a_fork_names_its_direct_parent() {
        let root = temp_root("fork-twice");
        let src = session(&root);
        let first = fork(&src.db, agy_step_uuid(src.id, 7)).unwrap();
        let second = fork(Path::new(&first.new_path), agy_step_uuid(Uuid::parse_str(&first.new_session_id).unwrap(), 2)).unwrap();
        let meta = read_meta(&open_db_ro(Path::new(&second.new_path)).unwrap()).unwrap();
        assert_eq!(meta.fork, Some((Uuid::parse_str(&first.new_session_id).unwrap(), 2)));
        assert!(!meta.subagent);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn nothing_is_left_behind_when_a_fork_is_refused() {
        let root = temp_root("fork-refused");
        let src = session(&root);
        let err = fork(&src.db, Uuid::new_v4()).unwrap_err();
        assert!(err.to_string().contains("is not in this session"), "{err}");

        let conn = Connection::open(&src.db).unwrap();
        conn.execute("UPDATE steps SET step_format = 1 WHERE idx = 0", []).unwrap();
        drop(conn);
        let err = fork(&src.db, agy_step_uuid(src.id, 1)).unwrap_err();
        assert!(err.to_string().contains("step_format"), "{err}");

        assert!(leftovers(&root).is_empty());
        let forks = std::fs::read_dir(root.join("conversations")).unwrap().count();
        assert_eq!(forks, 1, "only the source");
        std::fs::remove_dir_all(&root).ok();
    }

    /// A session that started two subagents: `Runner` named only in its spawn call's result, as `agy` 1.5.16 writes
    /// one, `Scout` only in a manifest; each reported back by a message.
    fn spawning(root: &Path) -> (SessionFiles, [SessionFiles; 2]) {
        let (cid, runner, scout) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let log = format!("file://{}/brain/{runner}/.system_generated/logs/transcript.jsonl", root.display());
        let created = format!("Created the following subagent:\n{{\n  \"conversationId\":  \"{runner}\",\n  \"logAbsoluteUri\":  \"{log}\"\n}}");
        let mut f = Fixture::new(root, cid, "/work/app");
        f.user("start two")
            .planner("", &[("invoke_subagent", json!({ "Role": "Runner" })), ("invoke_subagent", json!({ "Role": "Scout" }))])
            .result(&created)
            .result("Created the scout")
            .system(&format!("[Message] timestamp=2026-11-25T09:42:46Z sender={runner} priority=MESSAGE_PRIORITY_HIGH content=ran it"))
            .system(&format!("[Message] timestamp=2026-11-25T09:42:47Z sender={scout} priority=MESSAGE_PRIORITY_HIGH content=found it"))
            .planner("both reported", &[]);
        let src = f.write();
        let conn = Connection::open(&src.db).unwrap();
        let mut payload: Vec<u8> = conn.query_row("SELECT step_payload FROM steps WHERE idx = 2", [], |r| r.get(0)).unwrap();
        payload.extend(proto::encode(&[bytes(25, created.as_bytes())]));
        conn.execute("UPDATE steps SET step_payload = ?1 WHERE idx = 2", params![payload]).unwrap();
        drop(conn);
        std::fs::create_dir_all(src.subagents_dir()).unwrap();
        let manifest = json!({ "conversationId": scout.to_string(), "spawnStepIndex": 3 });
        std::fs::write(src.subagents_dir().join(format!("{scout}.json")), manifest.to_string()).unwrap();
        let children = [runner, scout].map(|c| {
            let child = Fixture::new(root, c, "/work/app").system(&format!("[Message] sender={cid} content=go")).write();
            std::fs::create_dir_all(child.brain().join(".system_generated/messages")).unwrap();
            child
        });
        let row = |id: Uuid, parent: Option<Uuid>| SummaryFixture { id, parent, nesting_depth: parent.map_or(0, |_| 1), ..Default::default() };
        write_summaries(root, &[row(cid, None), row(runner, Some(cid)), row(scout, Some(cid))]);
        (src, children)
    }

    fn whole_tree(files: &SessionFiles) -> Vec<(PathBuf, Vec<u8>)> {
        let mut out = vec![(files.db.clone(), std::fs::read(&files.db).unwrap())];
        let mut stack = vec![files.brain()];
        while let Some(dir) = stack.pop() {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                if e.file_type().unwrap().is_dir() {
                    stack.push(e.path());
                } else {
                    out.push((e.path(), std::fs::read(e.path()).unwrap()));
                }
            }
        }
        out.sort();
        out
    }

    #[test]
    fn a_fork_past_its_subagents_keeps_their_work_but_cannot_reach_them() {
        let root = temp_root("fork-subagents");
        let (src, children) = spawning(&root);
        let before: Vec<_> = children.iter().map(whole_tree).collect();

        let r = fork(&src.db, agy_step_uuid(src.id, 6)).unwrap();
        let new = SessionFiles::from_db(Path::new(&r.new_path)).unwrap();
        assert_eq!(step_ids(&new.db), (0..=6).collect::<Vec<_>>());

        let conn = open_db_ro(&new.db).unwrap();
        let payloads: Vec<Vec<u8>> = {
            let mut stmt = conn.prepare("SELECT step_payload FROM steps ORDER BY idx").unwrap();
            stmt.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
        };
        let export = std::fs::read_to_string(new.transcript()).unwrap();
        let holds = |b: &[u8], id: &Uuid| b.windows(36).any(|w| w == id.to_string().as_bytes());
        for child in &children {
            assert!(!payloads.iter().any(|p| holds(p, &child.id)), "the fork's steps don't name {}", child.id);
            assert!(!export.contains(&child.id.to_string()));
        }
        // Each subagent gets one fresh id, the same in its spawn result and in the report it sent.
        let sender = regex::Regex::new(r"sender=([0-9a-f-]{36})").unwrap();
        let senders: Vec<&str> = sender.captures_iter(&export).map(|c| c.get(1).unwrap().as_str()).collect();
        assert_eq!(senders.len(), 2);
        assert!(senders.iter().all(|s| !root.join("conversations").join(format!("{s}.db")).exists()), "naming no conversation");
        assert!(export.contains(&format!("\\\"conversationId\\\":  \\\"{}\\\"", senders[0])), "{export}");
        assert!(export.contains(&format!("brain/{}/.system_generated/logs", senders[0])), "the log path follows");
        assert!(holds(&payloads[2], &Uuid::parse_str(senders[0]).unwrap()));

        // Nothing that makes them the fork's comes along, and the subagents themselves are untouched.
        assert!(!new.subagents_dir().exists());
        assert_eq!(children.iter().map(whole_tree).collect::<Vec<_>>(), before);
        let found = discover::discover(&root).unwrap();
        let mut listed: Vec<Uuid> = found.sessions.iter().map(|s| s.id.parse().unwrap()).collect();
        listed.sort();
        let mut want = vec![src.id, new.id];
        want.sort();
        assert_eq!(listed, want, "the source's subagents stay hidden");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_fork_before_a_subagent_has_none_to_hide() {
        let root = temp_root("fork-before-subagents");
        let (src, children) = spawning(&root);
        let r = fork(&src.db, agy_step_uuid(src.id, 0)).unwrap();
        let export = std::fs::read_to_string(SessionFiles::from_db(Path::new(&r.new_path)).unwrap().transcript()).unwrap();
        assert_eq!(export.lines().count(), 1);
        assert!(children.iter().all(|c| !export.contains(&c.id.to_string())));
        std::fs::remove_dir_all(&root).ok();
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn an_open_session_forks_as_of_its_last_commit() {
        use std::os::unix::io::AsRawFd;
        let root = temp_root("fork-open");
        let src = session(&root);
        let holder = std::fs::File::open(src.presence_lock()).unwrap();
        // SAFETY: the descriptor is open for the call.
        assert_eq!(unsafe { libc::flock(holder.as_raw_fd(), libc::LOCK_EX) }, 0);
        // As a running `agy` leaves it: a commit only its WAL holds, and a write still in progress.
        let writer = Connection::open(&src.db).unwrap();
        writer.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
        writer.execute("UPDATE steps SET status = 99 WHERE idx = 0", []).unwrap();
        writer.execute_batch("BEGIN IMMEDIATE; UPDATE steps SET status = 77 WHERE idx = 1;").unwrap();

        let r = fork(&src.db, agy_step_uuid(src.id, 4)).unwrap();
        let conn = open_db_ro(Path::new(&r.new_path)).unwrap();
        let status = |idx: i64| conn.query_row("SELECT status FROM steps WHERE idx = ?1", [idx], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(status(0), 99, "the committed write is in the fork");
        assert_ne!(status(1), 77, "the uncommitted one is not");
        assert_eq!(step_ids(Path::new(&r.new_path)), vec![0, 1, 2, 3, 4, 5]);
        assert!(leftovers(&root).is_empty());
        writer.execute_batch("ROLLBACK").unwrap();
        drop((writer, holder));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn only_whole_ids_are_rewritten() {
        let (a, b) = ("11111111-2222-3333-4444-555555555555", "99999999-8888-7777-6666-000000000000");
        let text = format!("x brain/{a}/f brain/{a} brain/{a}0 brain/{a}-x brain/{a}\"");
        let out = String::from_utf8(replace_whole(text.as_bytes(), &format!("brain/{a}"), &format!("brain/{b}"), false).unwrap()).unwrap();
        assert_eq!(out, format!("x brain/{b}/f brain/{b} brain/{a}0 brain/{a}-x brain/{b}\""));
        assert_eq!(replace_whole(b"no refs here", a, b, false), None);
        let bare = format!("sender={a} f{a} {a}0 \"{a}\"");
        let out = String::from_utf8(replace_whole(bare.as_bytes(), a, b, true).unwrap()).unwrap();
        assert_eq!(out, format!("sender={b} f{a} {a}0 \"{b}\""), "a bare id is whole on both sides");
    }
}
