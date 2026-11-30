use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use portable_pty::Child;
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

use super::pool::{Host, TerminalState};
use super::wake_poller;
use crate::chat::HostKind;
use claude_code_manager_core::store::Provider;

/// Tear down a PTY child AND its whole process group, then reap it.
///
/// `claude` spawns its tools and MCP servers (bash, `npm exec …`, mcp servers)
/// into ITS OWN process group — portable-pty `setsid`s the child, so the child
/// is the group leader and every descendant shares its pgid. `Child::kill()`
/// signals only the leader, orphaning that tree until each notices stdin EOF.
/// Killing the whole group drops the tree at once; `wait()` reaps the leader so
/// it can't linger as a zombie either.
fn kill_tree(child: &mut Box<dyn Child + Send + Sync>) {
    signal_group(child.as_ref(), libc::SIGKILL);
    // Also signal the leader directly (covers non-unix / a missing pid) and reap
    // so no zombie is left behind.
    let _ = child.kill();
    let _ = child.wait();
}

fn signal_group(child: &(dyn Child + Send + Sync), signal: libc::c_int) {
    if let Some(pid) = child.process_id() {
        signal_pgid(pid, signal);
    }
}

/// Signal the process group led by `pid`: a group leader's pgid is its pid, so `kill(-pid)` reaches the group.
fn signal_pgid(pid: u32, signal: libc::c_int) {
    #[cfg(unix)]
    unsafe {
        libc::kill(-(pid as i32), signal);
    }
}

/// SIGKILL the process group led by `pid`.
pub(crate) fn kill_group(pid: u32) {
    signal_pgid(pid, libc::SIGKILL);
}

/// Counts teardowns in flight, so quitting waits for a window's that started just before.
#[derive(Default, Clone)]
pub struct TeardownBarrier(Arc<(Mutex<usize>, Condvar)>);

pub struct TeardownGuard(TeardownBarrier);

impl Drop for TeardownGuard {
    fn drop(&mut self) {
        let (count, cv) = &*self.0 .0;
        if let Ok(mut n) = count.lock() {
            *n = n.saturating_sub(1);
        }
        cv.notify_all();
    }
}

impl TeardownBarrier {
    pub fn enter(&self) -> TeardownGuard {
        if let Ok(mut n) = self.0 .0.lock() {
            *n += 1;
        }
        TeardownGuard(self.clone())
    }

    /// Wait for every teardown in flight to finish, or for `deadline`.
    pub fn wait_until(&self, deadline: Instant) {
        let (count, cv) = &*self.0;
        let Ok(mut n) = count.lock() else { return };
        while *n > 0 {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            match cv.wait_timeout(n, left) {
                Ok((g, _)) => n = g,
                Err(_) => return,
            }
        }
    }
}

/// How long an interactive close waits for a host to finish exiting: `agy` on `SIGTERM` (measured at ~2.2 s)
/// before `SIGKILL`, and a chat host to report its exit. A send to a closing session waits as long.
pub const CLOSE_GRACE: Duration = Duration::from_secs(3);

/// Notified whenever a session stops tearing down; waited on with the pool's own lock.
#[derive(Default)]
pub struct PoolReleased(Condvar);

impl PoolReleased {
    /// Holds `guard` until `session_id` is no longer tearing down, or until `deadline`.
    pub fn wait<'a>(&self, mut guard: MutexGuard<'a, TerminalState>, session_id: &str, deadline: Instant) -> MutexGuard<'a, TerminalState> {
        while guard.closing(session_id).is_some() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            guard = match self.0.wait_timeout(guard, left) {
                Ok((g, _)) => g,
                Err(e) => e.into_inner().0,
            };
        }
        guard
    }
}

/// Whether a host still has to finish exiting before its session is free.
fn still_exiting(h: &mut Host) -> bool {
    match h {
        Host::Pty(p) if p.provider == Provider::Agy => matches!(p.child.try_wait(), Ok(None)),
        Host::Pty(_) => false,
        Host::Chat(c) => !c.has_exited(),
    }
}

