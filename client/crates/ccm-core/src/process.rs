//! A CLI child in its own process group that can never outlive the app. Every driver spawns through `ChildGroup`:
//!
//! - The group holds a watchdog `sh` (`watchdog`) whose stdin is a pipe only this process writes to. When
//!   the app ends in any way (quit, crash, SIGKILL), the kernel closes that end, the watchdog's `read` ends and it
//!   SIGTERMs its whole group, the CLI and every tool it started included, then SIGKILLs it `timing::WATCHDOG_GRACE`
//!   later, so a CLI that reaps its own children on SIGTERM (Codex) gets to. Teardown never depends on code running at
//!   exit. The watchdog ignores the group's SIGTERM, so it still guards a `terminate` the app dies in the middle of.
//! - Exit is decided from the leader (`waitid(WNOWAIT)`), never from its pipes closing: a descendant that left the group
//!   can hold stdout open. The leader stays a zombie until the group is killed, so its pgid cannot be reused first.
//! - `terminate` sends SIGTERM to the group, waits `timing::CLOSE_GRACE`, then SIGKILLs it; `Drop` SIGKILLs it.
//! - The CLI's pipes are read to their end whatever bytes they carry (`each_line`, `keep_tail`): a reader that stopped
//!   early would close its end, and the CLI's next write would die of SIGPIPE.

use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Read};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::timing;
use crate::util::{lock, wait};

mod ask;
#[cfg(any(target_os = "linux", test))]
mod linux;
pub use ask::{AskError, Heard, ask_once, converse};

/// The watchdog's script: ignore the catchable signals a group gets (only a SIGKILL ends it early, so `terminate`'s
/// SIGTERM leaves it on guard), say so, wait for the lifeline to close, then SIGTERM the process group it shares with the
/// CLI and SIGKILL it once `timing::WATCHDOG_GRACE` has passed.
fn watchdog() -> String {
    let grace = timing::WATCHDOG_GRACE.as_secs_f64();
    format!("trap '' TERM INT HUP; echo; read _; kill -TERM 0; sleep {grace:.3}; kill -KILL 0")
}

/// What a spawn hands the driver: the group and the CLI's pipes.
pub struct Spawned {
    pub group: ChildGroup,
    pub stdin: ChildStdin,
    pub stdout: ChildStdout,
    pub stderr: ChildStderr,
}

/// The exit status once the leader is reaped, shared with the waiter thread.
type Slot = Arc<(Mutex<Option<ExitStatus>>, Condvar)>;

pub struct ChildGroup {
    pid: u32,
    pgid: i32,
    exit: Slot,
    /// The write end of the watchdog's stdin; dropping it is the app dying, as far as the group can tell.
    lifeline: Option<io::PipeWriter>,
}

impl ChildGroup {
    /// Spawns `command` (stdio piped) in a new process group led by a watchdog, and calls `on_exit` from a waiter thread
    /// once the CLI has exited, the rest of its group has been killed and the CLI has been reaped.
    pub fn spawn(command: Command, on_exit: impl FnOnce(ExitStatus) + Send + 'static) -> io::Result<Spawned> {
        Self::spawn_checked(command, |_| Ok(()), on_exit)
    }

