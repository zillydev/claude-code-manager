//! Content-addressed per-turn archive of local transcript images (`<config>/media/blobs/<sha256>.<ext>` +
//! `<config>/media/index.db`) so referenced screenshots remain viewable after original files are deleted or overwritten.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ccm_domain::SessionId;
use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::transcript::{ImageSource, TurnImage, TurnImageKey};
use claude_code_manager_core::image_file::{MAX_IMAGE_BYTES, read_image_bytes_at};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use super::file;
use super::stash::sha256_hex;

/// Default total on-disk blob budget before LRU eviction runs (512 MiB).
pub const DEFAULT_BUDGET_BYTES: u64 = 512 * 1024 * 1024;

/// Low-water mark after budget eviction (85% of budget) so consecutive writes do not thrash GC.
const GC_TARGET_NUM: u64 = 85;
const GC_TARGET_DEN: u64 = 100;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS blobs (
    blob TEXT PRIMARY KEY,
    media_type TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    created_at_ms INTEGER NOT NULL,
    last_used_at_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS refs (
    session_id TEXT NOT NULL,
    turn_key TEXT NOT NULL,
    block_idx INTEGER NOT NULL,
    path TEXT NOT NULL,
    blob TEXT NOT NULL,
    captured_at_ms INTEGER NOT NULL,
    PRIMARY KEY (session_id, turn_key, block_idx, path)
);
CREATE INDEX IF NOT EXISTS idx_refs_session ON refs(session_id);
CREATE INDEX IF NOT EXISTS idx_refs_blob ON refs(blob);
";

/// Content-addressed blob filename `<64-hex-sha256>.<ext>` for raw image `bytes` and `media_type`.
pub fn media_blob_name(bytes: &[u8], media_type: &str) -> Option<String> {
    let ext = ext_for_media_type(media_type)?;
    Some(format!("{}.{ext}", sha256_hex(bytes)))
}

/// Validates `<64 lowercase hex>.<ext>` with no path separators or traversal.
pub fn valid_media_blob(blob: &str) -> bool {
    let Some((stem, ext)) = blob.split_once('.') else { return false };
    stem.len() == 64
        && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && matches!(ext, "png" | "jpg" | "gif" | "webp" | "bmp" | "svg" | "avif" | "heic")
}

fn ext_for_media_type(media_type: &str) -> Option<&'static str> {
    Some(match media_type {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        "image/svg+xml" => "svg",
        "image/avif" => "avif",
        "image/heic" => "heic",
        _ => return None,
    })
}

fn sql_err(err: rusqlite::Error) -> io::Error {
    io::Error::other(err.to_string())
}

struct Inner {
    dir: PathBuf,
    blobs_dir: PathBuf,
    db_path: PathBuf,
    budget_bytes: u64,
    conn: Mutex<Option<Connection>>,
}

/// Persistent per-turn media snapshot store under `<config>/media/`.
#[derive(Clone)]
pub struct MediaStore {
    inner: Arc<Inner>,
}

impl MediaStore {
    pub fn new(dir: impl Into<PathBuf>) -> MediaStore {
        Self::with_budget(dir, DEFAULT_BUDGET_BYTES)
    }

    pub fn with_budget(dir: impl Into<PathBuf>, budget_bytes: u64) -> MediaStore {
        let dir = dir.into();
        let blobs_dir = dir.join("blobs");
        let db_path = dir.join("index.db");
        MediaStore { inner: Arc::new(Inner { dir, blobs_dir, db_path, budget_bytes, conn: Mutex::new(None) }) }
    }

    pub fn dir(&self) -> &Path {
        &self.inner.dir
    }

    pub fn blobs_dir(&self) -> &Path {
        &self.inner.blobs_dir
    }

    fn with_conn<T>(&self, f: impl FnOnce(&mut Connection) -> io::Result<T>) -> io::Result<T> {
        let mut slot = crate::util::lock(&self.inner.conn);
        if slot.is_none() {
            std::fs::create_dir_all(&self.inner.blobs_dir)?;
            let conn = Connection::open(&self.inner.db_path).map_err(sql_err)?;
            conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA busy_timeout = 5000;").map_err(sql_err)?;
            conn.execute_batch(SCHEMA).map_err(sql_err)?;
            *slot = Some(conn);
        }
        let Some(conn) = slot.as_mut() else {
            return Err(io::Error::other("media index unavailable"));
        };
        f(conn)
    }

