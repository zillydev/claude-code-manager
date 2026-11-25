//! Fork an `agy` session at any step: a new conversation of the source's steps up to the cut, linked to its parent
//! by a `parent_references` row the way `agy`'s own `/fork` links one.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use super::proto::{self, Field, Message, Value};
use super::transcript::{read_manifests, FORK_PAST_SUBAGENT};
use super::{
    agy_step_uuid, first_subagent_step, presence, read_steps, sidecar, DbStep, SessionFiles, StepKind, PLANNER_RESPONSE,
    REF_FORK,
};
use crate::session::edit::CommitResult;
use crate::store::Provider;

/// Refuse while an `agy` process has the session open: it would go on writing a database we are reading or removing.
pub(crate) fn refuse_if_open(files: &SessionFiles, doing: &str) -> Result<()> {
    if presence::is_locked(&files.presence_lock()) {
        bail!("Cannot {doing} session {}: it is currently open in an external Antigravity CLI process. Close it first.", files.id);
    }
    Ok(())
}

/// Fork the session at `src_db` after the step whose id is `cut`. Returns the new session.
pub fn fork(src_db: &Path, cut: Uuid) -> Result<CommitResult> {
    let src = SessionFiles::from_db(src_db)
        .ok_or_else(|| anyhow!("{} is not an Antigravity CLI session (conversations/<uuid>.db)", src_db.display()))?;
    refuse_if_open(&src, "fork")?;
    if !src.db.is_file() {
        bail!("no session at {}", src.db.display());
    }
    let new = src.sibling(Uuid::new_v4());
    let mut staging = Staging::new(&src, &new)?;

    // The source is closed, so its database and WAL are at rest: a copy of both is the whole session.
    let db = staging.db();
    fs::copy(&src.db, &db).with_context(|| format!("could not copy {}", src.db.display()))?;
    if src.wal().is_file() {
        fs::copy(src.wal(), sidecar(&db, "-wal")).context("could not copy the session's WAL")?;
    }
    // An `agy` started while we copied may have torn the copy.
    refuse_if_open(&src, "fork")?;

    let mut conn = Connection::open(&db).context("could not open the fork's database")?;
    check_schema(&conn)?;
    let steps = read_steps(&conn)?;
    let k = cut_step(&steps, src.id, cut)?;
    refuse_past_subagent(&conn, &steps, &src, k)?;
    let encoded: i64 =
        conn.query_row("SELECT COUNT(*) FROM steps WHERE idx <= ?1 AND step_format != 0", [k as i64], |r| r.get(0))?;
    if encoded != 0 {
        bail!("Cannot fork: this session stores steps in a format claude-manager does not know (step_format != 0).");
    }

    let tx = conn.transaction()?;
    let (src_trajectory, trajectory_type) = rewrite_identity(&tx, src.id, new.id)?;
    trim(&tx, k)?;
    rewrite_step_paths(&tx, src.id, new.id)?;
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

    copy_brain(&src, &staging.brain(), new.id, k)?;
    // Discovery starts from `conversations/*.db`, so the database goes into place last, after its `brain/`.
    staging.place(&new)?;
    Ok(CommitResult {
        new_session_id: new.id.to_string(),
        new_path: new.db.to_string_lossy().into_owned(),
        repairs: Vec::new(),
        provider: Provider::Agy,
    })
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

/// `agy` refuses to fork a conversation that has spawned a subagent; so does this, at or after the spawn.
fn refuse_past_subagent(conn: &Connection, steps: &BTreeMap<u64, DbStep>, src: &SessionFiles, k: u64) -> Result<()> {
    let recorded = first_subagent_step(conn, steps)?.is_some_and(|s| s <= k);
    let spawned = read_manifests(src).iter().any(|m| m.spawn_step.is_some_and(|s| s <= k));
    if recorded || spawned {
        bail!("{FORK_PAST_SUBAGENT}.");
    }
    Ok(())
}

/// Give the copy its own trajectory and conversation ids, and a creation time of now. Returns the source's
/// trajectory id and type, which the fork's parent reference names.
fn rewrite_identity(conn: &Connection, src: Uuid, new: Uuid) -> Result<(String, u64)> {
    let (trajectory, kind): (String, i64) = conn
        .query_row(
            "SELECT trajectory_id, trajectory_type FROM trajectory_meta WHERE cascade_id = ?1",
            [src.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow!("Cannot fork: the session's database does not name it (trajectory_meta)"))?;
    conn.execute(
        "UPDATE trajectory_meta SET trajectory_id = ?1, cascade_id = ?2 WHERE trajectory_id = ?3",
        params![Uuid::new_v4().to_string(), new.to_string(), trajectory],
    )?;

    let blob: Option<Vec<u8>> = conn
        .query_row("SELECT data FROM trajectory_metadata_blob WHERE id = 'main'", [], |r| r.get(0))
        .optional()?
        .flatten();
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

/// Point the kept steps' references into the source's `brain/` at the fork's own copy. The ids are the same
/// length, so every protobuf length stays right; `metadata` names where each step came from and is kept.
fn rewrite_step_paths(conn: &Connection, src: Uuid, new: Uuid) -> Result<()> {
    let (from, to) = (src.to_string(), new.to_string());
    let mut stmt = conn.prepare("SELECT idx, step_payload, task_details, render_info, error_details FROM steps")?;
    let rows: Vec<(i64, [Option<Vec<u8>>; 4])> = stmt
        .query_map([], |r| Ok((r.get(0)?, [r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?])))?
        .collect::<rusqlite::Result<_>>()?;
    for (idx, blobs) in rows {
        let rewritten: Vec<Option<Vec<u8>>> =
            blobs.iter().map(|b| b.as_deref().and_then(|b| rewrite_brain_refs(b, &from, &to))).collect();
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

/// `buf` with each `brain/<from>` that is a whole id (not the start of a longer one) changed to `brain/<to>`;
/// `None` when there is none.
pub(crate) fn rewrite_brain_refs(buf: &[u8], from: &str, to: &str) -> Option<Vec<u8>> {
    let needle = format!("brain/{from}");
    let needle = needle.as_bytes();
    let mut out: Option<Vec<u8>> = None;
    let (mut copied, mut at) = (0usize, 0usize);
    while let Some(pos) = buf[at..].windows(needle.len()).position(|w| w == needle) {
        let start = at + pos;
        let end = start + needle.len();
        let whole = buf.get(end).is_none_or(|b| !(b.is_ascii_hexdigit() || *b == b'-'));
        if whole {
            let o = out.get_or_insert_with(|| Vec::with_capacity(buf.len()));
            o.extend_from_slice(&buf[copied..start]);
            o.extend_from_slice(b"brain/");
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

/// Copy `brain/<src>/` to `dest`, keeping the exports' lines up to step `k` with their paths pointed at `new`.
fn copy_brain(src: &SessionFiles, dest: &Path, new: Uuid, k: u64) -> Result<()> {
    let root = src.brain();
    if !root.is_dir() {
        return Ok(());
    }
    let from = src.id.to_string();
    let to = new.to_string();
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
                fs::write(&target, export_prefix(&lines, k, &from, &to))?;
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

/// The export's lines for steps up to `k`, with `brain/<from>` pointed at `brain/<to>`.
fn export_prefix(buf: &[u8], k: u64, from: &str, to: &str) -> Vec<u8> {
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
        match rewrite_brain_refs(line, from, to) {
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
    use super::super::{discover, open_db_ro, read_meta, transcript, INVOKE_SUBAGENT};
    use super::*;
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
        let s = found.sessions.iter().find(|s| s.id == new.id).unwrap();
        assert_eq!(s.forked_from, Some(src.id.to_string()));
        let rendered = transcript::open(&new.db, String::new()).unwrap();
        assert_eq!(rendered.turns.len(), 4);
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
        conn.execute("UPDATE steps SET step_type = ?1 WHERE idx = 5", [INVOKE_SUBAGENT]).unwrap();
        drop(conn);
        let err = fork(&src.db, agy_step_uuid(src.id, 7)).unwrap_err();
        assert!(err.to_string().contains(FORK_PAST_SUBAGENT), "{err}");
        fork(&src.db, agy_step_uuid(src.id, 1)).expect("a cut before the spawn is allowed");

        let conn = Connection::open(&src.db).unwrap();
        conn.execute("UPDATE steps SET step_format = 1 WHERE idx = 0", []).unwrap();
        drop(conn);
        let err = fork(&src.db, agy_step_uuid(src.id, 1)).unwrap_err();
        assert!(err.to_string().contains("step_format"), "{err}");

        assert!(leftovers(&root).is_empty());
        let forks = std::fs::read_dir(root.join("conversations")).unwrap().count();
        assert_eq!(forks, 2, "the source and the one allowed fork");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_spawn_recorded_only_in_a_manifest_also_stops_a_fork() {
        let root = temp_root("fork-manifest");
        let src = session(&root);
        std::fs::write(
            src.subagents_dir().join("sub.json"),
            json!({ "conversationId": Uuid::new_v4().to_string(), "spawnStepIndex": 4 }).to_string(),
        )
        .unwrap();
        assert!(fork(&src.db, agy_step_uuid(src.id, 4)).is_err());
        assert!(fork(&src.db, agy_step_uuid(src.id, 3)).is_ok());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_spawn_with_only_its_call_on_record_stops_a_fork() {
        // As agy 1.5.16 writes one: a planner calling invoke_subagent, a GENERIC result, no flag and no manifest.
        let root = temp_root("fork-plain-spawn");
        let mut f = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        f.user("first").planner("answer", &[]).user("spawn one").planner("", &[("invoke_subagent", json!({}))]).result("Created");
        let src = f.write();
        let err = fork(&src.db, agy_step_uuid(src.id, 3)).unwrap_err();
        assert!(err.to_string().contains(FORK_PAST_SUBAGENT), "{err}");
        assert!(fork(&src.db, agy_step_uuid(src.id, 2)).is_ok(), "the prompt before the spawn forks");
        std::fs::remove_dir_all(&root).ok();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_open_session_is_not_forked() {
        use std::os::unix::io::AsRawFd;
        let root = temp_root("fork-open");
        let src = session(&root);
        let holder = std::fs::File::open(src.presence_lock()).unwrap();
        // SAFETY: the descriptor is open for the call.
        assert_eq!(unsafe { libc::flock(holder.as_raw_fd(), libc::LOCK_EX) }, 0);
        let err = fork(&src.db, agy_step_uuid(src.id, 1)).unwrap_err();
        assert!(err.to_string().contains("open in an external Antigravity CLI process"), "{err}");
        assert!(leftovers(&root).is_empty());
        drop(holder);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn only_whole_brain_ids_are_rewritten() {
        let (a, b) = ("11111111-2222-3333-4444-555555555555", "99999999-8888-7777-6666-000000000000");
        let text = format!("x brain/{a}/f brain/{a} brain/{a}0 brain/{a}-x brain/{a}\"");
        let out = String::from_utf8(rewrite_brain_refs(text.as_bytes(), a, b).unwrap()).unwrap();
        assert_eq!(out, format!("x brain/{b}/f brain/{b} brain/{a}0 brain/{a}-x brain/{b}\""));
        assert_eq!(rewrite_brain_refs(b"no refs here", a, b), None);
    }
}
