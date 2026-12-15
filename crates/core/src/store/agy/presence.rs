//! Whether an `agy` process has a session open, read from the advisory lock it holds on
//! `presence/<uuid>.lock`.

use std::path::Path;

/// Whether another open file holds a lock on `path`, asked with `F_GETLK`: it reports a lock without taking one.
/// `agy` locks with `flock`, which the query sees only where both kinds share one list, as on macOS.
#[cfg(all(unix, not(target_os = "linux")))]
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

/// Whether a `flock` is held on `path`: Linux keeps `flock` and `fcntl` locks apart, so `F_GETLK` never sees `agy`'s.
#[cfg(target_os = "linux")]
pub fn is_locked(path: &Path) -> bool {
    locked_per_proc(path, Path::new("/proc"))
}

/// Lock-free from `<proc>/locks` where it names every holder, else by a probe: the kernel leaves out holders outside
/// the reader's PID namespace, as a host `agy` is to a container sharing its store.
#[cfg(any(target_os = "linux", all(test, unix)))]
fn locked_per_proc(path: &Path, proc: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;

    let Ok(meta) = std::fs::metadata(path) else { return flock_conflicts(path) };
    let init_ns = || std::fs::read_link(proc.join("self/ns/pid")).is_ok_and(|ns| is_init_pid_ns(&ns));
    match std::fs::read_to_string(proc.join("locks")) {
        Ok(locks) if flock_on_inode(&locks, meta.ino()) => true,
        // Container runtimes may mask the list with `/dev/null`, so an empty one names no holder for certain.
        Ok(locks) if !locks.is_empty() && init_ns() => false,
        _ => flock_conflicts(path),
    }
}

/// `PROC_PID_INIT_INO`, the fixed inode of the initial PID namespace, which alone sees every lock's holder.
#[cfg(any(target_os = "linux", test))]
fn is_init_pid_ns(link: &Path) -> bool {
    link == Path::new("pid:[4026531836]")
}

/// Whether a shared `flock` on `path` would block. It takes and drops one, which a concurrent `agy` start could
/// meet, so it runs only where `/proc/locks` cannot answer. Anything but a free lock or a missing file reads as held.
#[cfg(any(target_os = "linux", all(test, unix)))]
fn flock_conflicts(path: &Path) -> bool {
    use std::os::unix::io::AsRawFd;

    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) => return e.kind() != std::io::ErrorKind::NotFound,
    };
    // SAFETY: the descriptor is open for the call; closing it below releases a lock the call took.
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) };
    rc != 0
}

/// Whether a `/proc/locks` line (`1: FLOCK  ADVISORY  WRITE <pid> <maj>:<min>:<inode> 0 EOF`) is `agy`'s `flock`
/// on `ino`, never a probe's `READ` one. The inode alone: btrfs's `stat` and the list name different devices.
#[cfg(any(target_os = "linux", test))]
fn flock_on_inode(locks: &str, ino: u64) -> bool {
    locks.lines().any(|line| match line.split_whitespace().collect::<Vec<_>>().as_slice() {
        [_, "FLOCK", _, "WRITE", _, dev_ino, ..] => {
            dev_ino.rsplit(':').next().and_then(|i| i.parse().ok()) == Some(ino)
        }
        _ => false,
    })
}

#[cfg(not(unix))]
pub fn is_locked(_path: &Path) -> bool {
    false
}

#[cfg(test)]
mod proc_locks_tests {
    use super::flock_on_inode;

    #[test]
    fn only_a_held_flock_on_the_inode_counts() {
        let locks = "1: POSIX  ADVISORY  WRITE 40 fd:01:777 0 EOF\n2: FLOCK  ADVISORY  WRITE 41 fd:01:555 0 EOF\n2: -> FLOCK  ADVISORY  WRITE 42 fd:01:999 0 EOF\n";
        assert!(flock_on_inode(locks, 555));
        assert!(!flock_on_inode(locks, 777), "an fcntl lock is not agy's");
        assert!(!flock_on_inode(locks, 999), "a waiter holds nothing");
        assert!(!flock_on_inode(locks, 55), "the whole inode, not a suffix");
        assert!(!flock_on_inode("3: FLOCK  ADVISORY  READ 43 fd:01:555 0 EOF\n", 555), "a shared probe is not agy");
    }

    #[test]
    fn a_holder_outside_the_pid_namespace_still_holds_the_inode() {
        let locks = "1: FLOCK  ADVISORY  WRITE 0 00:2f:555 0 EOF\n2: FLOCK  ADVISORY  WRITE -1 00:2f:556 0 EOF\n";
        assert!(flock_on_inode(locks, 555), "pid 0: the holder is not visible here");
        assert!(flock_on_inode(locks, 556), "a negative pid: a remote holder");
    }

