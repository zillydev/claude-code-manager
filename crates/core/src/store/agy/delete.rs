//! Delete an `agy` session for good. `agy` has no trash to move one to, so its files are removed; the indexes `agy`
//! keeps across sessions are then cleared of it so its own `/resume` picker stops listing it.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use rusqlite::{Connection, OptionalExtension};

use super::proto::{self, Message, Value};
use super::{presence, SessionFiles};
use crate::store::sqlite::sidecar;

/// Delete the session at `db`. The session is gone once this returns `Ok`; the strings are the cross-session
/// indexes that could not be cleared of it, which `agy` rebuilds from `conversations/` on its next start.
pub fn delete(db: &Path) -> Result<Vec<String>> {
    let files = SessionFiles::from_db(db)
        .ok_or_else(|| anyhow!("{} is not an Antigravity CLI session (conversations/<uuid>.db)", db.display()))?;
    // Its files would go out from under the process still writing them.
    if presence::is_locked(&files.presence_lock()) {
        bail!("Cannot delete session {}: it is currently open in an external Antigravity CLI process. Close it first.", files.id);
    }

    // The database first: discovery starts from it, so once it is gone nothing lists the session.
    remove(&files.db).with_context(|| format!("could not delete {}", files.db.display()))?;
    for path in [sidecar(&files.db, "-wal"), sidecar(&files.db, "-shm"), files.db.with_extension("pb"), files.annotation()] {
        remove(&path).with_context(|| format!("could not delete {}", path.display()))?;
    }
    match fs::remove_dir_all(files.brain()) {
        Err(e) if e.kind() != ErrorKind::NotFound => {
            return Err(e).with_context(|| format!("could not delete {}", files.brain().display()));
        }
        _ => {}
    }
    remove(&files.presence_lock()).with_context(|| format!("could not delete {}", files.presence_lock().display()))?;

    let id = files.id.to_string();
    let root = &files.root;
    let mut warnings = Vec::new();
    let mut note = |what: &str, r: Result<()>| {
        if let Err(e) = r {
            warnings.push(format!("{what}: {e:#}"));
        }
    };
    note("conversation_summaries.db", forget_summary(&root.join("conversation_summaries.db"), &id));
    note("jetbox_summaries_proto.pb", forget_in_proto(&root.join("jetbox_summaries_proto.pb"), &id));
    let cache = root.join("cache");
    note("cache/conversation_metadata.json", edit_json(&cache.join("conversation_metadata.json"), |v| {
        v.get_mut("conversations").and_then(|c| c.as_object_mut()).is_some_and(|c| c.remove(&id).is_some())
    }));
    note("cache/last_conversations.json", edit_json(&cache.join("last_conversations.json"), |v| {
        let Some(map) = v.as_object_mut() else { return false };
        let before = map.len();
        map.retain(|_, last| last.as_str() != Some(&id));
        map.len() != before
    }));
    Ok(warnings)
}

fn remove(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

/// Remove the session's rows from `agy`'s summary database, which a running `agy` may be writing: SQLite's own
/// locking keeps the two from tearing it.
fn forget_summary(db: &Path, id: &str) -> Result<()> {
    if !db.is_file() {
        return Ok(());
    }
    let mut conn = Connection::open(db)?;
    conn.busy_timeout(std::time::Duration::from_millis(5000))?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let has = |table: &str| -> Result<bool> {
        Ok(tx
            .query_row("SELECT 1 FROM sqlite_master WHERE name = ?1", [table], |_| Ok(()))
            .optional()?
            .is_some())
    };
    if has("conversation_summaries")? {
        tx.execute("DELETE FROM conversation_summaries WHERE conversation_id = ?1", [id])?;
    }
    if has("conversations_fts")? {
        tx.execute("DELETE FROM conversations_fts WHERE conversation_id = ?1", [id])?;
    }
    if has("conversation_parents")? {
        tx.execute("DELETE FROM conversation_parents WHERE conversation_id = ?1 OR parent_id = ?1", [id])?;
    }
    tx.commit()?;
    Ok(())
}

/// `jetbox_summaries_proto.pb` is a list (field 1) of entries naming their conversation in their own field 1.
fn forget_in_proto(path: &Path, id: &str) -> Result<()> {
    let buf = match fs::read(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        r => r?,
    };
    let m = Message::parse(&buf).ok_or_else(|| anyhow!("does not decode"))?;
    let names = |f: &proto::Field<'_>| match f.value {
        Value::Bytes(b) if f.number == 1 => Message::parse(b).and_then(|e| e.str(1).map(|s| s == id)).unwrap_or(false),
        _ => false,
    };
    if !m.fields.iter().any(names) {
        return Ok(());
    }
    let kept: Vec<_> = m.fields.iter().filter(|f| !names(f)).copied().collect();
    replace(path, &proto::encode(&kept))
}