    /// Runs `f` as the only writer in any process. Blob files are written and removed only in here, so none goes while
    /// another writer pins it.
    fn write<T>(&self, f: impl FnOnce(&Transaction<'_>) -> io::Result<T>) -> io::Result<T> {
        self.with_conn(|conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(sql_err)?;
            let done = f(&tx)?;
            tx.commit().map_err(sql_err)?;
            Ok(done)
        })
    }

    fn lookup_pin(&self, key: &TurnImageKey) -> io::Result<Option<(String, String)>> {
        if !self.inner.db_path.exists() {
            return Ok(None);
        }
        let block = i64::try_from(key.block).unwrap_or(i64::MAX);
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT r.blob, b.media_type FROM refs r JOIN blobs b ON r.blob = b.blob \
                 WHERE r.session_id = ?1 AND r.turn_key = ?2 AND r.block_idx = ?3 AND r.path = ?4",
                params![key.session.as_str(), &key.turn, block, &key.path],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(sql_err)
        })
    }

    fn store_pin(&self, key: &TurnImageKey, media_type: &str, bytes: &[u8], now_ms: i64) -> io::Result<bool> {
        let Some(blob) = media_blob_name(bytes, media_type) else {
            return Ok(false);
        };
        let blob_path = self.inner.blobs_dir.join(&blob);
        let block = i64::try_from(key.block).unwrap_or(i64::MAX);
        let size = i64::try_from(bytes.len()).unwrap_or(i64::MAX);
        self.write(|tx| {
            // Keep an existing pin whose blob is still on disk immutable across concurrent captures.
            let existing: Option<String> = tx
                .query_row(
                    "SELECT blob FROM refs WHERE session_id = ?1 AND turn_key = ?2 AND block_idx = ?3 AND path = ?4",
                    params![key.session.as_str(), &key.turn, block, &key.path],
                    |row| row.get(0),
                )
                .optional()
                .map_err(sql_err)?;
            if let Some(prev) = existing
                && valid_media_blob(&prev)
                && self.inner.blobs_dir.join(&prev).is_file()
            {
                return Ok(false);
            }
            if !blob_path.exists() {
                file::write_atomic(&blob_path, bytes)?;
            }
            tx.execute(
                "INSERT INTO blobs (blob, media_type, size_bytes, created_at_ms, last_used_at_ms) \
                 VALUES (?1, ?2, ?3, ?4, ?4) \
                 ON CONFLICT(blob) DO UPDATE SET last_used_at_ms = MAX(last_used_at_ms, excluded.last_used_at_ms)",
                params![&blob, media_type, size, now_ms],
            )
            .map_err(sql_err)?;
            tx.execute(
                "INSERT OR REPLACE INTO refs (session_id, turn_key, block_idx, path, blob, captured_at_ms) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![key.session.as_str(), &key.turn, block, &key.path, &blob, now_ms],
            )
            .map_err(sql_err)?;
            unlink_blobs(&self.inner.blobs_dir, &enforce_budget(tx, self.inner.budget_bytes, &blob)?);
            Ok(true)
        })
    }

    /// Captures the live file at `key.path` if `key` is not already pinned to an existing blob.
    pub fn capture_if_unpinned(&self, key: &TurnImageKey, home: Option<&Path>, now_ms: i64) -> io::Result<bool> {
        if let Some((blob, _)) = self.lookup_pin(key)?
            && valid_media_blob(&blob)
            && self.inner.blobs_dir.join(&blob).is_file()
        {
            return Ok(false);
        }
        let Ok((media_type, bytes)) = read_image_bytes_at(&key.path, home, MAX_IMAGE_BYTES) else {
            return Ok(false);
        };
        self.store_pin(key, media_type, &bytes, now_ms)
    }

    /// Reads `key` from its pinned snapshot when present, or captures and returns the live file on disk.
    pub fn read_turn_image(&self, key: &TurnImageKey, home: Option<&Path>, now_ms: i64) -> Result<TurnImage, String> {
        if let Ok(Some((blob, media_type))) = self.lookup_pin(key)
            && valid_media_blob(&blob)
            && let Ok(bytes) = std::fs::read(self.inner.blobs_dir.join(&blob))
            && !bytes.is_empty()
            && bytes.len() as u64 <= MAX_IMAGE_BYTES
        {
            let _ = self.with_conn(|conn| {
                conn.execute("UPDATE blobs SET last_used_at_ms = MAX(last_used_at_ms, ?1) WHERE blob = ?2", params![now_ms, &blob])
                    .map_err(sql_err)?;
                Ok(())
            });
            let source = classify_original(&key.path, home, &bytes);
            return Ok(TurnImage { image: ImageAttachment { media_type, base64: STANDARD.encode(&bytes) }, source });
        }

        let (media_type, bytes) = read_image_bytes_at(&key.path, home, MAX_IMAGE_BYTES)?;
        if let Err(err) = self.store_pin(key, media_type, &bytes, now_ms) {
            eprintln!("ccm-core: archiving transcript image {}: {err}", key.path);
        }
        Ok(TurnImage {
            image: ImageAttachment { media_type: media_type.to_owned(), base64: STANDARD.encode(&bytes) },
            source: ImageSource::Live,
        })
    }

    /// Moves all pins from `from` to `to` when a CLI rekeys a minted session.
    pub fn rekey_session(&self, from: &SessionId, to: &SessionId) -> io::Result<usize> {
        if from == to || !self.inner.db_path.exists() {
            return Ok(0);
        }
        self.write(|tx| {
            let moved = tx
                .execute(
                    "INSERT OR IGNORE INTO refs (session_id, turn_key, block_idx, path, blob, captured_at_ms) \
                     SELECT ?2, turn_key, block_idx, path, blob, captured_at_ms FROM refs WHERE session_id = ?1",
                    params![from.as_str(), to.as_str()],
                )
                .map_err(sql_err)?;
            tx.execute("DELETE FROM refs WHERE session_id = ?1", params![from.as_str()]).map_err(sql_err)?;
            Ok(moved)
        })
    }

    /// Copies pins for `kept_turns` from `from` to `to` (sharing the existing deduplicated blobs).
    pub fn fork_session(&self, from: &SessionId, to: &SessionId, kept_turns: &[String]) -> io::Result<usize> {
        if from == to || kept_turns.is_empty() || !self.inner.db_path.exists() {
            return Ok(0);
        }
        self.write(|tx| {
            let mut copied = 0;
            let mut stmt = tx
                .prepare(
                    "INSERT OR IGNORE INTO refs (session_id, turn_key, block_idx, path, blob, captured_at_ms) \
                     SELECT ?2, turn_key, block_idx, path, blob, captured_at_ms FROM refs \
                     WHERE session_id = ?1 AND turn_key = ?3",
                )
                .map_err(sql_err)?;
            for turn in kept_turns {
                copied += stmt.execute(params![from.as_str(), to.as_str(), turn]).map_err(sql_err)?;
            }
            Ok(copied)
        })
    }

    /// Drops pins for deleted `sessions` and removes any blobs that are no longer referenced.
    pub fn forget_sessions(&self, sessions: &[SessionId]) -> io::Result<usize> {
        if sessions.is_empty() || !self.inner.db_path.exists() {
            return Ok(0);
        }
        self.write(|tx| {
            let mut del = tx.prepare("DELETE FROM refs WHERE session_id = ?1").map_err(sql_err)?;
            for id in sessions {
                del.execute(params![id.as_str()]).map_err(sql_err)?;
            }
            let unreferenced = prune_unreferenced_blobs(tx)?;
            unlink_blobs(&self.inner.blobs_dir, &unreferenced);
            Ok(unreferenced.len())
        })
    }

    /// Removes unreferenced blob rows, stale `.tmp` files and orphan files in `media/blobs/`.
    pub fn sweep_orphans(&self) -> io::Result<usize> {
        if !self.inner.dir.exists() {
            return Ok(0);
        }
        self.write(|tx| {
            let unreferenced = prune_unreferenced_blobs(tx)?;
            unlink_blobs(&self.inner.blobs_dir, &unreferenced);
            let mut removed = unreferenced.len();
            let mut stmt = tx.prepare("SELECT blob FROM blobs").map_err(sql_err)?;
            let rows = stmt.query_map([], |row| row.get(0)).map_err(sql_err)?;
            let live: HashSet<String> = rows.collect::<Result<_, _>>().map_err(sql_err)?;
            let entries = match std::fs::read_dir(&self.inner.blobs_dir) {
                Ok(entries) => entries,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(removed),
                Err(e) => return Err(e),
            };
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(name) = name.to_str() else { continue };
                let stale = name.ends_with(".tmp") || !live.contains(name);
                if stale && entry.file_type().is_ok_and(|t| t.is_file()) && std::fs::remove_file(entry.path()).is_ok() {
                    removed += 1;
                }
            }
            Ok(removed)
        })
    }
}

