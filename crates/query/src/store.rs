//! The SQLite file that holds every session's rows, Claude Code's and the Antigravity CLI's, and the sync that keeps
//! it current: a session is re-read when the signature of the files it was read from is not the one stored.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Context, Result};
use rayon::prelude::*;
use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::json;

use claude_code_manager_core::session::reader::family::Family;
use claude_code_manager_core::store::agy::{self, transcript};
use claude_code_manager_core::store::paths::{self, Roots};
use claude_code_manager_core::store::{open_session, Provider};

use crate::children;
use crate::rows::{self, SessionRows, Source};

/// The layout of the stored rows. A store written by another version is deleted and rebuilt.
/// `ROWS_HASH` in the tests pins what one fixture stores: when it moves, move this.
pub const VERSION: i32 = 5;
pub const ROWS_HASH: &str = "90a2d5962eb8583f";

const BUSY: Duration = Duration::from_secs(10);

pub const SCHEMA: &str = "
create table s_sessions(
  key integer primary key, id text not null, provider text not null, path text not null unique, dir text not null,
  sig int not null, birth_ns int not null,
  cwd text, project text, branch text, title text, started text, ended text,
  turns int, prompts int, calls int, failed int, compactions int, abandoned int, subagents int, workflows int,
  in_tok int, out_tok int, cache_write int, cache_read int, read_chars int, stamp text, versions text, error text);
create table s_turns(
  session int not null, n int not null, id text not null, ts text, kind text not null, key int, reply_n int,
  model text, effort text, skill text, version text, source text, after_interrupt int, interrupted int not null,
  calls int not null,
  failed int not null, in_tok int, out_tok int, cache_write int, cache_read int, closing_at int, prev_a int,
  lc_n int, lc_k int, chars int not null, text text not null);
create unique index s_turns_at on s_turns(session, n);
create index s_turns_key on s_turns(key, session, n) where key is not null;
create table s_calls(
  session int not null, n int not null, k int not null, ts text, tool text not null, op text, summary text not null,
  input_chars int not null, program text, programs text, path text, is_error int, rejected int not null,
  signature text, result_chars int, result_lines int, duration_ms int, meta text, input text not null,
  result_head text, result_tail text);
create unique index s_calls_at on s_calls(session, n, k);
create table s_replies(
  session int not null, n int not null, trigger text not null, turns int not null, calls int not null,
  failed int not null, out_tok int not null, duration_ms int, closing_n int);
create unique index s_replies_at on s_replies(session, n);
create table s_questions(
  session int not null, n int not null, k int not null, q int not null, ts text, header text, question text not null,
  options text not null, answer text, rejected int not null, wait_ms int);
create index s_questions_at on s_questions(session, n, k);
create table s_events(session int not null, n int, ts text, type text not null, data text not null);
create index s_events_at on s_events(session, n);
create table s_children(
  session int not null, child text not null, kind text not null, parent text not null, workflow text not null,
  call_at text not null, name text, role text, model text, state text, turns int, calls int, failed int, in_tok int,
  out_tok int, cache_write int, cache_read int, duration_ms int);
create index s_children_at on s_children(session, child);
create table s_workflows(
  session int not null, wf text not null, call_at text not null, name text, status text, summary text, model text,
  phases int not null, agents int, calls int, tokens int, duration_ms int, error text, result_head text);
create index s_workflows_at on s_workflows(session, wf);
create table s_swarms(
  session int not null, swarm_id text, title text, goal text, members int not null, posts int not null, inherited int not null);
create index s_swarms_at on s_swarms(session);
create table s_board(
  session int not null, seq int not null, ts text, kind text not null, agent text not null, mentions text not null, text text not null);
create index s_board_at on s_board(session, seq);
";

const CHILD_TABLES: &[&str] =
    &["s_turns", "s_calls", "s_replies", "s_questions", "s_events", "s_children", "s_workflows", "s_swarms", "s_board"];

/// FNV-1a: the same in every build, unlike std's hasher.
#[derive(Clone, Copy)]
struct Fnv(u64);