    #[test]
    fn the_inode_decides_whatever_the_device() {
        let locks = "1: FLOCK  ADVISORY  WRITE 40 00:2f:555 0 EOF\n";
        assert!(flock_on_inode(locks, 555), "btrfs: the list's device is not the one `stat` gives");
        assert!(!flock_on_inode(locks, 556));
        assert!(!flock_on_inode("", 555));
    }

    #[test]
    fn only_the_initial_pid_namespace_sees_every_holder() {
        use std::path::Path;
        assert!(super::is_init_pid_ns(Path::new("pid:[4026531836]")));
        assert!(!super::is_init_pid_ns(Path::new("pid:[4026532201]")));
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests {
    use super::*;
    use std::os::unix::io::AsRawFd;
    use std::path::PathBuf;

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

    /// A scratch dir holding a lock file and a stand-in `/proc` with the given `locks` and PID namespace.
    fn scratch(locks: Option<&str>, pid_ns: &str) -> std::io::Result<(PathBuf, PathBuf, PathBuf)> {
        let dir = std::env::temp_dir().join(format!("ccm-presence-proc-{}", uuid::Uuid::new_v4()));
        let proc = dir.join("proc");
        std::fs::create_dir_all(proc.join("self/ns"))?;
        std::os::unix::fs::symlink(pid_ns, proc.join("self/ns/pid"))?;
        if let Some(locks) = locks {
            std::fs::write(proc.join("locks"), locks)?;
        }
        let lock = dir.join("session.lock");
        std::fs::write(&lock, "")?;
        Ok((dir, proc, lock))
    }

    const INIT_NS: &str = "pid:[4026531836]";
    const CHILD_NS: &str = "pid:[4026532201]";

    #[test]
    fn an_unreadable_lock_list_asks_the_lock_itself() {
        let (dir, proc, lock) = scratch(None, INIT_NS).unwrap();
        assert!(!locked_per_proc(&lock, &proc), "a free lock stays free");
        let holder = std::fs::File::open(&lock).unwrap();
        flock(&holder, libc::LOCK_EX);
        assert!(locked_per_proc(&lock, &proc), "never free while held");
        drop(holder);
        assert!(!locked_per_proc(&dir.join("gone.lock"), &proc), "a missing lock file is not held");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_holder_the_list_leaves_out_in_a_child_pid_namespace_reads_as_held() {
        let (dir, proc, lock) = scratch(Some("1: FLOCK  ADVISORY  WRITE 40 00:2f:1 0 EOF\n"), CHILD_NS).unwrap();
        assert!(!locked_per_proc(&lock, &proc));
        let holder = std::fs::File::open(&lock).unwrap();
        flock(&holder, libc::LOCK_EX);
        assert!(locked_per_proc(&lock, &proc), "the kernel hides a holder outside this namespace");
        drop(holder);
        assert!(!locked_per_proc(&lock, &proc), "the probe released what it took");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_list_answers_alone_in_the_initial_pid_namespace() {
        use std::os::unix::fs::MetadataExt;

        let (dir, proc, lock) = scratch(Some("1: FLOCK  ADVISORY  WRITE 40 00:2f:1 0 EOF\n"), INIT_NS).unwrap();
        let holder = std::fs::File::open(&lock).unwrap();
        flock(&holder, libc::LOCK_EX);
        assert!(!locked_per_proc(&lock, &proc), "a complete list is trusted, with no probe");
        drop(holder);
        let ino = std::fs::metadata(&lock).unwrap().ino();
        std::fs::write(proc.join("locks"), format!("1: FLOCK  ADVISORY  WRITE 0 00:2f:{ino} 0 EOF\n")).unwrap();
        assert!(locked_per_proc(&lock, &proc), "a listed inode is held whatever its pid");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_empty_lock_list_asks_the_lock_itself() {
        let (dir, proc, lock) = scratch(Some(""), INIT_NS).unwrap();
        assert!(!locked_per_proc(&lock, &proc));
        let holder = std::fs::File::open(&lock).unwrap();
        flock(&holder, libc::LOCK_EX);
        assert!(locked_per_proc(&lock, &proc), "a list masked with /dev/null reads empty");
        drop(holder);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_unstatable_lock_file_reads_as_held() {
        let (dir, proc, lock) = scratch(None, INIT_NS).unwrap();
        let under_a_file = lock.join("session.lock");
        assert!(locked_per_proc(&under_a_file, &proc), "an error, even ENOTDIR as root, is never free");
        std::fs::remove_dir_all(&dir).ok();
    }
}