/// Rewrite a JSON file when `edit` says it changed it.
fn edit_json(path: &Path, edit: impl FnOnce(&mut serde_json::Value) -> bool) -> Result<()> {
    let buf = match fs::read(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        r => r?,
    };
    let mut v: serde_json::Value = serde_json::from_slice(&buf)?;
    if !edit(&mut v) {
        return Ok(());
    }
    replace(path, &serde_json::to_vec_pretty(&v)?)
}

/// Replace `path` whole: readers see the old file or the new one, never a torn one.
fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = sidecar(path, &format!(".ccm-{}.tmp", uuid::Uuid::new_v4()));
    let written = (|| -> Result<()> {
        fs::write(&tmp, bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
        }
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::super::testkit::*;
    use super::*;
    use proto::Field;
    use serde_json::json;
    use uuid::Uuid;

    fn entry(id: Uuid) -> Vec<u8> {
        let id = id.to_string();
        let inner = proto::encode(&[Field { number: 1, value: Value::Bytes(id.as_bytes()) }, Field { number: 2, value: Value::Bytes(b"summary") }]);
        proto::encode(&[Field { number: 1, value: Value::Bytes(&inner) }])
    }

    fn proto_ids(path: &Path) -> Vec<String> {
        let buf = fs::read(path).unwrap();
        Message::parse(&buf).unwrap().messages(1).filter_map(|e| e.str(1).map(str::to_string)).collect()
    }

    /// Two sessions, both listed in every index `agy` keeps across sessions.
    fn two_sessions(root: &Path) -> (SessionFiles, SessionFiles) {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let fa = Fixture::new(root, a, "/work/app").user("one").planner("done", &[]).write();
        let fb = Fixture::new(root, b, "/work/app").user("two").planner("done", &[]).write();
        fs::write(sidecar(&fa.db, "-shm"), "").unwrap();
        fs::create_dir_all(fa.annotation().parent().unwrap()).unwrap();
        fs::write(fa.annotation(), "title:\"a\"").unwrap();
        write_summaries(root, &[SummaryFixture { id: a, ..Default::default() }, SummaryFixture { id: b, ..Default::default() }]);
        let conn = Connection::open(root.join("conversation_summaries.db")).unwrap();
        conn.execute_batch(
            "CREATE VIRTUAL TABLE conversations_fts USING fts5(conversation_id UNINDEXED, user_body);
             CREATE TABLE conversation_parents (conversation_id TEXT PRIMARY KEY, parent_id TEXT NOT NULL) WITHOUT ROWID;",
        )
        .unwrap();
        for id in [a, b] {
            conn.execute("INSERT INTO conversations_fts VALUES (?1, 'body')", [id.to_string()]).unwrap();
        }
        conn.execute("INSERT INTO conversation_parents VALUES (?1, ?2)", [Uuid::new_v4().to_string(), a.to_string()]).unwrap();
        drop(conn);
        let mut pb = entry(a);
        pb.extend(entry(b));
        fs::write(root.join("jetbox_summaries_proto.pb"), pb).unwrap();
        fs::create_dir_all(root.join("cache")).unwrap();
        let meta = json!({ "conversations": { a.to_string(): { "summary": {} }, b.to_string(): { "summary": {} } } });
        fs::write(root.join("cache/conversation_metadata.json"), meta.to_string()).unwrap();
        let last = json!({ "/work/app": a.to_string(), "/work/other": b.to_string() });
        fs::write(root.join("cache/last_conversations.json"), last.to_string()).unwrap();
        fs::write(root.join("history.jsonl"), format!("{{\"conversation\":\"{a}\"}}\n")).unwrap();
        (fa, fb)
    }

    fn count(root: &Path, sql: &str) -> i64 {
        Connection::open(root.join("conversation_summaries.db")).unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn a_deleted_session_leaves_no_file_and_no_index_entry() {
        let root = temp_root("delete");
        let (a, b) = two_sessions(&root);
        let history = fs::read(root.join("history.jsonl")).unwrap();

        assert_eq!(delete(&a.db).unwrap(), Vec::<String>::new());
        for gone in [a.db.clone(), a.wal(), sidecar(&a.db, "-shm"), a.brain(), a.annotation(), a.presence_lock()] {
            assert!(!gone.exists(), "{} is left", gone.display());
        }
        assert!(b.db.is_file() && b.brain().is_dir() && b.presence_lock().is_file(), "the other session is untouched");

        let (ia, ib) = (a.id.to_string(), b.id.to_string());
        assert_eq!(count(&root, &format!("SELECT COUNT(*) FROM conversation_summaries WHERE conversation_id = '{ia}'")), 0);
        assert_eq!(count(&root, &format!("SELECT COUNT(*) FROM conversation_summaries WHERE conversation_id = '{ib}'")), 1);
        assert_eq!(count(&root, "SELECT COUNT(*) FROM conversations_fts"), 1);
        assert_eq!(count(&root, "SELECT COUNT(*) FROM conversation_parents"), 0, "its subagents' links go with it");
        assert_eq!(proto_ids(&root.join("jetbox_summaries_proto.pb")), vec![ib.clone()]);
        let meta: serde_json::Value = serde_json::from_slice(&fs::read(root.join("cache/conversation_metadata.json")).unwrap()).unwrap();
        assert_eq!(meta["conversations"].as_object().unwrap().keys().collect::<Vec<_>>(), vec![&ib]);
        let last: serde_json::Value = serde_json::from_slice(&fs::read(root.join("cache/last_conversations.json")).unwrap()).unwrap();
        assert_eq!(last, json!({ "/work/other": ib }));
        assert_eq!(fs::read(root.join("history.jsonl")).unwrap(), history, "history.jsonl is never edited");

        let found = super::super::discover::discover(&root).unwrap();
        assert_eq!(found.sessions.iter().map(|s| s.id.clone()).collect::<Vec<_>>(), vec![b.id.to_string()]);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn an_index_that_cannot_be_cleared_is_reported_not_fatal() {
        let root = temp_root("delete-index");
        let (a, _) = two_sessions(&root);
        fs::write(root.join("cache/conversation_metadata.json"), "{ not json").unwrap();
        let warnings = delete(&a.db).unwrap();
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].starts_with("cache/conversation_metadata.json"));
        assert!(!a.db.exists());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_session_without_indexes_or_brain_is_deleted() {
        let root = temp_root("delete-bare");
        let a = Fixture::new(&root, Uuid::new_v4(), "/work/app").write();
        assert_eq!(delete(&a.db).unwrap(), Vec::<String>::new());
        assert!(!a.db.exists());
        assert!(delete(Path::new("/tmp/elsewhere/x.db")).is_err(), "only a session's own database");
        fs::remove_dir_all(&root).ok();
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn an_open_session_is_not_deleted() {
        use std::os::unix::io::AsRawFd;
        let root = temp_root("delete-open");
        let (a, _) = two_sessions(&root);
        let holder = fs::File::open(a.presence_lock()).unwrap();
        // SAFETY: the descriptor is open for the call.
        assert_eq!(unsafe { libc::flock(holder.as_raw_fd(), libc::LOCK_EX) }, 0);
        let err = delete(&a.db).unwrap_err();
        assert!(err.to_string().contains("Cannot delete session"), "{err}");
        assert!(a.db.is_file() && a.brain().is_dir());
        assert_eq!(proto_ids(&root.join("jetbox_summaries_proto.pb")).len(), 2);
        drop(holder);
        fs::remove_dir_all(&root).ok();
    }
}