impl Fnv {
    fn new() -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }

    fn eat(mut self, bytes: &[u8]) -> Fnv {
        for b in bytes.iter().chain(&[0xff]) {
            self.0 = (self.0 ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        self
    }
}

fn canonical(root: &Path) -> String {
    root.canonicalize().unwrap_or_else(|_| root.to_path_buf()).to_string_lossy().into_owned()
}

/// The store for the sessions under `roots`: one file per pair of roots, named by a hash of their paths.
pub fn db_path(roots: &Roots, cache_dir: &Path) -> PathBuf {
    let root = |r: &Option<PathBuf>| r.as_deref().map(canonical).unwrap_or_default();
    let h = Fnv::new().eat(root(&roots.claude).as_bytes()).eat(root(&roots.agy).as_bytes());
    cache_dir.join(format!("sessions-{:016x}.db", h.0))
}

/// Where the first version of the store kept a Claude root's sessions: named by that root alone.
fn v1_path(claude: &Path, cache_dir: &Path) -> PathBuf {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in canonical(claude).bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    cache_dir.join(format!("sessions-{h:016x}.db"))
}

fn ns(t: std::io::Result<SystemTime>) -> i64 {
    t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as i64)
}

/// What a session is read from, as `stat` describes it.
#[derive(Debug, Clone)]
struct File {
    provider: Provider,
    /// The transcript, or the Antigravity session's database.
    path: PathBuf,
    /// A Claude Code session's project directory; empty for an Antigravity one.
    dir: String,
    id: String,
    sig: i64,
    birth_ns: i64,
}

/// A file's size and modification time, or that it is absent.
fn stat_sig(h: Fnv, path: &Path) -> Fnv {
    match std::fs::metadata(path) {
        Ok(meta) => h.eat(&meta.len().to_le_bytes()).eat(&ns(meta.modified()).to_le_bytes()),
        Err(_) => h.eat(b"absent"),
    }
}

/// `h` with every file the children of the session at `path` are read from folded in.
fn children_sig(provider: Provider, path: &Path, h: Fnv) -> Fnv {
    Family::sources(path, provider).iter().fold(h, |h, p| stat_sig(h, p))
}

fn claude_files(root: &Path, out: &mut Vec<File>) {
    let Ok(projects) = std::fs::read_dir(paths::projects_dir(root)) else { return };
    for dir in projects.flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        let Some(dir_name) = dir.file_name().and_then(|n| n.to_str()).map(str::to_string) else { continue };
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let stem = path.file_stem().and_then(|s| s.to_str()).filter(|s| uuid::Uuid::parse_str(s).is_ok());
            let (Some(id), true) = (stem, path.extension().is_some_and(|x| x == "jsonl")) else { continue };
            let Ok(meta) = entry.metadata() else { continue };
            out.push(File {
                provider: Provider::Claude,
                id: id.to_string(),
                dir: dir_name.clone(),
                sig: children_sig(Provider::Claude, &path, stat_sig(Fnv::new(), &path)).0 as i64,
                birth_ns: ns(meta.created().or_else(|_| meta.modified())),
                path,
            });
        }
    }
}

/// `agy` writes through the WAL, so its database alone stays old while a session runs; a title can change
/// in `conversation_summaries.db` alone, and a fork's with its ancestor's.
fn agy_files(root: &Path, out: &mut Vec<File>) -> Result<()> {
    let (sessions, _) = agy::cli_sessions(root)?;
    let titles = agy::summaries(root).unwrap_or_default();
    for f in sessions {
        let mut h = Fnv::new();
        for path in [f.db.clone(), f.wal(), f.transcript(), f.annotation()] {
            h = stat_sig(h, &path);
        }
        h = children_sig(Provider::Agy, &f.db, h);
        h = h.eat(agy::conversation_name_on_disk(root, &titles.rows, f.id).unwrap_or_default().as_bytes());
        let meta = std::fs::metadata(&f.db).ok();
        out.push(File {
            provider: Provider::Agy,
            id: f.id.to_string(),
            dir: String::new(),
            sig: h.0 as i64,
            birth_ns: meta.map_or(0, |m| ns(m.created().or_else(|_| m.modified()))),
            path: f.db,
        });
    }
    Ok(())
}

