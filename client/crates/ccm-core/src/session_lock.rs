//! One live CLI per session across processes. The app's hosts and the `ccm session` daemon each take
//! `<dir>/<session>.lock` with flock(2) before they start a CLI on a session, and let go once it has exited.
//!
//! The kernel drops a flock with the last descriptor of its holder, so a lock whose process died (a crash, SIGKILL) is
//! free at once and a leftover file is simply re-taken: no pid is trusted to decide anything. The file's text
//! (`<pid> <owner>`) only names the holder in a refusal. A holder unlinks its file before it lets go, and a taker checks
//! that the file it locked is still the one at the path, so two takers never hold two inodes of one name. Only deleting
//! the folder under a holder breaks that, and such a holder leaves the file at the path to whoever took it since.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Where a process takes its session locks, and how a refusal elsewhere names it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LockDir {
    pub dir: PathBuf,
    /// `Claude Code Manager`, `the ccm session daemon`: what another process's refusal calls this one.
    pub owner: String,
}

/// A held lock; dropping it removes the file, while that is still the one it holds, and lets go.
#[derive(Debug)]
pub struct SessionLock {
    /// Held open for the flock on it: closing it lets go.
    held: File,
    path: PathBuf,
}

/// Who holds a lock, as its file says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holder {
    pub pid: i32,
    pub owner: String,
}

#[derive(Debug)]
pub enum LockError {
    /// Another live process holds it; `holder` is what its file says, when it could be read.
    Held {
        session: String,
        holder: Option<Holder>,
    },
    Io(io::Error),
}

impl std::fmt::Display for LockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LockError::Held { session, holder: Some(h) } => {
                write!(f, "session {session} is already live in {} (pid {}); close it there first", h.owner, h.pid)
            }
            LockError::Held { session, holder: None } => {
                write!(f, "session {session} is already live in another process; close it there first")
            }
            LockError::Io(err) => write!(f, "could not take the session's lock: {err}"),
        }
    }
}

impl std::error::Error for LockError {}

/// How many times a take retries after finding its file unlinked under it by a holder that was letting go.
const RETAKES: usize = 8;

impl LockDir {
    /// `session`'s lock file.
    pub fn path(&self, session: &str) -> PathBuf {
        self.dir.join(format!("{session}.lock"))
    }

    /// Takes `session`'s lock without waiting.
    pub fn acquire(&self, session: &str) -> Result<SessionLock, LockError> {
        std::fs::create_dir_all(&self.dir).map_err(LockError::Io)?;
        let path = self.path(session);
        for _ in 0..RETAKES {
            let mut file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path).map_err(LockError::Io)?;
            if !try_flock(&file, libc::LOCK_EX).map_err(LockError::Io)? {
                return Err(LockError::Held { session: session.to_owned(), holder: read_holder(&mut file) });
            }
            let mut lock = SessionLock { held: file, path: path.clone() };
            // A holder that let go unlinked this inode after it was opened: take the file now at the path instead.
            if !lock.current() {
                continue;
            }
            lock.held.set_len(0).map_err(LockError::Io)?;
            writeln!(lock.held, "{} {}", std::process::id(), self.owner).map_err(LockError::Io)?;
            return Ok(lock);
        }
        Err(LockError::Io(io::Error::other(format!("{} kept changing while it was taken", path.display()))))
    }

    /// Who holds `session`'s lock now, if anyone. The probe is shared, so it never refuses a taker of its own.
    pub fn holder(&self, session: &str) -> Option<Holder> {
        let mut file = File::open(self.path(session)).ok()?;
        if try_flock(&file, libc::LOCK_SH).ok()? {
            return None;
        }
        read_holder(&mut file)
    }
}

impl SessionLock {
    /// The session was renamed `to` (its CLI minted its own id): takes `to`'s lock, then lets go of this one. Keeps this
    /// one when `to`'s cannot be taken.
    pub fn rekey(self, dir: &LockDir, to: &str) -> Result<SessionLock, (SessionLock, LockError)> {
        match dir.acquire(to) {
            Ok(moved) => Ok(moved),
            Err(err) => Err((self, err)),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether the file at the path is still the one held: another there is a later holder's.
    pub fn current(&self) -> bool {
        let at = std::fs::metadata(&self.path).ok().zip(self.held.metadata().ok());
        at.is_some_and(|(at, held)| (at.dev(), at.ino()) == (held.dev(), held.ino()))
    }
}

impl Drop for SessionLock {
    fn drop(&mut self) {
        // Unlinked before the descriptor closes, so no later taker locks this inode once it is free.
        if self.current() {
            std::fs::remove_file(&self.path).ok();
        }
    }
}

/// A flock of `kind` (`LOCK_EX`, `LOCK_SH`) without waiting: whether it was taken.
fn try_flock(file: &File, kind: libc::c_int) -> io::Result<bool> {
    // SAFETY: flock(2) on a descriptor this File owns for the call; it touches no memory of ours.
    let rc = unsafe { libc::flock(file.as_raw_fd(), kind | libc::LOCK_NB) };
    if rc == 0 {
        return Ok(true);
    }
    let err = io::Error::last_os_error();
    if err.raw_os_error() == Some(libc::EWOULDBLOCK) { Ok(false) } else { Err(err) }
}

fn read_holder(file: &mut File) -> Option<Holder> {
    let mut text = String::new();
    file.rewind().ok()?;
    file.read_to_string(&mut text).ok()?;
    let (pid, owner) = text.trim().split_once(' ')?;
    Some(Holder { pid: pid.parse().ok()?, owner: owner.to_owned() })
}