fn classify_original(path: &str, home: Option<&Path>, pinned: &[u8]) -> ImageSource {
    let p: PathBuf = match path.strip_prefix("~/") {
        Some(rest) => match home {
            Some(h) => h.join(rest),
            None => return ImageSource::Archived,
        },
        None => PathBuf::from(path),
    };
    if !p.is_absolute() {
        return ImageSource::Archived;
    }
    let Ok(meta) = std::fs::metadata(&p) else {
        return ImageSource::Archived;
    };
    if !meta.is_file() {
        return ImageSource::Archived;
    }
    if meta.len() != pinned.len() as u64 {
        return ImageSource::Snapshot;
    }
    match std::fs::read(&p) {
        Ok(disk) if disk == pinned => ImageSource::Live,
        Ok(_) => ImageSource::Snapshot,
        Err(_) => ImageSource::Archived,
    }
}

fn prune_unreferenced_blobs(tx: &Transaction<'_>) -> io::Result<Vec<String>> {
    let mut stmt =
        tx.prepare("SELECT b.blob FROM blobs b WHERE NOT EXISTS (SELECT 1 FROM refs r WHERE r.blob = b.blob)").map_err(sql_err)?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0)).map_err(sql_err)?;
    let orphans: Vec<String> = rows.collect::<Result<Vec<_>, _>>().map_err(sql_err)?;
    drop(stmt);
    if !orphans.is_empty() {
        let mut del = tx.prepare("DELETE FROM blobs WHERE blob = ?1").map_err(sql_err)?;
        for blob in &orphans {
            del.execute(params![blob]).map_err(sql_err)?;
        }
    }
    Ok(orphans)
}

