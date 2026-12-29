//! Every wall-clock delay the client requires (deadlines, poll intervals, backoffs). It is the one file
//! `checks.toml`'s rust-sleeps rule allows a sleep in; everything else awaits the change itself.

use std::time::Duration;

/// How long the process may take to end once the backend has stopped, before Rune ends it.
pub const EXIT_AFTER_FLUSH: Duration = Duration::from_secs(3);

/// How long a CLI's process group has to exit after SIGTERM before it is SIGKILLed (agy needs about 2.2 s).
pub const CLOSE_GRACE: Duration = Duration::from_secs(3);

/// How long the watchdog lets a CLI's group handle SIGTERM after the app died before it SIGKILLs the group: Codex reaps
/// the shells it started in process groups of their own within about a second.
pub const WATCHDOG_GRACE: Duration = Duration::from_millis(1500);

/// How long a close waits for the CLI to answer what it must hear before it ends (Codex's deletes of the rows it
/// queued, a few milliseconds each), before ending it regardless.
pub const CLOSE_FLUSH: Duration = Duration::from_millis(500);

/// How long to wait for the kernel to reap a SIGKILLed group leader.
pub const KILL_REAP: Duration = Duration::from_millis(500);

/// How long a driver's exit report waits for the CLI's stdout and stderr to reach EOF once its group is gone: a
/// descendant that left the group (an MCP server's browser) can hold them open for good.
pub const PIPE_DRAIN: Duration = Duration::from_millis(500);

/// How long a read of agy's `conversations/<id>.db` waits for agy's write lock: the turn-outcome check reads between
/// agy's writes and gives up rather than stall the host (the KB's 100 ms).
pub const AGY_DB_BUSY: Duration = Duration::from_millis(100);

/// Backoff before continuing a turn that lost an entity on an otherwise working Agy session.
pub const AGY_RETRY: [Duration; 2] = [Duration::from_millis(1500), Duration::from_secs(3)];

/// How long `zed -n <dir>` may take to hand the folder to Zed before it is ended and the open reported as failed.
pub const ZED_OPEN_DEADLINE: Duration = Duration::from_secs(10);

/// How old a store's temp file must be before the startup sweep removes it: a younger one may be another process's
/// write in flight (the installed app and a dev build share the config dir).
pub const STALE_TMP_AGE: Duration = Duration::from_secs(60);

/// How often `poll_until` re-checks a condition nothing can notify about (a process group emptying out).
pub const POLL_INTERVAL: Duration = Duration::from_millis(5);

/// Re-checks `done` every `POLL_INTERVAL` until it holds or `timeout` passes; whether it held. Only for states the OS
/// gives no event for: anything a channel, a child's exit or a watcher can report must be awaited instead.
pub fn poll_until(timeout: Duration, done: impl FnMut() -> bool) -> bool {
    poll_every(timeout, POLL_INTERVAL, done)
}

pub fn poll_every(timeout: Duration, interval: Duration, mut done: impl FnMut() -> bool) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if done() {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(interval.min(deadline.saturating_duration_since(std::time::Instant::now())));
    }
}

/// How long after a hosted Agy turn ends its open transcripts read the database once more: agy answers a stopped
/// prompt before it marks the reply's row canceled (about 20 ms later on 1.5.25), and FSEvents may not report that
/// write to the WAL.
pub const AGY_END_WRITES: Duration = Duration::from_millis(300);

/// How long a live tail lets a burst of writes settle after the first wakes it: a turn lands as several writes, and
/// one read after them sees the whole turn.
pub const TAIL_DEBOUNCE: Duration = Duration::from_millis(80);

/// How often an Agy host looks whether its background tasks' databases moved (`agy::reconcile::watch_tasks`): as often
/// as the transcript watcher looks at the WAL, so a task leaves the chip as soon as its step would draw.
pub const AGY_TASKS_POLL: Duration = claude_code_manager_core::store::watcher::WAL_POLL;

/// Waits out one interval of a poll whose interval is the requirement (nothing wakes it sooner).
pub fn poll_interval(every: Duration) {
    std::thread::sleep(every);
}

/// How often the backend's poller re-checks the session roots for a change nothing woke it for (a CLI outside the app
/// writing its file). A host's state change wakes it at once.
pub const DISCOVERY_POLL: Duration = Duration::from_secs(2);

