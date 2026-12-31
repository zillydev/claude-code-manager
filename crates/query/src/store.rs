//! The SQLite file that holds every session's rows, whichever CLI recorded it, and the sync that keeps it current: a
//! session is re-read when the signature of what it was read from is not the one stored.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use rayon::prelude::*;
use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::json;

use claude_code_manager_core::store::agy::transcript;
use claude_code_manager_core::store::paths::Roots;
use claude_code_manager_core::store::recorded::read_recorded;
use claude_code_manager_core::store::{open_session, Provider};

use crate::children;
use crate::rows::{self, SessionRows, Source};

mod files;

use files::{canonical, stat_all, File, Fnv};

/// The layout of the stored rows. A store written by another version is deleted and rebuilt.
/// `ROWS_HASH` in the tests pins what one fixture stores: when it moves, move this.
pub const VERSION: i32 = 12;
pub const ROWS_HASH: &str = "9f479338e993f3f6";

const BUSY: Duration = Duration::from_secs(10);
const PRAGMAS: &str = "pragma journal_mode = wal; pragma synchronous = normal; pragma temp_store = memory; pragma cache_size = -65536;";
/// How many times [`Store::open`] sets the store up before giving up on a store deleted under it each time.
const OPEN_TRIES: usize = 3;

pub const SCHEMA: &str = "
create table s_sessions(
  key integer primary key, id text not null, provider text not null, path text not null unique, dir text not null,
  sig int not null, birth_ns int not null,
  cwd text, branch text, title text, started text, ended text,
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
  input_chars int not null, program text, programs text, path text, is_error int, tool_failed int, exit_code int, rejected int not null,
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
create table s_child_keys(session int not null, key int not null);
create index s_child_keys_at on s_child_keys(session);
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
    &["s_turns", "s_calls", "s_replies", "s_questions", "s_events", "s_children", "s_child_keys", "s_workflows", "s_swarms", "s_board"];

/// The store for the sessions under `roots`: one file per set of roots, named by a hash of their paths.
pub fn db_path(roots: &Roots, cache_dir: &Path) -> PathBuf {
    named_by(&root_keys(roots), cache_dir)
}

/// Where a `ccm` that knew only the first two or three CLIs kept the same sessions.
fn former_paths(roots: &Roots, cache_dir: &Path) -> [PathBuf; 2] {
    let keys = root_keys(roots);
    [2, 3].map(|known| named_by(&keys[..known], cache_dir))
}

/// The roots in the order their CLIs were added; empty for one that is not read.
fn root_keys(roots: &Roots) -> [String; 4] {
    let opencode = roots.opencode.as_ref().map(|home| &home.db);
    [roots.claude.as_ref(), roots.agy.as_ref(), roots.codex.as_ref(), opencode].map(|root| root.map(|r| canonical(r)).unwrap_or_default())
}

fn named_by(keys: &[String], cache_dir: &Path) -> PathBuf {
    let h = keys.iter().fold(Fnv::new(), |h, key| h.eat(key.as_bytes()));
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

pub struct SessionActivity {
    pub id: String,
    pub cwd: String,
    pub last: Option<String>,
}

pub struct Store {
    pub conn: Connection,
    pub path: PathBuf,
    roots: Roots,
    /// `<store>.lock`, held shared while the store is open so [`Store::delete`] waits for this command.
    _lock: std::fs::File,
}

/// Read and render one session. A render that panics is an error for that session, not for the sync.
fn load(file: &File, build: &Build) -> Result<SessionRows, String> {
    if let Some(why) = &file.unread {
        return Err(why.clone());
    }
    let work = || match file.provider {
        Provider::Claude => open_session(file.path.clone(), String::new()).map(|s| build(Source::Claude { session: &s, dir: &file.dir })),
        Provider::Agy => transcript::read(&file.path).map(|r| build(Source::Agy(Box::new(r)))),
        Provider::Codex | Provider::OpenCode => read_recorded(&file.path).map(|r| build(Source::Recorded(Box::new(r)))),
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
        if let Some(claude) = &roots.claude {
            Self::drop_v1(&v1_path(claude, cache_dir), &path)?;
        }
        for former in former_paths(roots, cache_dir).iter().filter(|former| former.exists()) {
            Self::delete(former)?;
        }
        let lock = Lock::open(&path)?;
        // A delete can land between setting the store up and taking the lock shared again, so look once more.
        for _ in 0..OPEN_TRIES {
            lock.shared()?;
            if let Some(conn) = Self::ready(&path)? {
                return Ok(Store { conn, path, roots: roots.clone(), _lock: lock.0 });
            }
            // Every command that has it open holds the lock shared, so the exclusive one waits until none reads it.
            lock.exclusive()?;
            Self::set_up(&path)?;
        }
        Err(anyhow!("{} was deleted each time this command set it up; run it again", path.display()))
    }

    /// The store at `path` once it is this version's, with its schema: opening it changes nothing on disk.
    fn ready(path: &Path) -> Result<Option<Connection>> {
        if std::fs::metadata(path).map_or(true, |m| m.len() == 0) {
            return Ok(None);
        }
        let conn = Connection::open(path).with_context(|| format!("could not open {}", path.display()))?;
        conn.busy_timeout(BUSY)?;
        let version: i32 = conn.query_row("pragma user_version", [], |r| r.get(0))?;
        if version != VERSION || empty(&conn)? {
            return Ok(None);
        }
        conn.execute_batch(PRAGMAS)?;
        Ok(Some(conn))
    }

    /// Under the exclusive lock: replace a store another version wrote, and give a new one its WAL and schema. Switching
    /// a new file to WAL takes SQLite's exclusive lock, which commands opening it at once would contend for.
    fn set_up(path: &Path) -> Result<()> {
        let mut conn = Self::connect(path)?;
        let version: i32 = conn.query_row("pragma user_version", [], |r| r.get(0))?;
        if version != VERSION && !empty(&conn)? {
            drop(conn);
            Self::remove(path)?;
            conn = Self::connect(path)?;
        }
        if empty(&conn)? {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(&format!("{SCHEMA} pragma user_version = {VERSION};"))?;
            tx.commit()?;
        }
        Ok(())
    }

    /// The first version's store is as large as this one and no longer read: it goes on the first open.
    fn drop_v1(old: &Path, new: &Path) -> Result<()> {
        if old == new || !old.exists() {
            return Ok(());
        }
        let version = Connection::open_with_flags(old, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .and_then(|c| c.query_row("pragma user_version", [], |r| r.get::<_, i32>(0)));
        if version.is_ok_and(|v| v == 1) {
            Self::delete(old)?;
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
        conn.execute_batch(PRAGMAS)?;
        Ok(conn)
    }

    /// Remove the store's files once no other command has it open: deleting them under an open connection would
    /// corrupt it. The transcripts are the only source of truth, so nothing is lost.
    pub fn delete(path: &Path) -> Result<()> {
        let lock = Lock::open(path)?;
        lock.exclusive()?;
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
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)
            .context("the session store is busy: another ccm command is syncing it")?;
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

    pub fn activity(&mut self) -> Result<Vec<SessionActivity>> {
        // A concurrent writer's last committed snapshot is enough for the workspace table.
        self.conn.busy_timeout(Duration::ZERO)?;
        if let Err(e) = self.sync() {
            if !e.downcast_ref::<rusqlite::Error>().is_some_and(|cause| cause.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy)) {
                return Err(e);
            }
        }
        let mut q = self.conn.prepare("select id, cwd, ended from s_sessions where error is null and cwd is not null order by ended desc, id")?;
        let rows = q.query_map([], |r| Ok(SessionActivity { id: r.get(0)?, cwd: r.get(1)?, last: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn info(&self) -> Result<Info> {
        let mut bytes = 0u64;
        for suffix in ["", "-wal"] {
            let mut name = self.path.as_os_str().to_owned();
            name.push(suffix);
            bytes += std::fs::metadata(PathBuf::from(name)).map_or(0, |m| m.len());
        }
        let sessions: i64 = self.conn.query_row("select count(*) from s_sessions", [], |r| r.get(0))?;
        let mut q = self.conn.prepare(&format!("select provider, count(*) from s_sessions group by provider order by {}", crate::scope::provider_order()))?;
        let providers = q.query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as usize)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let mut q = self.conn.prepare("select path, error from s_sessions where error is not null order by path")?;
        let errors = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Info { path: self.path.clone(), bytes, sessions: sessions as usize, providers, errors })
    }
}

fn empty(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row("select count(*) from sqlite_master", [], |r| r.get::<_, i64>(0)).map(|n| n == 0)
}

/// `<store>.lock`: shared while a command has the store open, exclusive while one replaces or deletes its files.
struct Lock(std::fs::File, PathBuf);

impl Lock {
    fn open(store: &Path) -> Result<Lock> {
        let mut name = store.as_os_str().to_owned();
        name.push(".lock");
        let name = PathBuf::from(name);
        let mut options = std::fs::OpenOptions::new();
        options.create(true).truncate(false).write(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = options.open(&name).with_context(|| format!("could not open {}", name.display()))?;
        Ok(Lock(file, name))
    }

    fn shared(&self) -> Result<()> {
        // flock changes a held lock by dropping it first, so two commands upgrading at once cannot wait on each other.
        self.0.unlock()?;
        self.0.lock_shared().with_context(|| format!("could not lock {}", self.1.display()))
    }

    fn exclusive(&self) -> Result<()> {
        self.0.unlock()?;
        self.0.lock().with_context(|| format!("could not lock {}", self.1.display()))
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
        "insert or replace into s_sessions values (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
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
    let mut calls = conn.prepare_cached("insert into s_calls values (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")?;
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
            c.tool_failed,
            c.exit_code,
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
