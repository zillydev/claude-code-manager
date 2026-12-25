//! What every store file shares: a process-wide lock per path, reads that tell a missing file from a malformed one,
//! atomic writes through a per-process temp file, setting a malformed file aside, and sweeping temps a crash left.

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::util::lock;

/// One lock per file path for the whole process, holding that file's revision: two stores opened on one path (two
/// windows' handles) serialize their read-modify-writes and share one rev.
static LOCKS: Mutex<BTreeMap<PathBuf, Arc<Mutex<u64>>>> = Mutex::new(BTreeMap::new());

pub(super) fn lock_for(path: &Path) -> Arc<Mutex<u64>> {
    let mut locks = lock(&LOCKS);
    Arc::clone(locks.entry(path.to_path_buf()).or_default())
}

pub(super) fn hold(rev: &Mutex<u64>) -> MutexGuard<'_, u64> {
    lock(rev)
}

/// An advisory `flock` on `<file>.lock`, released when dropped: the installed app and a dev build share the config dir,
/// so a read-modify-write that the process-wide lock serializes must also exclude the other process. Taken after
/// `hold`; a lock file that cannot be opened leaves only the process-wide lock.
pub(super) struct AcrossProcesses(Option<std::fs::File>);

pub(super) fn hold_across(path: &Path) -> AcrossProcesses {
    use std::os::fd::AsRawFd;
    if let Some(dir) = path.parent() {
        private_dir(dir).ok();
    }
    let opened = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(sibling(path, "lock"));
    let Ok(file) = opened else { return AcrossProcesses(None) };
    loop {
        // SAFETY: flock(2) on a descriptor this function owns for the call.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0 {
            return AcrossProcesses(Some(file));
        }
        if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return AcrossProcesses(None);
        }
    }
}

impl Drop for AcrossProcesses {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        if let Some(file) = &self.0 {
            // SAFETY: flock(2) on the descriptor this guard owns; closing it would release the lock as well.
            unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) };
        }
    }
}

/// What a store file holds. Partial JSON fills field defaults, so only a syntax or type error is `Malformed`.
pub(super) enum OnDisk<T> {
    Doc(T),
    Missing,
    Malformed,
}

/// The file's document; an error only for a read that failed other than NotFound, which no caller ever writes over.
pub(super) fn read_doc<T: DeserializeOwned>(path: &Path) -> io::Result<OnDisk<T>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).map_or(OnDisk::Malformed, OnDisk::Doc)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(OnDisk::Missing),
        Err(e) => Err(e),
    }
}

/// Writes `doc` as pretty JSON beside `path` and renames it over, so a reader sees the old file or the new one.
pub(crate) fn write_json(path: &Path, doc: &impl Serialize) -> io::Result<()> {
    let json = serde_json::to_string_pretty(doc).map_err(|e| io::Error::other(e.to_string()))?;
    write_atomic(path, json.as_bytes())
}

/// The temp name is this process's own: the installed app and a dev build share the config dir, and a shared name lets
/// one truncate the other's half-written file just before it is renamed into place.
pub(super) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        private_dir(dir)?;
    }
    write_via(&tmp_path(path, std::process::id()), path, bytes)
}

/// Makes `dir` if it is missing, and closes it to other accounts: it holds drafts, prompts and replies, and macOS puts
/// every account in the group that may enter a home folder.
pub fn private_dir(dir: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let meta = std::fs::metadata(dir)?;
    let mode = meta.permissions().mode();
    // SAFETY: geteuid(2) takes nothing and cannot fail.
    let own = meta.uid() == unsafe { libc::geteuid() };
    // A shared folder the user chose, such as one under /Users/Shared, is not theirs to close.
    if own && mode & 0o077 != 0 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode & 0o700))?;
    }
    Ok(())
}

/// Writes `bytes` to `tmp`, readable by this account alone, syncs them and renames `tmp` over `path`.
pub fn write_via(tmp: &Path, path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(tmp)?;
    file.write_all(bytes)?;
    file.sync_data()?;
    drop(file);
    std::fs::rename(tmp, path)
}

/// `<file>.<pid>.tmp` beside `path`.
pub fn tmp_path(path: &Path, pid: u32) -> PathBuf {
    sibling(path, &format!("{pid}.tmp"))
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    path.with_file_name(format!("{name}.{suffix}"))
}

/// Removes `path`; one already gone is no error.
pub(super) fn remove_if_present(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Copies a file that does not parse to `<file>.<epochsecs>.broken`, so what the user had survives the write that
/// replaces it.
pub(super) fn set_aside(path: &Path) -> io::Result<PathBuf> {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let aside = sibling(path, &format!("{secs}.broken"));
    std::fs::copy(path, &aside)?;
    Ok(aside)
}

/// Removes `<file>.*.tmp` files at least `older_than` old: a younger one may be another process's write in flight.
pub(super) fn sweep_stale_tmps(path: &Path, older_than: Duration) {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else { return };
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let prefix = format!("{name}.");
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(n) = file_name.to_str() else { continue };
        let age = entry.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok());
        if n.starts_with(&prefix) && n.ends_with(".tmp") && age.is_some_and(|age| age >= older_than) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}