    /// The watchdog owns the group before any user code runs, so its identity can be persisted first.
    pub(crate) fn spawn_checked(
        mut command: Command,
        before: impl FnOnce(i32) -> io::Result<()>,
        on_exit: impl FnOnce(ExitStatus) + Send + 'static,
    ) -> io::Result<Spawned> {
        let (lifeline_read, lifeline) = io::pipe()?;
        let mut watchdog = Command::new("/bin/sh")
            .args(["-c", &watchdog()])
            .stdin(Stdio::from(lifeline_read))
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()?;
        let pgid = i32::try_from(watchdog.id()).map_err(|e| io::Error::other(e.to_string()))?;
        // The CLI starts only once the watchdog's trap is set, so no SIGTERM can reach the group before it is.
        if let Err(err) = await_line(watchdog.stdout.take()).and_then(|()| before(pgid)) {
            kill_group(pgid, libc::SIGKILL);
            watchdog.wait().ok();
            return Err(err);
        }
        let spawned = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(pgid).spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(err) => {
                drop(lifeline);
                watchdog.wait().ok();
                return Err(err);
            }
        };
        let (Some(stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            kill_group(pgid, libc::SIGKILL);
            return Err(io::Error::other("the child's pipes were not set up"));
        };
        let exit: Slot = Arc::new((Mutex::new(None), Condvar::new()));
        let pid = child.id();
        spawn_waiter(child, watchdog, pgid, Arc::clone(&exit), on_exit)?;
        Ok(Spawned { group: ChildGroup { pid, pgid, exit, lifeline: Some(lifeline) }, stdin, stdout, stderr })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// The process group every process of this CLI runs in.
    pub fn pgid(&self) -> i32 {
        self.pgid
    }

    /// The CLI's exit status, once it has exited and been reaped.
    pub fn status(&self) -> Option<ExitStatus> {
        *lock(&self.exit.0)
    }

    /// Waits up to `timeout` for the CLI to exit; its status if it did.
    pub fn wait_timeout(&self, timeout: Duration) -> Option<ExitStatus> {
        let deadline = Instant::now() + timeout;
        let (status, changed) = &*self.exit;
        let mut status = lock(status);
        while status.is_none() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            status = wait(changed, status, left);
        }
        *status
    }

    /// Ends the whole group: SIGTERM, `timing::CLOSE_GRACE` to exit, then SIGKILL. Idempotent; the exit status.
    pub fn terminate(&self) -> Option<ExitStatus> {
        if let Some(status) = self.status() {
            return Some(status);
        }
        kill_group(self.pgid, libc::SIGTERM);
        if let Some(status) = self.wait_timeout(timing::CLOSE_GRACE) {
            return Some(status);
        }
        kill_group(self.pgid, libc::SIGKILL);
        self.wait_timeout(timing::KILL_REAP)
    }

    /// What the whole group costs in memory now (`group_footprint`).
    pub fn footprint(&self) -> Option<u64> {
        group_footprint(self.pgid)
    }

    /// What the group sees when the app dies without running any teardown: the lifeline closes.
    pub fn sever_lifeline(&mut self) {
        self.lifeline = None;
    }
}

impl Drop for ChildGroup {
    fn drop(&mut self) {
        if self.status().is_none() {
            kill_group(self.pgid, libc::SIGKILL);
        }
    }
}

/// Reads up to the first newline of `out`; an error if it ends first.
fn await_line(out: Option<ChildStdout>) -> io::Result<()> {
    let mut out = out.ok_or_else(|| io::Error::other("the watchdog's stdout was not set up"))?;
    let mut byte = [0u8];
    // `read_exact` retries a read a signal interrupted, which would otherwise fail the spawn.
    while byte[0] != b'\n' {
        out.read_exact(&mut byte)?;
    }
    Ok(())
}

fn kill_group(pgid: i32, signal: libc::c_int) {
    // SAFETY: kill(2) with a negative pid signals a process group; it reads no memory of ours.
    unsafe {
        libc::kill(-pgid, signal);
    }
}

/// Waits for the leader to exit without reaping it, kills what is left of its group, then reaps the watchdog and the
/// leader. Descendants the leader started are reparented to launchd, which reaps them; `wait_group_gone` waits for that.
fn spawn_waiter(
    mut child: Child,
    mut watchdog: Child,
    pgid: i32,
    exit: Slot,
    on_exit: impl FnOnce(ExitStatus) + Send + 'static,
) -> io::Result<()> {
    let pid = child.id();
    std::thread::Builder::new().name(format!("ccm-child-{pid}")).spawn(move || {
        wait_no_reap(pid);
        kill_group(pgid, libc::SIGKILL);
        watchdog.wait().ok();
        let status = child.wait().unwrap_or_else(|_| ExitStatus::from_raw(-1));
        let (slot, changed) = &*exit;
        *lock(slot) = Some(status);
        changed.notify_all();
        on_exit(status);
    })?;
    Ok(())
}

