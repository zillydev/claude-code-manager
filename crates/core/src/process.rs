//! What the system says of processes: whether one runs, when and by whom it was started and with which arguments, and
//! which have a file open.

use std::io;
use std::path::Path;
use std::str::FromStr;
#[cfg(not(target_os = "macos"))]
use std::time::{Duration, UNIX_EPOCH};

/// Whether process `pid` exists (one owned by another user included).
pub fn process_alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process exists and may be signalled.
    let rc = unsafe { libc::kill(pid, 0) };
    rc == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// When process `pid` started, in microseconds since the epoch, so a pid reused by a later process reads as another
/// process; `None` where the system will not say.
#[cfg(target_os = "macos")]
pub fn process_started(pid: i32) -> Option<u64> {
    let info = bsd_info(pid)?;
    Some(info.pbi_start_tvsec.saturating_mul(1_000_000).saturating_add(info.pbi_start_tvusec))
}

/// When process `pid` started, in clock ticks since boot (`/proc/<pid>/stat`'s 22nd field).
#[cfg(not(target_os = "macos"))]
pub fn process_started(pid: i32) -> Option<u64> {
    proc_stat_field(&proc_dir(pid), 22)
}

/// When process `pid` started, in epoch milliseconds, to compare with a file's time.
#[cfg(target_os = "macos")]
pub fn started_ms(pid: i32) -> Option<i64> {
    i64::try_from(process_started(pid)? / 1000).ok()
}

/// When process `pid` started, in epoch milliseconds, to compare with a file's time; early by up to a clock tick.
#[cfg(not(target_os = "macos"))]
pub fn started_ms(pid: i32) -> Option<i64> {
    let ticks = process_started(pid)?;
    // SAFETY: sysconf(3) takes a number and reads no memory of ours.
    let hz = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).ok()?;
    // SAFETY: an all-zero timespec is a valid out-parameter for clock_gettime(2).
    let mut up: libc::timespec = unsafe { std::mem::zeroed() };
    // SAFETY: clock_gettime(2) writes only into `up`, which lives for the call.
    if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut up) } != 0 {
        return None;
    }
    let up = Duration::new(u64::try_from(up.tv_sec).ok()?, u32::try_from(up.tv_nsec).ok()?);
    let booted = UNIX_EPOCH.elapsed().ok()?.checked_sub(up)?;
    let started = booted + Duration::from_millis(ticks.checked_mul(1000)?.checked_div(hz)?);
    i64::try_from(started.as_millis()).ok()
}

/// The parent of process `pid`; `None` once it is gone or where the system will not say.
#[cfg(target_os = "macos")]
pub fn parent_pid(pid: i32) -> Option<i32> {
    i32::try_from(bsd_info(pid)?.pbi_ppid).ok()
}

/// The parent of process `pid` (`/proc/<pid>/stat`'s 4th field).
#[cfg(not(target_os = "macos"))]
pub fn parent_pid(pid: i32) -> Option<i32> {
    proc_stat_field(&proc_dir(pid), 4)
}

/// The command line process `pid` was started with, its program first; empty once it is gone or where the system will not
/// say.
#[cfg(target_os = "macos")]
pub fn arguments(pid: i32) -> Vec<String> {
    // What a command line and an environment may take together.
    let mut printed = vec![0u8; 1 << 20];
    let mut size = printed.len();
    let mut name = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    // SAFETY: sysctl(3) reads the three numbers of `name` and writes at most `size` bytes into `printed`; both live for the call.
    let rc = unsafe { libc::sysctl(name.as_mut_ptr(), 3, printed.as_mut_ptr().cast(), &mut size, std::ptr::null_mut(), 0) };
    let printed = if rc == 0 { &printed[..size.min(printed.len())] } else { &[] };
    counted_arguments(printed).unwrap_or_default()
}

/// The arguments in what `KERN_PROCARGS2` gives: their number, the program's path, some NULs, and each argument with one.
#[cfg(target_os = "macos")]
fn counted_arguments(printed: &[u8]) -> Option<Vec<String>> {
    let (count, rest) = printed.split_first_chunk()?;
    let count = usize::try_from(i32::from_ne_bytes(*count)).ok()?;
    let rest = &rest[rest.iter().position(|b| *b == 0)?..];
    let rest = &rest[rest.iter().position(|b| *b != 0)?..];
    Some(rest.split(|b| *b == 0).take(count).map(|a| String::from_utf8_lossy(a).into_owned()).collect())
}

