//! What the CLI writes beside its wire, done where a trace says (`--append`, `--index`, `--archive`): Claude's session
//! file, agy's conversation database, and Codex's rollouts, archive and name index, each with the live ids in place.

use std::io::Write;
use std::path::{Path, PathBuf};

use claude_code_manager_core::store::paths::encode_project_dir;

use super::{Live, Wire};

/// Appends `file` where the real CLI writes this session: Claude's `.jsonl` for this cwd, agy's conversation database.
pub(super) fn append(file: &Path, live: &Live) -> Result<(), String> {
    let Some(session) = &live.session else {
        return Err("--append needs the session: Claude's --session-id or --resume, agy's session/new, Codex's thread".into());
    };
    match live.wire {
        Wire::Claude => append_lines(file, live, session),
        Wire::Agy => append_steps(file, session),
        Wire::Codex => append_rollout(file, live, &live.rewrite(session)),
    }
}

fn append_lines(file: &Path, live: &Live, session: &str) -> Result<(), String> {
    let config = std::env::var_os("CLAUDE_CONFIG_DIR").ok_or("--append needs CLAUDE_CONFIG_DIR")?;
    let cwd = std::env::current_dir().map_err(|e| format!("cwd: {e}"))?;
    let dir = PathBuf::from(config).join("projects").join(encode_project_dir(&cwd.to_string_lossy()));
    append_rewritten(file, live, &dir.join(format!("{session}.jsonl")))
}

/// `$CODEX_HOME`, which a Codex act writes under: set, and absolute, so no act lands relative to the cwd.
fn codex_home() -> Result<PathBuf, String> {
    let home = std::env::var_os("CODEX_HOME").map(PathBuf::from).unwrap_or_default();
    if home.is_absolute() {
        Ok(home)
    } else {
        Err(format!("a Codex act needs an absolute CODEX_HOME, not {:?}", home.display().to_string()))
    }
}

/// Appends `file`'s lines to thread `thread`'s rollout under `$CODEX_HOME/sessions/`, made under a dated folder when
/// the thread has none yet.
fn append_rollout(file: &Path, live: &Live, thread: &str) -> Result<(), String> {
    let home = codex_home()?;
    let suffix = format!("-{thread}.jsonl");
    let path = find_rollout(&home.join("sessions"), &suffix)
        .unwrap_or_else(|| home.join("sessions/2026/12/10").join(format!("rollout-2026-12-10T09-48-00{suffix}")));
    append_rewritten(file, live, &path)
}

/// Appends `file`'s lines, live ids in place, to `path`, making its folder.
fn append_rewritten(file: &Path, live: &Live, path: &Path) -> Result<(), String> {
    let lines = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let body: String = lines.lines().filter(|l| !l.trim().is_empty()).map(|l| live.rewrite(l) + "\n").collect();
    path.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::OpenOptions::new().create(true).append(true).open(path))
        .and_then(|mut out| out.write_all(body.as_bytes()))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Moves the rollout of the thread the client asked to archive into `$CODEX_HOME/archived_sessions/`, as
/// `thread/archive` does.
pub(super) fn archive(live: &Live) -> Result<(), String> {
    let (Wire::Codex, Some(thread)) = (live.wire, &live.archived) else {
        return Err("--archive acts after the client's thread/archive, which names the thread".into());
    };
    let home = codex_home()?;
    let from = find_rollout(&home.join("sessions"), &format!("-{thread}.jsonl"))
        .ok_or_else(|| format!("--archive: no rollout of {thread} under {}", home.display()))?;
    let to = home.join("archived_sessions").join(from.file_name().unwrap_or_default());
    std::fs::create_dir_all(home.join("archived_sessions"))
        .and_then(|()| std::fs::rename(&from, &to))
        .map_err(|e| format!("{}: {e}", to.display()))
}

/// Adds `file`'s rows, live ids in place, to `$CODEX_HOME/session_index.jsonl`, each a `{id, thread_name,
/// updated_at}` object on a line of its own, replacing the index in one rename so no reader sees half of it.
pub(super) fn index(file: &Path, live: &Live) -> Result<(), String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("--index {}: {e}", file.display()))?;
    let mut rows = String::new();
    for (n, line) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
        let row = live.rewrite(line);
        let v: serde_json::Value = serde_json::from_str(&row).map_err(|e| format!("--index {} line {}: {e}", file.display(), n + 1))?;
        let held = v["id"].is_string() && (v["thread_name"].is_string() || v["thread_name"].is_null()) && v["updated_at"].is_string();
        if !held {
            return Err(format!("--index {} line {}: not an {{id, thread_name, updated_at}} row: {row}", file.display(), n + 1));
        }
        rows.push_str(&row);
        rows.push('\n');
    }
    let path = codex_home()?.join("session_index.jsonl");
    let mut whole = match std::fs::read_to_string(&path) {
        Ok(whole) => whole,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    if !whole.is_empty() && !whole.ends_with('\n') {
        whole.push('\n');
    }
    whole.push_str(&rows);
    let tmp = path.with_extension(format!("jsonl.{}.tmp", std::process::id()));
    let replaced = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&tmp, &whole))
        .and_then(|()| std::fs::rename(&tmp, &path));
    if replaced.is_err() {
        drop(std::fs::remove_file(&tmp));
    }
    replaced.map_err(|e| format!("{}: {e}", path.display()))
}

/// The file under `dir` whose name ends in `suffix`, at any depth.
fn find_rollout(dir: &Path, suffix: &str) -> Option<PathBuf> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_rollout(&path, suffix) {
                return Some(found);
            }
        } else if path.file_name().is_some_and(|n| n.to_string_lossy().ends_with(suffix)) {
            return Some(path);
        }
    }
    None
}

/// Copies every table's rows of the database `file` into `$HOME/.gemini/antigravity-cli/conversations/<session>.db`,
/// creating the tables it lacks, in one transaction.
fn append_steps(file: &Path, session: &str) -> Result<(), String> {
    let home = std::env::var_os("HOME").ok_or("--append needs HOME")?;
    let dir = PathBuf::from(home).join(".gemini/antigravity-cli/conversations");
    let path = dir.join(format!("{session}.db"));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let copy = || -> rusqlite::Result<()> {
        let mut db = rusqlite::Connection::open(&path)?;
        // As agy, whose WAL stays beside the database: without one a reader takes the file as unchanging.
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
        db.execute("ATTACH DATABASE ?1 AS src", [file.to_string_lossy()])?;
        let tables: Vec<(String, String)> = db
            .prepare("SELECT name, sql FROM src.sqlite_master WHERE type = 'table'")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        // The write lock first: SQLite waits for it only where no read came before, and a reader rebuilding the WAL index
        // holds it for a moment.
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        for (name, sql) in tables {
            let columns = sql.find('(').map_or("", |at| &sql[at..]);
            tx.execute_batch(&format!("CREATE TABLE IF NOT EXISTS main.\"{name}\" {columns}"))?;
            tx.execute(&format!("INSERT INTO main.\"{name}\" SELECT * FROM src.\"{name}\""), [])?;
        }
        tx.commit()
    };
    copy().map_err(|e| format!("{}: {e}", path.display()))
}