/// Blocks until `pid` has exited, leaving it a zombie (`WNOWAIT`) so its process group id stays reserved.
fn wait_no_reap(pid: u32) {
    let id: libc::id_t = pid;
    loop {
        // SAFETY: an all-zero siginfo_t is a valid out-parameter for waitid(2).
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: waitid(2) writes only into `info`, which lives for the call.
        let rc = unsafe { libc::waitid(libc::P_PID, id, &mut info, libc::WEXITED | libc::WNOWAIT) };
        if rc == 0 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return;
        }
    }
}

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

/// The live process's footprint in bytes, including compressed and swapped pages.
/// Returns `None` once it exits or the system cannot report its usage.
#[cfg(target_os = "macos")]
pub fn phys_footprint(pid: i32) -> Option<u64> {
    // SAFETY: an all-zero rusage_info_v4 is a valid out-parameter for proc_pid_rusage(2).
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    // SAFETY: for RUSAGE_INFO_V4, proc_pid_rusage(2) writes one rusage_info_v4 into `info`, which lives for the call.
    let rc = unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, (&raw mut info).cast()) };
    // macOS also returns cached usage for zombies. Only a live sample has no exit timestamp.
    (rc == 0 && info.ri_proc_exit_abstime == 0).then_some(info.ri_phys_footprint)
}

/// Proportional resident bytes, falling back to RSS when the kernel restricts smaps.
#[cfg(target_os = "linux")]
pub fn phys_footprint(pid: i32) -> Option<u64> {
    linux::footprint(&proc_dir(pid))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn phys_footprint(_pid: i32) -> Option<u64> {
    None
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
    std::path::Path::new("/proc").join(pid.to_string())
}

#[cfg(any(not(target_os = "macos"), test))]
fn proc_stat_field<T: std::str::FromStr>(dir: &std::path::Path, n: usize) -> Option<T> {
    stat_field(&std::fs::read(dir.join("stat")).ok()?, n)?.parse().ok()
}

#[cfg(any(not(target_os = "macos"), test))]
fn stat_field(stat: &[u8], n: usize) -> Option<&str> {
    // The command (field 2) can contain spaces, parentheses and non-UTF-8 bytes.
    let end = stat.iter().rposition(|&b| b == b')')?;
    std::str::from_utf8(&stat[end + 1..]).ok()?.split_ascii_whitespace().nth(n.checked_sub(3)?)
}

/// `<libproc.h>`'s `PROC_PGRP_ONLY`, which the libc crate does not name: list the members of one process group.
#[cfg(target_os = "macos")]
const PROC_PGRP_ONLY: u32 = 2;

#[cfg(target_os = "macos")]
fn group_pids(pgid: i32) -> Option<Vec<i32>> {
    let pgrp = u32::try_from(pgid).ok()?;
    // SAFETY: with a null buffer, proc_listpids(2) only answers how many bytes the list needs.
    let bytes = unsafe { libc::proc_listpids(PROC_PGRP_ONLY, pgrp, std::ptr::null_mut(), 0) };
    let room = usize::try_from(bytes).ok().filter(|&b| b > 0)? / std::mem::size_of::<i32>() + 8;
    let mut pids = vec![0i32; room];
    let size = i32::try_from(room * std::mem::size_of::<i32>()).ok()?;
    // SAFETY: proc_listpids(2) writes at most `size` bytes into `pids`, which lives for the call.
    let wrote = unsafe { libc::proc_listpids(PROC_PGRP_ONLY, pgrp, pids.as_mut_ptr().cast(), size) };
    let count = usize::try_from(wrote).ok()? / std::mem::size_of::<i32>();
    pids.truncate(count);
    pids.retain(|&pid| pid > 0);
    Some(pids)
}

/// Sums the CLI and its tools' memory in bytes. Returns `None` if no live member reports a footprint.
#[cfg(target_os = "macos")]
pub fn group_footprint(pgid: i32) -> Option<u64> {
    group_pids(pgid)?.into_iter().filter_map(phys_footprint).reduce(|total, bytes| total + bytes)
}

/// The group's resident bytes, or `None` when no member reports a measurement.
#[cfg(target_os = "linux")]
pub fn group_footprint(pgid: i32) -> Option<u64> {
    linux::group_footprint(std::path::Path::new("/proc"), pgid)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn group_footprint(_pgid: i32) -> Option<u64> {
    None
}

/// Whether any member of process group `pgid` is visible, including unreaped zombies where available.
pub fn group_alive(pgid: i32) -> bool {
    // Group signals miss macOS zombies, while a sandbox can deny enumeration of live members.
    #[cfg(target_os = "macos")]
    if group_pids(pgid).is_some_and(|pids| !pids.is_empty()) {
        return true;
    }
    // SAFETY: signal 0 only checks that the group exists and may be signalled.
    unsafe { libc::kill(-pgid, 0) == 0 }
}

/// Waits up to `timeout` for every member of `pgid` to be gone and reaped; whether they all were.
pub fn wait_group_gone(pgid: i32, timeout: Duration) -> bool {
    timing::poll_until(timeout, || !group_alive(pgid))
}

/// How many of a CLI's last stderr lines an exit reports.
pub const STDERR_TAIL: usize = 20;

/// Every line of `r`, its newline stripped, until its end or a read error; bytes that are not UTF-8 are replaced,
/// never fatal.
pub(crate) fn each_line(r: impl Read, mut f: impl FnMut(&str)) {
    let mut r = BufReader::new(r);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match r.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => return,
            Ok(_) => {
                while buf.last().is_some_and(|b| matches!(b, b'\n' | b'\r')) {
                    buf.pop();
                }
                f(&String::from_utf8_lossy(&buf));
            }
        }
    }
}