/// How long a delete waits for an idle host it closed to be gone: `CLOSE_GRACE`, then `KILL_REAP`, then `PIPE_DRAIN`.
pub const HOST_END: Duration = Duration::from_millis(4000);

/// How long an opt-in real-lane test (`tests/integration`) waits for one event of the real `claude` or `agy`: a start,
/// a resume, a reply from the lane's cheapest model. A passing run spends seconds; only a stuck CLI reaches it.
pub const REAL_CLI_EVENT: Duration = Duration::from_secs(180);

/// How long asking a CLI what it offers may take before it is ended and the menu keeps saying it has no models: agy
/// fetches its list from the network (about 4 s), the bound `scripts/real-agy.sh`'s sign-in check uses too.
pub const INFO_PROBE: Duration = Duration::from_secs(30);

/// How long a regenerated title may take before the row says it timed out: Claude answers in about 2.6 s from spawn.
pub const TITLE_REGENERATE: Duration = Duration::from_secs(15);

/// How long fetching a provider's account limits may take before its row says it timed out: `agy usage` answers in
/// about 6 s, Claude and Codex in about 1 s.
pub const USAGE: Duration = Duration::from_secs(15);

/// A one-shot call to a CLI that changes its own sessions (Codex's `thread/fork` and `thread/archive`), start to answer.
pub const ONE_SHOT: Duration = Duration::from_secs(30);

/// How long a connection to a service on this machine may take: a loopback connect answers at once, or its listener is
/// stuck.
pub const HTTP_CONNECT: Duration = Duration::from_secs(2);

/// How long one call to a CLI's background service may take, connect to the end of its answer.
pub const SERVICE_CALL: Duration = Duration::from_secs(30);

/// How long a service's event stream may say nothing before it counts as dropped: OpenCode's sends a comment every 15 s,
/// and its own client gives up after three missed ones.
pub const SERVICE_SILENCE: Duration = Duration::from_secs(45);

/// How long a service on this machine may take to say who it is.
pub const SERVICE_PROBE: Duration = Duration::from_secs(2);

/// How long a CLI's background service may take from its start to its first answer: `opencode service start` gives up on a
/// port that is taken after 20 s.
pub const SERVICE_START: Duration = Duration::from_secs(30);

/// How often a service that is being started is asked: it tells nobody that it is ready, and takes about 0.2 s.
pub const SERVICE_STARTING: Duration = Duration::from_millis(100);

/// How long the login shell may take to print its environment.
pub const LOGIN_SHELL: Duration = Duration::from_secs(30);

/// How long an interactive shell may take to print its environment before a profile that waits for somebody is given up on.
pub const TERMINAL_SHELL: Duration = Duration::from_secs(5);

/// How long after a service was found gone its state file is looked at: `opencode service stop` removes the one of a
/// process that ran out of time to do so itself, and sees every 50 ms whether that is gone.
pub const SERVICE_SETTLE: Duration = Duration::from_secs(1);

/// How often the state file of a service that was stopped is looked for, as another program's start writes it, and how long
/// after its event stream ended a service that still runs is asked for the next.
pub const SERVICE_LOOK: Duration = Duration::from_millis(250);

/// How often a folder OpenCode opened for the first time is asked for its plugins, until it lists some, in about 0.2 s.
pub const OPENCODE_PLUGINS: Duration = Duration::from_millis(50);

/// How long a folder's plugins are waited for: one of the user's may take a while, and OpenCode runs no prompt before.
pub const OPENCODE_PLUGINS_MAX: Duration = Duration::from_secs(30);

/// How long `ccm space doctor` waits for them before it says that they still load.
pub const OPENCODE_GUARD: Duration = Duration::from_secs(2);

/// How long OpenCode has to say by itself what became of a prompt or a Stop before it is asked, and how often it is
/// asked again: it says it within 25 ms, and starts what it resumes within 45 ms.
pub const OPENCODE_LOOK: Duration = Duration::from_secs(1);

/// How often a running command's output is read: OpenCode sends none by itself.
pub const OPENCODE_OUTPUT: Duration = Duration::from_millis(250);

/// How long closing a chat waits for OpenCode to end what is ccm's: less than `EXIT_AFTER_FLUSH` and `HOST_END`.
pub const OPENCODE_CLOSE: Duration = Duration::from_millis(2500);