fn stat_all(roots: &Roots) -> Result<Vec<File>> {
    let mut out = Vec::new();
    if let Some(root) = &roots.claude {
        claude_files(root, &mut out);
    }
    if let Some(root) = &roots.agy {
        agy_files(root, &mut out)?;
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// What one sync did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Synced {
    pub read: usize,
    pub removed: usize,
}

/// What the store holds, for `sessions cache`.
#[derive(Debug, Clone)]
pub struct Info {
    pub path: PathBuf,
    pub bytes: u64,
    pub sessions: usize,
    /// Sessions by the CLI that recorded them.
    pub providers: Vec<(String, usize)>,
    pub errors: Vec<(String, String)>,
}

/// What turns a session read off disk into its rows: [`rows::of`], or a test's stand-in.
pub type Build = dyn Fn(Source<'_>) -> SessionRows + Sync + std::panic::RefUnwindSafe;

/// What a sync has to do.
struct Stale {
    /// Transcripts to read, each with the key of the session it replaces.
    changed: Vec<(File, Option<i64>)>,
    /// Stored sessions whose file is gone.
    gone: Vec<i64>,
}

pub struct Store {
    pub conn: Connection,
    pub path: PathBuf,
    roots: Roots,
}

/// Read and render one session. A render that panics is an error for that session, not for the sync.
fn load(file: &File, build: &Build) -> Result<SessionRows, String> {
    let work = || match file.provider {
        Provider::Claude => open_session(file.path.clone(), String::new()).map(|s| build(Source::Claude { session: &s, dir: &file.dir })),
        Provider::Agy => transcript::read(&file.path).map(|r| build(Source::Agy(Box::new(r)))),
    };
    match std::panic::catch_unwind(work) {
        Ok(Ok(rows)) => Ok(rows),
        Ok(Err(e)) => Err(format!("{e:#}")),
        Err(panic) => {
            let what = panic.downcast_ref::<String>().map(String::as_str).or_else(|| panic.downcast_ref::<&str>().copied());
            Err(format!("the reader panicked: {}", what.unwrap_or("no message")))
        }
    }
}

/// Keep the sync's worker threads from printing a panic that `load` turns into a stored error.
fn quiet_worker_panics() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let default = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !std::thread::current().name().is_some_and(|n| n.starts_with(WORKER)) {
                default(info);
            }
        }));
    });
}

const WORKER: &str = "ccm-sync";

impl Store {
    /// Open the store for `roots` under `cache_dir`, creating it or replacing one of another version.
    pub fn open(roots: &Roots, cache_dir: &Path) -> Result<Store> {
        std::fs::create_dir_all(cache_dir).with_context(|| format!("could not create {}", cache_dir.display()))?;
        let path = db_path(roots, cache_dir);
        let _guard = Self::guard(&path)?;
        if let Some(claude) = &roots.claude {
            Self::drop_v1(&v1_path(claude, cache_dir), &path)?;
        }
        let empty = |c: &Connection| c.query_row("select count(*) from sqlite_master", [], |r| r.get::<_, i64>(0)).map(|n| n == 0);
        let conn = Self::connect(&path)?;
        let version: i32 = conn.query_row("pragma user_version", [], |r| r.get(0))?;
        let mut conn = if version != VERSION && !empty(&conn)? {
            drop(conn);
            Self::remove(&path)?;
            Self::connect(&path)?
        } else {
            conn
        };
        // Only a new store takes the write lock here, so opening one another command is syncing never waits on it.
        if empty(&conn)? {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if empty(&tx)? {
                tx.execute_batch(&format!("{SCHEMA} pragma user_version = {VERSION};"))?;
            }
            tx.commit()?;
        }
        Ok(Store { conn, path, roots: roots.clone() })
    }

    /// Holds `<store>.lock` while the store is opened, replaced or deleted: a command that deleted the files under
    /// another's open connection would corrupt them, and two that found it empty would both write the schema.
    fn guard(path: &Path) -> Result<std::fs::File> {
        let mut name = path.as_os_str().to_owned();
        name.push(".lock");
        let mut options = std::fs::OpenOptions::new();
        options.create(true).truncate(false).write(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let lock = options.open(PathBuf::from(&name)).with_context(|| format!("could not open {}", name.display()))?;
        lock.lock().with_context(|| format!("could not lock {}", name.display()))?;
        Ok(lock)
    }

    /// The first version's store is as large as this one and no longer read: it goes on the first open.
    fn drop_v1(old: &Path, new: &Path) -> Result<()> {
        if old == new || !old.exists() {
            return Ok(());
        }
        let version = Connection::open_with_flags(old, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .and_then(|c| c.query_row("pragma user_version", [], |r| r.get::<_, i32>(0)));
        if version.is_ok_and(|v| v == 1) {
            Self::remove(old)?;
        }
        Ok(())
    }

    fn connect(path: &Path) -> Result<Connection> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // Created before SQLite opens it, so the file and its WAL are the user's alone from the start.
            std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(path)?;
        }
        let conn = Connection::open(path).with_context(|| format!("could not open {}", path.display()))?;
        conn.busy_timeout(BUSY)?;
        conn.execute_batch("pragma journal_mode = wal; pragma synchronous = normal; pragma temp_store = memory; pragma cache_size = -65536;")?;
        Ok(conn)
    }