fn enforce_budget(tx: &Transaction<'_>, budget_bytes: u64, protect: &str) -> io::Result<Vec<String>> {
    let total: i64 = tx.query_row("SELECT COALESCE(SUM(size_bytes), 0) FROM blobs", [], |row| row.get(0)).map_err(sql_err)?;
    let total = u64::try_from(total).unwrap_or(0);
    if total <= budget_bytes {
        return Ok(Vec::new());
    }
    let target = budget_bytes.saturating_mul(GC_TARGET_NUM) / GC_TARGET_DEN;
    let mut stmt =
        tx.prepare("SELECT blob, size_bytes FROM blobs ORDER BY last_used_at_ms ASC, created_at_ms ASC, blob ASC").map_err(sql_err)?;
    let rows =
        stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, u64::try_from(row.get::<_, i64>(1)?).unwrap_or(0)))).map_err(sql_err)?;
    let mut freed = 0u64;
    let mut evict = Vec::new();
    for row in rows {
        let (blob, size) = row.map_err(sql_err)?;
        if blob == protect {
            continue;
        }
        evict.push(blob);
        freed = freed.saturating_add(size);
        if total.saturating_sub(freed) <= target {
            break;
        }
    }
    drop(stmt);
    if !evict.is_empty() {
        let mut del_refs = tx.prepare("DELETE FROM refs WHERE blob = ?1").map_err(sql_err)?;
        let mut del_blobs = tx.prepare("DELETE FROM blobs WHERE blob = ?1").map_err(sql_err)?;
        for blob in &evict {
            del_refs.execute(params![blob]).map_err(sql_err)?;
            del_blobs.execute(params![blob]).map_err(sql_err)?;
        }
    }
    Ok(evict)
}