/// The command line process `pid` was started with, its program first; empty once it is gone.
#[cfg(not(target_os = "macos"))]
pub fn arguments(pid: i32) -> Vec<String> {
    let line = std::fs::read(proc_dir(pid).join("cmdline")).unwrap_or_default();
    let line = line.strip_suffix(&[0]).unwrap_or(&line);
    line.split(|b| *b == 0).filter(|_| !line.is_empty()).map(|a| String::from_utf8_lossy(a).into_owned()).collect()
}

/// The processes that have the file at `path` open, among those this user may ask about.
#[cfg(target_os = "macos")]
pub fn holding(path: &Path) -> Vec<i32> {
    use std::os::unix::fs::MetadataExt;

    let Ok(file) = path.metadata() else { return Vec::new() };
    const ALL: u32 = 1;
    // SAFETY: proc_listpids(3) writes at most `size` bytes into `buffer`.
    let mut pids: Vec<i32> = listed(|buffer, size| unsafe { libc::proc_listpids(ALL, 0, buffer, size) });
    pids.retain(|pid| has_open(*pid, file.dev(), file.ino()));
    pids
}

/// Whether process `pid` has file `ino` of device `dev` open. Not asked of `proc_listpidspath`, which passes over a process
/// that closes any file while it is looked at, as a program at work does.
#[cfg(target_os = "macos")]
fn has_open(pid: i32, dev: u64, ino: u64) -> bool {
    /// `vnode_fdinfo` of <sys/proc_info.h>, which the libc crate leaves out.
    #[repr(C)]
    struct Open {
        flags: u32,
        status: u32,
        offset: libc::off_t,
        kind: i32,
        guard: u32,
        file: libc::vnode_info,
    }
    const FILE: libc::c_int = 1;
    // Spotlight and the like, which only hear of its changes.
    const WATCHES: u32 = libc::O_EVTONLY.unsigned_abs();
    // SAFETY: proc_pidinfo(2) writes at most `size` bytes into `buffer`.
    let fds: Vec<libc::proc_fdinfo> = listed(|buffer, size| unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, buffer, size) });
    fds.iter().filter(|fd| fd.proc_fdtype == libc::PROX_FDTYPE_VNODE.unsigned_abs()).any(|fd| {
        let mut open = std::mem::MaybeUninit::<Open>::zeroed();
        let size = i32::try_from(std::mem::size_of::<Open>()).unwrap_or(0);
        // SAFETY: proc_pidfdinfo(2) writes at most `size` bytes into `open`, which lives for the call.
        let wrote = unsafe { libc::proc_pidfdinfo(pid, fd.proc_fd, FILE, open.as_mut_ptr().cast(), size) };
        // SAFETY: all-zero is a valid `Open`, whatever of it the call filled.
        let open = unsafe { open.assume_init() };
        let stat = &open.file.vi_stat;
        wrote == size && open.flags & WATCHES == 0 && (u64::from(stat.vst_dev), stat.vst_ino) == (dev, ino)
    })
}

/// All that `fill` has to list, given a buffer and its size in bytes until something of that is left; it answers how many
/// bytes it wrote.
#[cfg(target_os = "macos")]
fn listed<T>(fill: impl Fn(*mut libc::c_void, libc::c_int) -> libc::c_int) -> Vec<T> {
    let mut all: Vec<T> = Vec::with_capacity(1024);
    loop {
        let size = all.capacity() * std::mem::size_of::<T>();
        let wrote = usize::try_from(fill(all.as_mut_ptr().cast(), i32::try_from(size).unwrap_or(0))).unwrap_or(0);
        if wrote + std::mem::size_of::<T>() <= size {
            // SAFETY: the system wrote so many whole `T`s, plain numbers, into what was reserved.
            unsafe { all.set_len(wrote / std::mem::size_of::<T>()) };
            return all;
        }
        all.reserve(all.capacity() * 2);
    }
}