    /// Remove the store's files once no other command is opening it. The transcripts are the only source of truth, so
    /// nothing is lost.
    pub fn delete(path: &Path) -> Result<()> {
        let _guard = Self::guard(path)?;
        Self::remove(path)
    }

    fn remove(path: &Path) -> Result<()> {
        for suffix in ["", "-wal", "-shm"] {
            let mut name = path.as_os_str().to_owned();
            name.push(suffix);
            match std::fs::remove_file(PathBuf::from(name)) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).with_context(|| format!("could not remove {}", path.display())),
            }
        }
        Ok(())
    }

    fn stale(conn: &Connection, roots: &Roots) -> Result<Stale> {
        let mut stored: HashMap<String, (i64, i64)> = HashMap::new();
        let mut q = conn.prepare("select path, key, sig from s_sessions")?;
        for row in q.query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?))))? {
            let (path, facts) = row?;
            stored.insert(path, facts);
        }
        let mut changed = Vec::new();
        for file in stat_all(roots)? {
            match stored.remove(file.path.to_string_lossy().as_ref()) {
                Some((_, sig)) if sig == file.sig => {}
                Some((key, _)) => changed.push((file, Some(key))),
                None => changed.push((file, None)),
            }
        }
        Ok(Stale { changed, gone: stored.into_values().map(|(key, _)| key).collect() })
    }

    /// Bring the store up to date with the transcripts under the root.
    pub fn sync(&mut self) -> Result<Synced> {
        self.sync_with(&rows::of)
    }

    /// [`Store::sync`] with the rows of each session made by `build`.
    pub fn sync_with(&mut self, build: &Build) -> Result<Synced> {
        let stale = Self::stale(&self.conn, &self.roots)?;
        if stale.changed.is_empty() && stale.gone.is_empty() {
            return Ok(Synced::default());
        }
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| {
            anyhow!("the session store is busy: another ccm command has been syncing it for over {} s ({e})", BUSY.as_secs())
        })?;
        // Another command may have done the work while this one waited for the lock.
        let Stale { changed, gone } = Self::stale(&tx, &self.roots)?;
        for key in &gone {
            remove(&tx, *key)?;
            tx.execute("delete from s_sessions where key = ?", [key])?;
        }
        quiet_worker_panics();
        let pool = rayon::ThreadPoolBuilder::new().thread_name(|i| format!("{WORKER}-{i}")).build()?;
        let (send, recv) = std::sync::mpsc::sync_channel::<(usize, Result<SessionRows, String>)>(32);
        let written = std::thread::scope(|scope| -> Result<()> {
            let files = &changed;
            scope.spawn(move || {
                pool.install(|| {
                    files.par_iter().enumerate().for_each_with(send, |send, (i, (file, _))| {
                        let _ = send.send((i, load(file, build)));
                    });
                });
            });
            for (i, loaded) in recv {
                let (file, key) = &changed[i];
                if let Some(key) = key {
                    remove(&tx, *key)?;
                }
                write(&tx, file, *key, &loaded)?;
            }
            Ok(())
        });
        written?;
        tx.commit()?;
        // A first build leaves a WAL as large as the store; fold it in so the cache is not kept twice.
        let _ = self.conn.execute_batch("pragma wal_checkpoint(truncate)");
        Ok(Synced { read: changed.len(), removed: gone.len() })
    }

    pub fn info(&self) -> Result<Info> {
        let mut bytes = 0u64;
        for suffix in ["", "-wal"] {
            let mut name = self.path.as_os_str().to_owned();
            name.push(suffix);
            bytes += std::fs::metadata(PathBuf::from(name)).map_or(0, |m| m.len());
        }
        let sessions: i64 = self.conn.query_row("select count(*) from s_sessions", [], |r| r.get(0))?;
        let mut q = self.conn.prepare("select provider, count(*) from s_sessions group by provider order by provider = 'agy'")?;
        let providers = q.query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as usize)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let mut q = self.conn.prepare("select path, error from s_sessions where error is not null order by path")?;
        let errors = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Info { path: self.path.clone(), bytes, sessions: sessions as usize, providers, errors })
    }
}