fn unlink_blobs(blobs_dir: &Path, blobs: &[String]) {
    for blob in blobs {
        if valid_media_blob(blob) {
            let _ = file::remove_if_present(&blobs_dir.join(blob));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG_A: &[u8] = b"\x89PNG\r\n\x1a\nversion-one-bytes";
    const PNG_B: &[u8] = b"\x89PNG\r\n\x1a\nversion-two-different-length";
    const PNG_C: &[u8] = b"\x89PNG\r\n\x1a\nversion-three-for-lru";

    fn sid(s: &str) -> SessionId {
        SessionId::new(s).unwrap_or_else(|e| panic!("{e}"))
    }

    fn key(session: &str, turn: &str, block: usize, path: &Path) -> TurnImageKey {
        TurnImageKey { session: sid(session), turn: turn.into(), block, path: path.display().to_string() }
    }

    fn decode(img: &ImageAttachment) -> Vec<u8> {
        STANDARD.decode(&img.base64).unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn pins_versions_per_turn_and_block_and_survives_overwrite_and_deletion() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let store = MediaStore::new(dir.path().join("media"));
        let shot = dir.path().join("shot.png");

        std::fs::write(&shot, PNG_A).unwrap_or_else(|e| panic!("{e}"));
        let k1 = key("s1", "t1", 0, &shot);
        let first = store.read_turn_image(&k1, None, 100).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(decode(&first.image), PNG_A);
        assert_eq!(first.source, ImageSource::Live);

        // Overwrite the same path before a later block in the same merged turn and in a later turn.
        std::fs::write(&shot, PNG_B).unwrap_or_else(|e| panic!("{e}"));
        let k1_blk2 = key("s1", "t1", 2, &shot);
        let k2 = key("s1", "t2", 0, &shot);
        let after_blk = store.read_turn_image(&k1_blk2, None, 200).unwrap_or_else(|e| panic!("{e}"));
        let after_turn = store.read_turn_image(&k2, None, 210).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(decode(&after_blk.image), PNG_B);
        assert_eq!(after_blk.source, ImageSource::Live);
        assert_eq!(decode(&after_turn.image), PNG_B);

        // Earlier block still serves PNG_A and reports Snapshot (file modified on disk).
        let earlier = store.read_turn_image(&k1, None, 300).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(decode(&earlier.image), PNG_A);
        assert_eq!(earlier.source, ImageSource::Snapshot);

        // Delete original file: all blocks still serve their pinned versions and report Archived.
        std::fs::remove_file(&shot).unwrap_or_else(|e| panic!("{e}"));
        let gone1 = store.read_turn_image(&k1, None, 400).unwrap_or_else(|e| panic!("{e}"));
        let gone2 = store.read_turn_image(&k2, None, 410).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(decode(&gone1.image), PNG_A);
        assert_eq!(gone1.source, ImageSource::Archived);
        assert_eq!(decode(&gone2.image), PNG_B);
        assert_eq!(gone2.source, ImageSource::Archived);

        // Deduplicated: PNG_B was referenced by two blocks (k1_blk2 and k2) but stored as one blob.
        let blob_count = std::fs::read_dir(store.blobs_dir()).unwrap_or_else(|e| panic!("{e}")).count();
        assert_eq!(blob_count, 2, "only two distinct blobs on disk");
    }

    #[test]
    fn rekey_fork_delete_and_orphan_sweep_manage_blob_lifetimes() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let store = MediaStore::new(dir.path().join("media"));
        let shot = dir.path().join("shot.png");
        std::fs::write(&shot, PNG_A).unwrap_or_else(|e| panic!("{e}"));

        let minted = key("minted", "t1", 0, &shot);
        assert!(store.capture_if_unpinned(&minted, None, 10).unwrap_or_else(|e| panic!("{e}")));
        assert!(!store.capture_if_unpinned(&minted, None, 20).unwrap_or_else(|e| panic!("{e}")), "already pinned");

        // Rekey moves pins to canonical session id.
        assert_eq!(store.rekey_session(&sid("minted"), &sid("canon")).unwrap_or_else(|e| panic!("{e}")), 1);
        // Fork copies kept turn pins to child session without duplicating blobs.
        assert_eq!(store.fork_session(&sid("canon"), &sid("fork1"), &["t1".into()]).unwrap_or_else(|e| panic!("{e}")), 1);

        std::fs::remove_file(&shot).unwrap_or_else(|e| panic!("{e}"));

        // Deleting parent leaves shared blob intact for fork.
        assert_eq!(store.forget_sessions(&[sid("canon")]).unwrap_or_else(|e| panic!("{e}")), 0);
        let from_fork = store.read_turn_image(&key("fork1", "t1", 0, &shot), None, 30).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(decode(&from_fork.image), PNG_A);
        assert_eq!(from_fork.source, ImageSource::Archived);

        // Stray orphan file + temp file cleaned by sweep_orphans.
        let stray = store.blobs_dir().join(format!("{}.png", "f".repeat(64)));
        let tmp = store.blobs_dir().join("leftover.tmp");
        std::fs::write(&stray, PNG_B).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(&tmp, PNG_B).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(store.sweep_orphans().unwrap_or_else(|e| panic!("{e}")), 2);
        assert!(!stray.exists() && !tmp.exists());

        // Deleting last referencing session removes the blob file.
        assert_eq!(store.forget_sessions(&[sid("fork1")]).unwrap_or_else(|e| panic!("{e}")), 1);
        assert_eq!(std::fs::read_dir(store.blobs_dir()).unwrap_or_else(|e| panic!("{e}")).count(), 0);
    }

    /// A second store on the same folder, with a connection of its own, stands for another process.
    #[test]
    fn an_image_pinned_while_blobs_are_swept_and_dropped_keeps_its_file() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let store = MediaStore::new(dir.path().join("media"));
        let shot = dir.path().join("shot.png");
        let other = MediaStore::new(store.dir());
        for n in 0..200 {
            std::fs::write(&shot, [PNG_A, n.to_string().as_bytes()].concat()).unwrap_or_else(|e| panic!("{e}"));
            let (old, new) = (sid(&format!("old{n}")), key(&format!("new{n}"), "t", 0, &shot));
            store.capture_if_unpinned(&key(old.as_str(), "t", 0, &shot), None, 1).unwrap_or_else(|e| panic!("{e}"));
            // One session's image goes just as another's, with the same bytes, is pinned.
            std::thread::scope(|threads| {
                threads.spawn(|| store.sweep_orphans().unwrap_or_else(|e| panic!("{e}")));
                threads.spawn(|| other.sweep_orphans().unwrap_or_else(|e| panic!("{e}")));
                threads.spawn(|| other.forget_sessions(&[old]).unwrap_or_else(|e| panic!("{e}")));
                threads.spawn(|| store.capture_if_unpinned(&new, None, 2).unwrap_or_else(|e| panic!("{e}")));
            });
            let pin = store.lookup_pin(&new).unwrap_or_else(|e| panic!("{e}"));
            let kept = pin.is_some_and(|(blob, _)| store.blobs_dir().join(blob).is_file());
            assert!(kept, "round {n}: a pinned image lost its file");
        }
    }

    #[test]
    fn disk_budget_evicts_least_recently_used_blobs() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let budget = (PNG_A.len() + PNG_B.len()) as u64;
        let store = MediaStore::with_budget(dir.path().join("media"), budget);
        let a = dir.path().join("a.png");
        let b = dir.path().join("b.png");
        let c = dir.path().join("c.png");
        std::fs::write(&a, PNG_A).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(&b, PNG_B).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(&c, PNG_C).unwrap_or_else(|e| panic!("{e}"));

        store.capture_if_unpinned(&key("s1", "t1", 0, &a), None, 10).unwrap_or_else(|e| panic!("{e}"));
        store.capture_if_unpinned(&key("s1", "t2", 0, &b), None, 20).unwrap_or_else(|e| panic!("{e}"));
        // Touch `a` so `b` becomes least recently used.
        let _ = store.read_turn_image(&key("s1", "t1", 0, &a), None, 30).unwrap_or_else(|e| panic!("{e}"));

        // Adding `c` pushes past budget -> evicts `b` first (oldest last_used_at_ms).
        store.capture_if_unpinned(&key("s1", "t3", 0, &c), None, 40).unwrap_or_else(|e| panic!("{e}"));

        std::fs::remove_file(&a).unwrap_or_else(|e| panic!("{e}"));
        std::fs::remove_file(&b).unwrap_or_else(|e| panic!("{e}"));
        std::fs::remove_file(&c).unwrap_or_else(|e| panic!("{e}"));

        assert!(store.read_turn_image(&key("s1", "t2", 0, &b), None, 50).is_err(), "LRU blob b was evicted");
        assert!(store.read_turn_image(&key("s1", "t3", 0, &c), None, 50).is_ok(), "newest blob c stays");
    }
}
