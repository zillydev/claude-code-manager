//! Claude-manager-local session organization: global colored tags, per-session
//! alias/tags/note. Stored as JSON at `<config-dir>/session-meta.json` —
//! NEVER inside claude's session `.jsonl` (a live `claude` writes those files,
//! and the old in-file `custom-title` rename desynced for exactly that reason).

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};

mod merge;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionMeta {
    #[serde(default = "default_version")]
    pub version: u32,
    /// Global tag registry: `name` is the identity, `color` a hex like "#539bf5".
    #[serde(default)]
    pub tags: Vec<Tag>,
    /// Per-session metadata keyed by session id. BTreeMap for stable file diffs.
    #[serde(default)]
    pub sessions: BTreeMap<String, SessionEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tag {
    pub name: String,
    pub color: String,
    /// Retired from every chooser (filter menu, editor suggestions, find
    /// autocomplete) but still applied wherever it was; unarchive in Manage
    /// tags. MUST mirror the frontend Tag — a field missing here is silently
    /// dropped by serde on save (how bookmarks were lost once).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Bookmarked message uuids (the turn's head uuid), insertion order.
    /// MUST mirror the frontend's SessionEntry: this struct is what
    /// set_session_meta deserializes into, so any frontend field missing here
    /// is silently dropped by serde — the write "succeeds", the broadcast
    /// echoes the stripped meta back, and the UI watches its change revert.
    /// That is exactly how bookmarks were lost for a week.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bookmarks: Vec<String>,
}

fn default_version() -> u32 {
    1
}

impl Default for SessionMeta {
    fn default() -> Self {
        SessionMeta { version: default_version(), tags: Vec::new(), sessions: BTreeMap::new() }
    }
}

pub fn meta_path() -> PathBuf {
    crate::config::config_dir().join("session-meta.json")
}

/// What the store file holds. Partial JSON merges over field defaults.
enum OnDisk {
    Doc(SessionMeta),
    Missing,
    /// Torn by an older build's shared temp file, or hand-edited into a syntax error.
    Malformed,
}

fn read_at(path: &Path) -> std::io::Result<OnDisk> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).map_or(OnDisk::Malformed, OnDisk::Doc)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(OnDisk::Missing),
        Err(e) => Err(e),
    }
}

/// The store, or defaults when it is missing, unreadable or malformed. A malformed file is left intact so the user
/// can fix it, until a window saves over it (`update_at`).
fn load_from(path: &Path) -> SessionMeta {
    match read_at(path) {
        Ok(OnDisk::Doc(meta)) => meta,
        _ => SessionMeta::default(),
    }
}

/// The store as this process last read or wrote it, with its revision: every write raises it, so a window hearing
/// saves and their replies out of order keeps the newest.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Stored {
    pub rev: u64,
    pub meta: SessionMeta,
}

/// The revision, held as the lock that serializes every read-modify-write of the store within this process.
static STORE: Mutex<u64> = Mutex::new(0);

fn lock() -> MutexGuard<'static, u64> {
    STORE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Writes what a window changed onto the stored document (see `merge`) and returns what is stored.
pub fn save_change(base: &SessionMeta, next: SessionMeta) -> std::io::Result<Stored> {
    save_change_at(&meta_path(), base, next)
}

fn save_change_at(path: &Path, base: &SessionMeta, next: SessionMeta) -> std::io::Result<Stored> {
    update_at(path, Some(base), |current| merge::merged(current.clone(), base, next))
}

/// Reads, changes and writes the store under the lock, so no other change lands between the read and the write. A
/// file that does not parse is copied aside and replaced by `change` of `unparsed`, the window's whole copy, so the
/// save heals it without dropping what the window holds; with no `unparsed`, nothing is written over it. A file that
/// can't be read is never written over.
fn update_at(
    path: &Path,
    unparsed: Option<&SessionMeta>,
    change: impl FnOnce(&SessionMeta) -> SessionMeta,
) -> std::io::Result<Stored> {
    let mut rev = lock();
    let (current, healing) = match read_at(path)? {
        OnDisk::Doc(meta) => (meta, false),
        OnDisk::Missing => (SessionMeta::default(), false),
        OnDisk::Malformed => {
            let Some(copy) = unparsed else {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("{} does not parse", path.display())));
            };
            let aside = set_aside(path)?;
            eprintln!("session meta: {} did not parse; kept it as {}", path.display(), aside.display());
            (copy.clone(), true)
        }
    };
    let meta = change(&current);
    if meta != current || healing {
        write_atomic(path, &meta)?;
        *rev += 1;
    }
    Ok(Stored { rev: *rev, meta })
}

/// Copies a file that does not parse beside it, so what the user had in it survives the save that replaces it.
fn set_aside(path: &Path) -> std::io::Result<PathBuf> {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let aside = path.with_extension(format!("json.{secs}.broken"));
    std::fs::copy(path, &aside)?;
    Ok(aside)
}

/// Writes a whole document beside `path` and renames it over, so a reader sees the old file or the new one. The temp
/// name is this process's own: the installed app and a dev build share the config dir, and a shared name let one
/// truncate the other's half-written file just before it was renamed into place.
fn write_atomic(path: &Path, meta: &SessionMeta) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_string_pretty(meta).map_err(|e| std::io::Error::other(e.to_string()))?;
    write_via(&tmp_path(path, std::process::id()), path, json.as_bytes())
}

fn write_via(tmp: &Path, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::File::create(tmp)?;
    file.write_all(bytes)?;
    file.sync_data()?;
    drop(file);
    std::fs::rename(tmp, path)
}

fn tmp_path(path: &Path, pid: u32) -> PathBuf {
    path.with_extension(format!("json.{pid}.tmp"))
}

/// Removes temp files a crashed save left behind. Only old ones: a younger one may be another process's save in flight.
fn sweep_stale_tmps(path: &Path, older_than: Duration) {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else { return };
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let prefix = format!("{name}.");
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(n) = file_name.to_str() else { continue };
        let stale = entry.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok());
        if n.starts_with(&prefix) && n.ends_with(".tmp") && stale.is_some_and(|age| age >= older_than) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Load the store. A genuinely absent file is created with defaults.
pub fn load() -> Stored {
    load_or_create(&meta_path())
}

fn load_or_create(path: &Path) -> Stored {
    let rev = lock();
    let meta = if path.exists() {
        load_from(path)
    } else {
        let meta = SessionMeta::default();
        let _ = write_atomic(path, &meta);
        meta
    };
    Stored { rev: *rev, meta }
}

/// Remove `pending:*` entries: tags given to `+ New` agy tabs that closed before they bound. Run once at
/// startup, never in `load`, which every new window calls while another's pending tab is still live.
pub fn drop_pending() {
    drop_pending_at(&meta_path());
}

fn drop_pending_at(path: &Path) {
    sweep_stale_tmps(path, Duration::from_secs(60));
    let _ = update_at(path, None, |meta| without_pending(meta.clone()));
}

fn without_pending(mut meta: SessionMeta) -> SessionMeta {
    meta.sessions.retain(|id, _| !id.starts_with("pending:"));
    meta
}

#[cfg(test)]
mod tests;