/// The session is free again: whoever waits on it in `PoolReleased` wakes.
pub(crate) fn release_in(pool: &Mutex<TerminalState>, cv: &PoolReleased, session_id: &str) {
    if let Ok(mut g) = pool.lock() {
        g.released(session_id);
    }
    cv.0.notify_all();
}

/// Releases a torn-down host's session and tells every window, so one blocked on it retries its open now.
pub fn release(app: &AppHandle, key: &str, session_id: &str) {
    if let (Some(pool), Some(cv)) = (app.try_state::<Mutex<TerminalState>>(), app.try_state::<PoolReleased>()) {
        release_in(pool.inner(), cv.inner(), session_id);
    }
    let _ = app.emit("terminal-released", json!({ "ptyKey": key, "sessionId": session_id }));
    wake_poller(app);
}

/// Stops `hosts`, returning those whose sessions may be released now: `agy` gets `SIGTERM` until `deadline` (a clean
/// exit resets its run state); a chat host unreported by then releases itself once its window has heard.
pub(crate) fn stop(hosts: Vec<Host>, deadline: Instant) -> Vec<Host> {
    let mut hosts = hosts;
    for h in &mut hosts {
        match h {
            Host::Pty(p) if p.provider == Provider::Agy => signal_group(p.child.as_ref(), libc::SIGTERM),
            Host::Pty(p) => kill_tree(&mut p.child),
            Host::Chat(c) => c.kill(),
        }
    }
    while hosts.iter_mut().any(still_exiting) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut due = Vec::with_capacity(hosts.len());
    for mut h in hosts {
        match &mut h {
            Host::Pty(p) => {
                // Stragglers, and anything the leader left behind in its group.
                if p.provider == Provider::Agy {
                    kill_tree(&mut p.child);
                }
                if let Some(log) = &p.log_file {
                    let _ = std::fs::remove_file(log);
                }
            }
            Host::Chat(c) if !c.abandon() => continue,
            Host::Chat(_) => {}
        }
        due.push(h);
    }
    due
}

/// Tells every window the session's host is stopping, so a tab blocked on it waits for the release.
pub fn announce_closing(app: &AppHandle, session_id: &str, kind: HostKind) {
    let _ = app.emit("terminal-closing", json!({ "sessionId": session_id, "host": kind }));
}