/// The processes that have the file at `path` open, among those this user may ask about.
#[cfg(not(target_os = "macos"))]
pub fn holding(path: &Path) -> Vec<i32> {
    let Ok(path) = path.canonicalize() else { return Vec::new() };
    let entries = |dir: &Path| std::fs::read_dir(dir).into_iter().flatten().flatten();
    let holds = |pid: &i32| {
        entries(&proc_dir(*pid).join("fd")).any(|fd| std::fs::read_link(fd.path()).is_ok_and(|open| open == path))
    };
    entries(Path::new("/proc")).filter_map(|e| e.file_name().to_str()?.parse().ok()).filter(holds).collect()
}

/// Whether this process runs in a sandbox, which whatever it starts would keep.
#[cfg(target_os = "macos")]
pub fn sandboxed() -> bool {
    // In libSystem, with no header.
    extern "C" {
        fn sandbox_check(pid: libc::pid_t, operation: *const libc::c_char, kind: libc::c_int, ...) -> libc::c_int;
    }
    // SAFETY: with no operation it takes no more arguments and says whether the process is in any sandbox.
    unsafe { sandbox_check(libc::getpid(), std::ptr::null(), 0) != 0 }
}

/// Whether this process runs in a sandbox, which whatever it starts would keep: one that a program without rights of its
/// own sets up can only be had with new privileges given up.
#[cfg(not(target_os = "macos"))]
pub fn sandboxed() -> bool {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    status.lines().filter_map(|l| l.strip_prefix("NoNewPrivs:")).any(|v| v.trim() == "1")
}

#[cfg(target_os = "macos")]
fn bsd_info(pid: i32) -> Option<libc::proc_bsdinfo> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let size = i32::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).ok()?;
    // SAFETY: proc_pidinfo(2) writes at most `size` bytes into `info`, which lives for the call.
    let wrote = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, info.as_mut_ptr().cast(), size) };
    if wrote != size {
        return None;
    }
    // SAFETY: the call filled the whole struct, and all-zero is a valid proc_bsdinfo besides.
    Some(unsafe { info.assume_init() })
}

#[cfg(not(target_os = "macos"))]
fn proc_dir(pid: i32) -> std::path::PathBuf {
    Path::new("/proc").join(pid.to_string())
}

/// Field `n` of the `stat` file in `dir`, a process's folder under `/proc`, counted from 1 as proc(5) does.
pub fn proc_stat_field<T: FromStr>(dir: &Path, n: usize) -> Option<T> {
    stat_field(&std::fs::read(dir.join("stat")).ok()?, n)?.parse().ok()
}