/// Reads `stderr` to its end, keeping its last `STDERR_TAIL` lines in `tail`.
pub(crate) fn keep_tail(stderr: impl Read, tail: &Mutex<VecDeque<String>>) {
    each_line(stderr, |line| {
        let mut tail = lock(tail);
        if tail.len() == STDERR_TAIL {
            tail.pop_front();
        }
        tail.push_back(line.to_string());
    });
}

#[cfg(test)]
mod tests {
    use super::parent_pid;

    fn own_pid() -> i32 {
        i32::try_from(std::process::id()).unwrap_or_else(|e| panic!("own pid: {e}"))
    }

    #[test]
    fn parent_pid_names_this_process_parent() {
        // SAFETY: getppid(2) takes no arguments and cannot fail.
        let ppid = unsafe { libc::getppid() };
        assert!(ppid > 0);
        assert_eq!(parent_pid(own_pid()), Some(ppid));
    }

    #[test]
    fn parent_pid_of_no_process_is_none() {
        assert_eq!(parent_pid(-1), None);
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn an_unreaped_group_member_has_no_live_footprint() {
        use std::os::unix::process::CommandExt;

        let mut child =
            std::process::Command::new("/bin/sh").args(["-c", "exit 0"]).process_group(0).spawn().unwrap_or_else(|e| panic!("{e}"));
        let pgid = i32::try_from(child.id()).unwrap_or_else(|e| panic!("{e}"));
        super::wait_no_reap(child.id());
        let group = super::group_footprint(pgid);
        let process = super::phys_footprint(pgid);
        let listed = super::group_alive(pgid);
        child.wait().unwrap_or_else(|e| panic!("{e}"));

        assert_eq!(group, None, "a zombie's cached usage is not a live group measurement");
        assert_eq!(process, None, "only a live process can report a footprint");
        assert!(listed, "wait for the last member to be reaped even when group signals miss it");
        assert!(!super::group_alive(pgid));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn proc_reports_this_process_and_its_group() {
        // SAFETY: getpgrp(2) takes no arguments and cannot fail.
        let pgid = unsafe { libc::getpgrp() };
        assert!(super::phys_footprint(own_pid()).is_some_and(|bytes| bytes > 0));
        assert!(super::group_footprint(pgid).is_some_and(|bytes| bytes > 0));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn phys_footprint_of_this_process_is_over_a_mebibyte() {
        let bytes = super::phys_footprint(own_pid()).unwrap_or_else(|| panic!("no footprint for this process"));
        assert!(bytes > 1 << 20, "footprint {bytes} bytes");
    }
}
