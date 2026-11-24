//! Whether an `agy` process has a session open, read from the advisory lock it holds on
//! `presence/<uuid>.lock`.

use std::path::Path;

/// Whether another open file holds a lock on `path`, asked with `F_GETLK`: it reports a lock without taking one.
/// `agy` locks with `flock`, which the query sees only where both kinds share one list, as on macOS.
#[cfg(unix)]
pub fn is_locked(path: &Path) -> bool {
    use std::os::unix::io::AsRawFd;

    let Ok(file) = std::fs::File::open(path) else { return false };
    // SAFETY: `flock` is plain data, and all-zero is a valid value of it.
    let mut lock: libc::flock = unsafe { std::mem::zeroed() };
    lock.l_type = libc::F_WRLCK as libc::c_short;
    lock.l_whence = libc::SEEK_SET as libc::c_short;
    // SAFETY: the descriptor is open for the call, and `lock` outlives it.
    let rc = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLK, &mut lock) };
    rc == 0 && lock.l_type != libc::F_UNLCK as libc::c_short
}

#[cfg(not(unix))]
pub fn is_locked(_path: &Path) -> bool {
    false
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::os::unix::io::AsRawFd;

    fn flock(file: &std::fs::File, op: libc::c_int) {
        // SAFETY: the descriptor is open for the call.
        assert_eq!(unsafe { libc::flock(file.as_raw_fd(), op) }, 0);
    }

    #[test]
    fn a_held_flock_reads_as_locked_and_probing_takes_none() {
        let path = std::env::temp_dir().join(format!("ccm-presence-{}-{}.lock", std::process::id(), uuid::Uuid::new_v4()));
        std::fs::write(&path, "").unwrap();
        assert!(!is_locked(&path));

        let holder = std::fs::File::open(&path).unwrap();
        flock(&holder, libc::LOCK_EX);
        assert!(is_locked(&path));
        assert!(is_locked(&path), "asking twice changes nothing");

        flock(&holder, libc::LOCK_UN);
        assert!(!is_locked(&path));

        // The probes left nothing behind: an exclusive lock is still free to take.
        let again = std::fs::File::open(&path).unwrap();
        flock(&again, libc::LOCK_EX | libc::LOCK_NB);
        drop(again);
        assert!(!is_locked(&path), "closing the holder releases it");
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn a_missing_lock_file_is_not_locked() {
        assert!(!is_locked(Path::new("/no/such/dir/presence.lock")));
    }
}