fn stat_field(stat: &[u8], n: usize) -> Option<&str> {
    // The command (field 2) can contain spaces, parentheses and non-UTF-8 bytes.
    let end = stat.iter().rposition(|&b| b == b')')?;
    std::str::from_utf8(&stat[end + 1..]).ok()?.split_ascii_whitespace().nth(n.checked_sub(3)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pid_of(id: u32) -> i32 {
        i32::try_from(id).unwrap()
    }

    #[test]
    fn parent_pid_names_this_process_parent() {
        // SAFETY: getppid(2) takes no arguments and cannot fail.
        let ppid = unsafe { libc::getppid() };
        assert!(ppid > 0);
        assert_eq!(parent_pid(pid_of(std::process::id())), Some(ppid));
    }

    #[test]
    fn parent_pid_of_no_process_is_none() {
        assert_eq!(parent_pid(-1), None);
    }

    #[test]
    fn started_ms_is_the_clock_time_a_process_was_started_at() {
        let now = || i64::try_from(std::time::UNIX_EPOCH.elapsed().unwrap().as_millis()).unwrap();
        let before = now();
        let mut child = std::process::Command::new("/bin/sleep").arg("60").spawn().unwrap();
        let after = now();
        let started = started_ms(pid_of(child.id()));
        child.kill().unwrap();
        child.wait().unwrap();
        // Linux counts in ticks of 10 ms.
        assert!(started.is_some_and(|at| (before - 10..=after).contains(&at)), "{before} <= {started:?} <= {after}");
        assert_eq!(started_ms(pid_of(child.id())), None, "it is gone");
    }

    /// A `cat` under the name and argument of another program, with `file` open, which it is until dropped.
    struct Reader(std::process::Child);

    impl Reader {
        fn of(file: &Path) -> Reader {
            use std::os::unix::process::CommandExt;
            let mut cat = std::process::Command::new("/bin/cat");
            cat.arg0("/opt/my tools/opencode").args(["-", "acp é"]).stdin(std::process::Stdio::piped());
            let reader = cat.stdout(std::fs::File::options().append(true).open(file).unwrap()).spawn().unwrap();
            Reader(reader)
        }

        fn pid(&self) -> i32 {
            pid_of(self.0.id())
        }
    }

    impl Drop for Reader {
        fn drop(&mut self) {
            self.0.kill().ok();
            self.0.wait().ok();
        }
    }

    /// Whether process `pid` is found to have `file` open. While this one does, so may a program that another test starts,
    /// until it runs.
    fn holds(pid: i32, file: &Path) -> bool {
        holding(file).contains(&pid)
    }

    #[test]
    fn a_process_is_found_by_the_file_it_holds_and_named_by_its_command_line() {
        let dir = tempfile::tempdir().unwrap();
        let (held, other) = (dir.path().join("held.db"), dir.path().join("other.db"));
        std::fs::write(&held, "").unwrap();
        std::fs::write(&other, "").unwrap();
        let reader = Reader::of(&held);
        let pid = reader.pid();
        assert!(holds(pid, &held) && !holds(pid, &other));
        assert_eq!(holding(&dir.path().join("none")), Vec::<i32>::new());
        assert_eq!(arguments(pid), ["/opt/my tools/opencode", "-", "acp é"]);
        drop(reader);
        assert!(!holds(pid, &held) && arguments(pid).is_empty(), "it is gone");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn one_that_only_watches_a_file_does_not_hold_it() {
        use std::os::unix::fs::OpenOptionsExt;

        let file = tempfile::NamedTempFile::new().unwrap();
        let (path, own) = (file.into_temp_path(), pid_of(std::process::id()));
        let watch = std::fs::File::options().read(true).custom_flags(libc::O_EVTONLY).open(&path).unwrap();
        assert!(!holds(own, &path));
        drop(watch);
        let held = std::fs::File::open(&path).unwrap();
        assert!(holds(own, &path));
        drop(held);
    }

    /// A program in the middle of its work, which is the one that matters, does so all the time.
    #[test]
    fn one_that_opens_and_closes_other_files_meanwhile_is_found_each_time() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let other = || std::fs::File::open("/dev/null").unwrap();
        let (path, own) = (tempfile::NamedTempFile::new().unwrap().into_temp_path(), pid_of(std::process::id()));
        // Their numbers are free again for the others, which are so looked at before it.
        let first = [(); 64].map(|()| other());
        let (held, busy) = (std::fs::File::open(&path).unwrap(), AtomicBool::new(true));
        drop(first);
        let missed = std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    while busy.load(Ordering::Relaxed) {
                        drop([(); 8].map(|()| other()));
                    }
                });
            }
            let missed = (0..15).filter(|_| !holds(own, &path)).count();
            busy.store(false, Ordering::Relaxed);
            missed
        });
        assert_eq!(missed, 0);
        drop(held);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_process_knows_whether_it_is_in_a_sandbox() {
        const INSIDE: &str = "CCM_TEST_SANDBOXED";
        if std::env::var_os(INSIDE).is_some() {
            assert!(sandboxed());
            return;
        }
        assert!(!sandboxed(), "the tests themselves run in one, so what a sandbox does can't be told");
        let test = std::thread::current().name().unwrap().to_owned();
        let mut boxed = std::process::Command::new("/usr/bin/sandbox-exec");
        boxed.args(["-p", "(version 1)(allow default)"]).arg(std::env::current_exe().unwrap()).args(["--exact", &test]);
        let ran = boxed.env(INSIDE, "1").output().unwrap();
        assert!(ran.status.success() && String::from_utf8_lossy(&ran.stdout).contains("1 passed"), "{ran:?}");
    }

    #[test]
    fn stat_counts_from_the_end_of_the_command() {
        let stat = b"123 (sh ) \xff (a b)\n) S 42 71 90 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 9876 0";
        assert_eq!(stat_field(stat, 4), Some("42"));
        assert_eq!(stat_field(stat, 5), Some("71"), "pgrp is neither ppid nor session id");
        assert_eq!(stat_field(stat, 22), Some("9876"));
        assert_eq!(stat_field(b"123 (gone) Z 1", 5), None);
        assert_eq!(stat_field(b"123 (gone", 5), None);
    }
}