/// Stops `hosts` (see [`stop`]) and releases each session once its host has exited. Masters stay open meanwhile so
/// no child blocks writing.
pub fn teardown(hosts: Vec<Host>, app: Option<&AppHandle>, deadline: Instant) {
    if let Some(app) = app {
        hosts.iter().for_each(|h| announce_closing(app, h.session_id(), h.kind()));
    }
    for h in stop(hosts, deadline) {
        if let Some(app) = app {
            release(app, h.key(), h.session_id());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::test_hosts::{hosted_sh, slow_chat, IDLE};
    use portable_pty::{native_pty_system, CommandBuilder, PtySize};

    #[cfg(unix)]
    #[test]
    fn kill_tree_kills_the_whole_process_group() {
        // A leader (`sh`) with a backgrounded child in the SAME group, spawned
        // under a PTY exactly like claude. `Child::kill()` alone would leave the
        // backgrounded `sleep` running (the bug); kill_tree must take the group.
        let pair = native_pty_system()
            .openpty(PtySize { rows: 24, cols: 80, pixel_width: 0, pixel_height: 0 })
            .unwrap();
        let mut cmd = CommandBuilder::new("sh");
        cmd.arg("-c");
        cmd.arg("sleep 300 & sleep 300"); // group = {sh, sleep, sleep}
        let mut child = pair.slave.spawn_command(cmd).unwrap();
        drop(pair.slave);
        let pid = child.process_id().expect("a pid") as i32;

        // The group is alive (signal 0 = existence probe on the whole group).
        assert_eq!(unsafe { libc::kill(-pid, 0) }, 0, "group should start alive");

        kill_tree(&mut child);
        std::thread::sleep(std::time::Duration::from_millis(300));

        // The entire group is gone — ESRCH (-1), not just the leader.
        assert_eq!(
            unsafe { libc::kill(-pid, 0) },
            -1,
            "kill_tree must leave no process in the group",
        );
        // Keep the master alive until here so the slave isn't torn down early.
        drop(pair.master);
    }

    #[cfg(unix)]
    #[test]
    fn agy_gets_its_grace_and_a_process_that_ignores_it_is_killed() {
        // Traps TERM and exits cleanly, as `agy` does; the second ignores it.
        let graceful = hosted_sh("g", "a", Provider::Agy, "trap 'exit 0' TERM; sleep 300 & wait");
        let stubborn = hosted_sh("s", "b", Provider::Agy, "trap '' TERM; sleep 300 & wait");
        let claude = hosted_sh("c", "c", Provider::Claude, IDLE);
        let pids: Vec<i32> = [&graceful, &stubborn, &claude].iter().map(|h| h.child.process_id().unwrap() as i32).collect();
        std::thread::sleep(Duration::from_millis(200));
        let started = Instant::now();
        let hosts = [graceful, stubborn, claude].into_iter().map(Host::Pty).collect();
        teardown(hosts, None, Instant::now() + Duration::from_millis(800));
        let took = started.elapsed();
        assert!(took >= Duration::from_millis(750), "the grace runs while one still holds out: {took:?}");
        assert!(took < Duration::from_secs(3), "then it is killed: {took:?}");
        for pid in pids {
            assert_eq!(unsafe { libc::kill(-pid, 0) }, -1, "group {pid} is gone");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_close_waits_for_a_chat_hosts_exit_to_be_reported() {
        // Reported late on purpose: a teardown that stopped at the kill would return first.
        let (chat, _) = slow_chat(Some(Duration::from_millis(300)));
        let started = Instant::now();
        let due = stop(vec![chat], Instant::now() + CLOSE_GRACE);
        let took = started.elapsed();
        assert_eq!(due.len(), 1, "released by the close once reported");
        assert!(took >= Duration::from_millis(300), "returned before the exit was reported: {took:?}");
        assert!(took < Duration::from_secs(2), "a chat host closes well inside the grace: {took:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_chat_host_past_the_deadline_releases_itself_once_its_exit_is_reported() {
        use crate::chat::host::{report_exit, Life};
        let (chat, flags) = slow_chat(None);
        let due = stop(vec![chat], Instant::now() + Duration::from_millis(200));
        assert!(due.is_empty(), "a session released before its host's window heard could reach a successor");
        assert_eq!(*flags.life.lock().unwrap(), Life::Abandoned);
        assert!(report_exit(&flags, || {}), "its own report releases it");
    }

    #[cfg(unix)]
    #[test]
    fn a_send_waits_for_a_closing_session_until_it_is_released_or_the_deadline() {
        let pool = Arc::new(Mutex::new(TerminalState::default()));
        let released = Arc::new(PoolReleased::default());
        let host = {
            let mut g = pool.lock().unwrap();
            g.insert(Host::Pty(hosted_sh("k1", "conv", Provider::Claude, IDLE)));
            g.take("k1").unwrap()
        };
        let started = Instant::now();
        let g = crate::chat::commands::admit(&pool, &released, "conv", Instant::now() + Duration::from_millis(200)).unwrap();
        assert!(g.closing("conv").is_some(), "still closing at the deadline");
        assert!(started.elapsed() >= Duration::from_millis(200));
        drop(g);

        let (p, r) = (Arc::clone(&pool), Arc::clone(&released));
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            release_in(&p, &r, "conv");
        });
        let started = Instant::now();
        let g = crate::chat::commands::admit(&pool, &released, "conv", Instant::now() + CLOSE_GRACE).unwrap();
        assert_eq!(g.closing("conv"), None);
        assert!(started.elapsed() < Duration::from_secs(1), "woken by the release, not the deadline");
        drop(g);
        releaser.join().unwrap();
        teardown(vec![host], None, Instant::now());
    }
}