fn remove(conn: &Connection, key: i64) -> Result<()> {
    for table in CHILD_TABLES {
        conn.prepare_cached(&format!("delete from {table} where session = ?"))?.execute([key])?;
    }
    Ok(())
}

fn write(conn: &Connection, file: &File, key: Option<i64>, loaded: &Result<SessionRows, String>) -> Result<()> {
    let empty = SessionRows::default();
    let (r, error) = match loaded {
        Ok(r) => (r, None),
        Err(e) => (&empty, Some(e.as_str())),
    };
    let ok = error.is_none();
    let count = |n: usize| ok.then_some(n as i64);
    conn.prepare_cached(
        "insert or replace into s_sessions values (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
    )?
    .execute(params![
        key,
        file.id,
        file.provider.as_str(),
        file.path.to_string_lossy(),
        file.dir,
        file.sig,
        file.birth_ns,
        r.cwd,
        r.project,
        r.branch,
        ok.then_some(&r.title),
        r.started,
        r.ended,
        count(r.turn_rows.len()),
        count(r.prompts),
        count(r.calls),
        count(r.failed),
        count(r.compactions),
        count(r.abandoned),
        count(r.subagents),
        count(r.workflows),
        r.tokens[0].filter(|_| ok).map(|n| n as i64),
        r.tokens[1].filter(|_| ok).map(|n| n as i64),
        r.tokens[2].filter(|_| ok).map(|n| n as i64),
        r.tokens[3].filter(|_| ok).map(|n| n as i64),
        count(r.read_chars),
        r.stamp,
        ok.then(|| json!(r.versions).to_string()),
        error,
    ])?;
    let session = key.unwrap_or_else(|| conn.last_insert_rowid());

    let mut turns = conn.prepare_cached("insert into s_turns values (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")?;
    for t in &r.turn_rows {
        let tok = |i: usize| t.tokens.and_then(|u| u[i]).map(|n| n as i64);
        turns.execute(params![
            session,
            t.n as i64,
            t.id,
            t.ts,
            t.kind,
            t.key,
            t.reply_n.map(|n| n as i64),
            t.model,
            t.effort,
            t.skill,
            t.version,
            t.source,
            t.after_interrupt,
            t.interrupted,
            t.calls as i64,
            t.failed as i64,
            tok(0),
            tok(1),
            tok(2),
            tok(3),
            t.closing_at.map(|n| n as i64),
            t.prev_a.map(|n| n as i64),
            t.last_call.map(|c| c.0 as i64),
            t.last_call.map(|c| c.1 as i64),
            t.chars as i64,
            t.text,
        ])?;
    }
    let mut calls = conn.prepare_cached("insert into s_calls values (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")?;
    for c in &r.call_rows {
        calls.execute(params![
            session,
            c.n as i64,
            c.k as i64,
            c.ts,
            c.tool,
            c.op,
            c.summary,
            c.input_chars as i64,
            c.program,
            c.programs,
            c.path,
            c.is_error,
            c.rejected,
            c.signature,
            c.result_chars.map(|n| n as i64),
            c.result_lines.map(|n| n as i64),
            c.duration_ms,
            c.meta,
            c.input,
            c.result_head,
            c.result_tail,
        ])?;
    }
    let mut replies = conn.prepare_cached("insert into s_replies values (?,?,?,?,?,?,?,?,?)")?;
    for p in &r.reply_rows {
        replies.execute(params![
            session,
            p.n as i64,
            p.trigger,
            p.turns as i64,
            p.calls as i64,
            p.failed as i64,
            p.out_tok as i64,
            p.duration_ms,
            p.closing_n.map(|n| n as i64),
        ])?;
    }
    let mut questions = conn.prepare_cached("insert into s_questions values (?,?,?,?,?,?,?,?,?,?,?)")?;
    for q in &r.question_rows {
        questions.execute(params![
            session, q.n as i64, q.k as i64, q.q as i64, q.ts, q.header, q.question, q.options, q.answer, q.rejected, q.wait_ms,
        ])?;
    }
    let mut events = conn.prepare_cached("insert into s_events values (?,?,?,?,?)")?;
    for e in &r.event_rows {
        events.execute(params![session, e.n.map(|n| n as i64), e.ts, e.kind, e.data])?;
    }
    children::write(conn, session, &r.children)
}
