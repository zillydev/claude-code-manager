use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

use crate::chat::errors::{LastExit, LastExits};
use crate::chat::host::ChatHandle;
use crate::chat::HostKind;
use crate::program_status::{self, Osc, ProgramStatus};
use claude_code_manager_core::session::status::RUNNING_STALE_SECS;
use claude_code_manager_core::store::Provider;

/// Where a session's CLI will be started from: the program to run and the
/// PATH to run it with.
#[derive(Debug, Clone, PartialEq)]
pub struct Entrypoint {
    pub program: String,
    /// PATH for the child, when it must differ from the inherited one.
    pub path: Option<String>,
}

/// Directories to look in when `claude` is on neither PATH we can ask for —
/// the standard install locations. `~` is expanded against HOME.
const CLAUDE_FALLBACK_DIRS: &[&str] =
    &["~/.local/bin", "~/.claude/local", "/opt/homebrew/bin", "/usr/local/bin"];

/// The first directory of `path` (colon-separated) holding an executable
/// `name`. Pure — the PATH string is passed in, so this is testable without
/// touching the environment.
fn which_in(path: &str, name: &str) -> Option<std::path::PathBuf> {
    path.split(':').filter(|d| !d.is_empty()).find_map(|dir| {
        let p = std::path::Path::new(dir).join(name);
        is_executable(&p).then_some(p)
    })
}

pub(crate) fn is_executable(p: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|md| md.is_file() && md.permissions().mode() & 0o111 != 0)
}

/// Resolve how to start claude, and with what PATH: the user's `claude-tracked` wrapper when present, else [`find_claude`].
pub(crate) fn resolve_entrypoint() -> Result<Entrypoint, String> {
    // The user's own wrapper, if present, wins — it execs claude after adding
    // window-tracking env (see the claude-tracked script).
    if let Some(home) = std::env::var_os("HOME") {
        let wrapper = std::path::Path::new(&home).join(".local/bin/claude-tracked");
        if wrapper.is_file() {
            return Ok(Entrypoint {
                program: wrapper.to_string_lossy().into_owned(),
                path: login_path(),
            });
        }
    }

    find_claude()
}

/// The real `claude` executable and the PATH it needs, never the `claude-tracked` wrapper.
pub(crate) fn find_claude() -> Result<Entrypoint, String> {
    find_program("claude", CLAUDE_FALLBACK_DIRS).ok_or_else(|| {
        format!(
            "couldn't find the `claude` executable.\r\n\
             Looked on your login-shell PATH, your interactive shell PATH, and in {}.\r\n\
             If claude is installed elsewhere, add its directory to PATH in ~/.zprofile \
             (a GUI app can't see ~/.zshrc), then relaunch the app.",
            CLAUDE_FALLBACK_DIRS.join(", ")
        )
    })
}

/// A CLI's executable and the PATH it needs.
///
/// A GUI app inherits launchd's minimal PATH, so ccm asks a LOGIN shell for the
/// real one (see [`login_path`]). That misses a common case: `zsh -lc` reads
/// `.zprofile` but NOT `.zshrc`, and `.zshrc` is exactly where native
/// installers, nvm, fnm and asdf put their PATH.
///
/// So: try the login PATH, then an INTERACTIVE login shell's PATH (which does
/// read `.zshrc`), then the standard install directories. Whichever wins also
/// supplies the child's PATH, so the CLI's own subprocesses resolve too.
pub(crate) fn find_program(name: &str, fallback_dirs: &[&str]) -> Option<Entrypoint> {
    for path in [login_path(), interactive_path()].into_iter().flatten() {
        if which_in(&path, name).is_some() {
            return Some(Entrypoint { program: name.into(), path: Some(path) });
        }
    }
    let home = std::env::var("HOME").unwrap_or_default();
    fallback_dirs.iter().find_map(|dir| {
        let dir = dir.replacen('~', &home, 1);
        let found = which_in(&dir, name)?;
        // Put its directory on PATH too, so anything it shells out to from the same install resolves.
        let base = login_path().unwrap_or_else(|| "/usr/bin:/bin".into());
        Some(Entrypoint { program: found.to_string_lossy().into_owned(), path: Some(format!("{dir}:{base}")) })
    })
}

/// The args after the claude entrypoint: bypass-permissions (matching the user's
/// alias) + either start a fresh session (`--session-id`, for a new session) or
/// resume an existing one (`--resume`). Pure.
fn claude_args(session_id: &str, fresh: bool) -> Vec<String> {
    let flag = if fresh { "--session-id" } else { "--resume" };
    vec!["--dangerously-skip-permissions".into(), flag.into(), session_id.into()]
}

/// What the agent copy says where a Claude Code terminal would have started without a stand-in.
const NO_STAND_IN: &str =
    "The agent copy starts Claude Code only with CM_CLAUDE_BIN and a sandbox, or in the real-claude lane (scripts/agent-app.sh --real-claude)";

/// The program the agent copy's terminal runs in place of claude, when `CM_CLAUDE_BIN` names one: a proof
/// can then open the Terminal tab. Ignored outside the agent copy.
pub fn agent_stand_in(agent: bool, bin: Option<&str>) -> Option<String> {
    let bin = bin.map(str::trim).filter(|b| !b.is_empty())?;
    agent.then(|| bin.to_string())
}

/// What the copy may start as Claude Code: only `CM_CLAUDE_BIN`, only on a sandbox (`claude_sandbox()`). `Ok(None)`
/// outside the copy, where claude resolves as usual. Pure.
pub fn copy_claude_program(agent: bool, bin: Option<&str>, sandbox: Result<Option<PathBuf>, String>) -> Result<Option<String>, String> {
    match agent_stand_in(agent, bin) {
        Some(program) => match sandbox {
            Ok(Some(_)) => Ok(Some(program)),
            Ok(None) => Err(format!("The agent copy can't start {program}: it has no Claude sandbox")),
            Err(why) => Err(format!("The agent copy can't start {program}: {why}")),
        },
        None if agent => Err(NO_STAND_IN.into()),
        None => Ok(None),
    }
}

/// What a Claude Code terminal or chat host starts: in the agent copy its stand-in on a sandbox, else claude.
pub(crate) fn terminal_entry() -> Result<Entrypoint, String> {
    let bin = std::env::var("CM_CLAUDE_BIN").ok();
    match copy_claude_program(crate::agent_bridge::enabled(), bin.as_deref(), crate::agent_bridge::claude_sandbox())? {
        Some(program) => Ok(Entrypoint { program, path: None }),
        None => resolve_entrypoint(),
    }
}

/// What to run in a terminal: its argv, PATH and the environment it changes.
pub struct Launch {
    pub argv: Vec<String>,
    pub path: Option<String>,
    pub env: Vec<(String, String)>,
    pub env_remove: Vec<String>,
    /// The `--log-file` a fresh `agy` writes, which says which conversation it started.
    pub log_file: Option<PathBuf>,
}

/// Claude Code from `entry` with `args`, in the environment the user chose in Settings: what a terminal and a
/// chat host have in common.
pub fn claude_launch(entry: Entrypoint, args: Vec<String>) -> Launch {
    let mut argv = vec![entry.program];
    argv.extend(args);
    let mut env: Vec<(String, String)> =
        session_env(&crate::config::load()).into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    // The root the copy judged, resolved: what the child would make of the inherited value can differ.
    if let Ok(Some(root)) = crate::agent_bridge::claude_sandbox() {
        env.push(("CLAUDE_CONFIG_DIR".into(), root.to_string_lossy().into_owned()));
    }
    Launch { argv, path: entry.path, env, env_remove: Vec::new(), log_file: None }
}

/// A terminal's `claude --session-id` (fresh) or `--resume` for `session_id`.
pub fn terminal_launch(session_id: &str, fresh: bool) -> Result<Launch, String> {
    Ok(claude_launch(terminal_entry()?, claude_args(session_id, fresh)))
}

/// The user's real login PATH. A GUI app launched from Finder/Dock inherits
/// launchd's minimal PATH (`/usr/bin:/bin:/usr/sbin:/sbin`), which omits
/// `/opt/homebrew/bin` etc. — so the spawned `claude` (and the wrapper's
/// `yabai`/`jq`) isn't found, even though the same app launched from a terminal
/// works. Reconstruct PATH from a login shell once and apply it to spawned
/// terminals. `-l` sources the login profile (where Homebrew's `shellenv` lives)
/// but not the interactive rc, avoiding interactive-only hangs. Cached; `None`
/// (leave the inherited PATH alone) if capture fails or isn't a Unix shell.
pub(crate) fn login_path() -> Option<String> {
    static CACHE: OnceLock<Option<String>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_string());
            // A \x01 sentinel brackets the value so any login-profile chatter on
            // stdout is ignored; printf's octal escape emits the raw byte.
            let out = std::process::Command::new(shell)
                .args(["-lc", r#"printf '\001%s\001' "$PATH""#])
                .output()
                .ok()?;
            let s = String::from_utf8_lossy(&out.stdout);
            let path = s.split('\u{1}').nth(1)?.to_string();
            (!path.is_empty()).then_some(path)
        })
        .clone()
}

/// The PATH an INTERACTIVE login shell sees — the one that includes whatever
/// `.zshrc`/`.bashrc` adds (nvm, fnm, asdf, Claude Code's native installer).
/// Only consulted when the login PATH has no match, because an interactive
/// rc can print prompts or block; a 3s deadline caps that. Cached.
fn interactive_path() -> Option<String> {
    static CACHE: OnceLock<Option<String>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_string());
            let mut child = std::process::Command::new(shell)
                .args(["-ilc", r#"printf '\001%s\001' "$PATH""#])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .ok()?;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if std::time::Instant::now() < deadline => {
                        std::thread::sleep(std::time::Duration::from_millis(50));
                    }
                    // A hung interactive rc must not hang the app.
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return None;
                    }
                }
            }
            let out = child.wait_with_output().ok()?;
            let s = String::from_utf8_lossy(&out.stdout);
            let path = s.split('\u{1}').nth(1)?.to_string();
            (!path.is_empty()).then_some(path)
        })
        .clone()
}

#[derive(Debug, PartialEq, Eq)]
pub enum OpenDecision {
    Spawn,
    Reuse,
    Busy,
}

/// Given a session's current host (owner window and kind) and the window asking for a host of
/// `kind`: spawn if free, reuse if the caller already hosts that kind, else refuse.
pub fn open_decision(existing: Option<(&str, HostKind)>, requester: &str, kind: HostKind) -> OpenDecision {
    match existing {
        None => OpenDecision::Spawn,
        Some((o, k)) if o == requester && k == kind => OpenDecision::Reuse,
        Some(_) => OpenDecision::Busy,
    }
}

/// The id a `+ New` agy terminal runs under until `agy` names its conversation on the first prompt.
pub fn is_pending(session_id: &str) -> bool {
    session_id.starts_with("pending:")
}

/// A live PTY: master (resize), writer (input), child (kill), and the window
/// label that owns it. Keyed by `pty_key`, which never changes; the session it
/// runs can (a pending `agy` binds to its conversation).
pub struct PtyHandle {
    pty_key: String,
    session_id: String,
    /// The reader's copy of `session_id`, for the exit it reports. Lock order: `TerminalState` first.
    shared_session_id: Arc<Mutex<String>>,
    /// The `pending:<nonce>` it was started under, so a close by that id still finds it after the bind.
    pending_id: Option<String>,
    provider: Provider,
    /// A fresh `agy`'s `--log-file`, removed once the process is reaped.
    log_file: Option<PathBuf>,
    /// Stops the bind watch of a pending `agy`.
    bind_stop: Arc<AtomicBool>,
    master: Box<dyn MasterPty + Send>,
    /// Shared with the reader, which answers claude's terminal probes on it.
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    child: Box<dyn Child + Send + Sync>,
    owner: String,
    /// Epoch seconds the CLI last produced output that was its own doing (a
    /// `BUSY_MIN_BYTES` burst not caused by user input). Stamped by the reader.
    last_busy: Arc<AtomicI64>,
    /// Epoch seconds of the user's last keystroke or resize on this PTY, so the
    /// reader can tell an echo repaint from the CLI actually saying something.
    last_input: Arc<AtomicI64>,
    /// Epoch seconds of the user's last Esc / Ctrl-C — the keystroke Claude
    /// Code defines as "stop". Esc before the first token leaves no trace in
    /// the session file; this is the only witness.
    last_interrupt: Arc<AtomicI64>,
    /// Epoch seconds of the first Enter, after which a pending `agy` has a conversation to bind to.
    first_enter: Arc<AtomicI64>,
    /// The CLI's own state report (`OSC 7501`), once it has sent one.
    program: Arc<Mutex<Option<ProgramStatus>>>,
    cwd: String,
    /// Epoch seconds of the spawn.
    started_at: i64,
}

/// Whatever runs a session's CLI: a terminal for either provider, or a Claude Code chat host. One per
/// session, app-wide, pooled under a key of its own per spawn.
pub enum Host {
    Pty(PtyHandle),
    Chat(ChatHandle),
}

impl Host {
    pub fn key(&self) -> &str {
        match self {
            Host::Pty(h) => &h.pty_key,
            Host::Chat(h) => h.key(),
        }
    }
    pub fn session_id(&self) -> &str {
        match self {
            Host::Pty(h) => &h.session_id,
            Host::Chat(h) => h.session_id(),
        }
    }
    pub fn owner(&self) -> &str {
        match self {
            Host::Pty(h) => &h.owner,
            Host::Chat(h) => h.owner(),
        }
    }
    pub fn kind(&self) -> HostKind {
        match self {
            Host::Pty(_) => HostKind::Terminal,
            Host::Chat(_) => HostKind::Chat,
        }
    }
    pub fn provider(&self) -> Provider {
        match self {
            Host::Pty(h) => h.provider,
            Host::Chat(_) => Provider::Claude,
        }
    }
    fn hosted(&self) -> Hosted {
        let (last_busy_at, last_interrupt_at, program, cwd, started_at) = match self {
            Host::Pty(h) => (
                h.last_busy.load(Ordering::Relaxed),
                h.last_interrupt.load(Ordering::Relaxed),
                h.program.lock().ok().and_then(|p| p.clone()),
                h.cwd.clone(),
                h.started_at,
            ),
            // Claude reports a chat host's state exactly, so no output volume stands in for it.
            Host::Chat(h) => (0, h.last_interrupt(), h.status(), h.cwd().to_string(), h.started_at()),
        };
        Hosted {
            session_id: self.session_id().to_string(),
            provider: self.provider(),
            owner: self.owner().to_string(),
            kind: self.kind(),
            last_busy_at,
            last_interrupt_at,
            program,
            cwd,
            started_at,
        }
    }
}

/// One session ccm is running, for the poller.
pub struct Hosted {
    pub session_id: String,
    pub provider: Provider,
    pub owner: String,
    pub kind: HostKind,
    /// Epoch seconds of the last substantial burst of CLI-authored output.
    pub last_busy_at: i64,
    /// Epoch seconds of the user's last interrupt keystroke (0 if none).
    pub last_interrupt_at: i64,
    /// What the CLI last said it is doing, when its version reports it.
    pub program: Option<ProgramStatus>,
    pub cwd: String,
    pub started_at: i64,
}

/// Bytes within a second that mean "claude is working", not "the TUI twitched".
///
/// A parked TUI is not silent: it repaints its footer now and then, measured at
/// 42 and 79 bytes, twice in 75 seconds of sitting at the prompt. Treating any
/// output as work therefore left a session parked on a question reading as busy
/// forever. Working output is an order of magnitude bigger — a spinner with a
/// ticking elapsed counter, plus streamed text — so volume, not mere presence,
/// is what separates them. 256 leaves ~3x headroom over the loudest idle
/// repaint and ~4x under the quietest working second.
pub const BUSY_MIN_BYTES: usize = 256;

/// Output within this window after a keystroke or resize is the TUI answering
/// the user (echo, a question card repaint), not claude working.
pub const INPUT_ECHO_SECS: i64 = 2;

/// Rolling per-second byte count behind the busy stamp: a burst split across
/// several reads still counts as one, since reads arrive in chunks of whatever
/// the kernel had, not in tidy seconds.
struct BusyWindow {
    second: i64,
    bytes: usize,
}

impl BusyWindow {
    fn new(now: i64) -> Self {
        BusyWindow { second: now, bytes: 0 }
    }

    /// Feed one read. True once this second's output looks like claude working:
    /// loud enough to be more than a footer twitch, and not an echo of input.
    fn feed(&mut self, now: i64, n: usize, last_input: i64) -> bool {
        if now.saturating_sub(last_input) < INPUT_ECHO_SECS {
            return false; // the user caused this repaint, whatever its size
        }
        if now != self.second {
            *self = BusyWindow::new(now);
        }
        self.bytes += n;
        self.bytes >= BUSY_MIN_BYTES
    }
}

/// A bare Esc or Ctrl-C. xterm.js delivers each key event as one write, so
/// an arrow key (`ESC [ A`) or Alt-chord (`ESC x`) never matches.
pub fn is_interrupt_keystroke(data: &[u8]) -> bool {
    data == b"\x1b" || data == b"\x03"
}

pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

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

/// How binding a PTY to the conversation it turned out to run went.
#[derive(Debug, PartialEq, Eq)]
pub enum Rekey {
    Bound { old: String, owner: String },
    /// Another host already runs the conversation this one turned out to be.
    Conflict { old: String, owner: String, existing_owner: String },
    Unchanged,
}

#[derive(Default)]
pub struct TerminalState {
    hosts: HashMap<String, Host>,
    /// Current session id → its host's key, one to one.
    session_to_key: HashMap<String, String>,
    /// Sessions whose host is being stopped and has not finished exiting, with its kind: neither free to
    /// reopen nor running.
    tearing_down: BTreeMap<String, HostKind>,
    /// When each recently torn-down host went away: its CLI is gone, whatever the file's age says.
    exited: HashMap<String, i64>,
    /// How each session's chat host last ended by itself, for the app's run.
    last_exits: LastExits,
}

impl TerminalState {
    fn host(&self, session_id: &str) -> Option<&Host> {
        self.hosts.get(self.session_to_key.get(session_id)?)
    }
    pub fn owner(&self, session_id: &str) -> Option<&str> {
        self.host(session_id).map(Host::owner)
    }
    /// The session's host as `(owning window, kind)`.
    pub fn occupant(&self, session_id: &str) -> Option<(&str, HostKind)> {
        self.host(session_id).map(|h| (h.owner(), h.kind()))
    }
    pub fn chat(&self, session_id: &str) -> Option<&ChatHandle> {
        match self.host(session_id) {
            Some(Host::Chat(h)) => Some(h),
            _ => None,
        }
    }
    pub fn chat_mut(&mut self, session_id: &str) -> Option<&mut ChatHandle> {
        match self.hosts.get_mut(self.session_to_key.get(session_id)?) {
            Some(Host::Chat(h)) => Some(h),
            _ => None,
        }
    }
    /// A chat host by its pool key, which a later spawn for the same session never reuses.
    pub fn chat_by_key(&self, key: &str) -> Option<&ChatHandle> {
        match self.hosts.get(key) {
            Some(Host::Chat(h)) => Some(h),
            _ => None,
        }
    }
    pub fn key_of(&self, session_id: &str) -> Option<&str> {
        self.session_to_key.get(session_id).map(String::as_str)
    }
    /// The kind of host the session is waiting on to finish exiting, if any.
    pub fn closing(&self, session_id: &str) -> Option<HostKind> {
        self.tearing_down.get(session_id).copied()
    }
    pub fn tearing_down(&self) -> BTreeSet<String> {
        self.tearing_down.keys().cloned().collect()
    }
    /// Every live host — the app's own answer to "where is this session running", used to attribute
    /// published status entries to a macOS window.
    pub fn hosted(&self) -> Vec<Hosted> {
        self.hosts.values().map(Host::hosted).collect()
    }
    /// Pending `agy` PTYs started in `cwd`: `(key, log file, spawn time)`.
    pub fn pending_agy_in(&self, cwd: &str) -> Vec<(String, Option<PathBuf>, i64)> {
        self.hosts
            .values()
            .filter_map(|h| match h {
                Host::Pty(p) if p.provider == Provider::Agy && is_pending(&p.session_id) && p.cwd == cwd => {
                    Some((p.pty_key.clone(), p.log_file.clone(), p.started_at))
                }
                _ => None,
            })
            .collect()
    }
    pub fn insert(&mut self, host: Host) {
        if let Host::Chat(h) = &host {
            h.mark_pooled();
        }
        self.exited.remove(host.session_id());
        self.last_exits.clear(host.session_id());
        self.session_to_key.insert(host.session_id().to_string(), host.key().to_string());
        self.hosts.insert(host.key().to_string(), host);
    }
    /// A chat host (`key`) that ended by itself, until a host for its session starts again. A newer host already
    /// holding the session (spawned while the old one's pipes drained) makes it old news.
    pub fn record_exit(&mut self, session_id: &str, key: &str, exit: LastExit) {
        if self.key_of(session_id).is_some_and(|k| k != key) {
            return;
        }
        self.last_exits.record(session_id, exit);
    }
    /// The session's kept exit, when window `owner` hosted it.
    pub fn last_exit(&self, session_id: &str, owner: &str) -> Option<LastExit> {
        self.last_exits.for_window(session_id, owner)
    }
    /// Sessions whose host went away within `RUNNING_STALE_SECS`, with when. Older exits are
    /// dropped: by then the staleness backstop alone stops them reading as running.
    pub fn exits(&mut self, now: i64) -> BTreeMap<String, i64> {
        self.exited.retain(|_, at| now - *at < RUNNING_STALE_SECS);
        self.exited.iter().map(|(id, at)| (id.clone(), *at)).collect()
    }
    /// The host a close names: by key, else by the session it runs, else by the pending id it started under.
    pub fn resolve(&self, key: Option<&str>, session_id: Option<&str>) -> Option<String> {
        if let Some(k) = key.filter(|k| self.hosts.contains_key(*k)) {
            return Some(k.to_string());
        }
        let sid = session_id?;
        self.session_to_key.get(sid).cloned().or_else(|| {
            self.hosts.values().find_map(|h| match h {
                Host::Pty(p) if p.pending_id.as_deref() == Some(sid) => Some(p.pty_key.clone()),
                _ => None,
            })
        })
    }
    /// Take a host out of the pool for stopping: its session is tearing down until [`Self::released`].
    pub fn take(&mut self, key: &str) -> Option<Host> {
        let h = self.hosts.remove(key)?;
        if let Host::Pty(p) = &h {
            p.bind_stop.store(true, Ordering::Relaxed);
        }
        let sid = h.session_id().to_string();
        if self.session_to_key.get(&sid).map(String::as_str) == Some(key) {
            self.session_to_key.remove(&sid);
        }
        if !is_pending(&sid) {
            self.exited.insert(sid.clone(), now_secs());
        }
        self.tearing_down.insert(sid, h.kind());
        Some(h)
    }
    /// Every host a window owns (window-close cleanup).
    pub fn take_window(&mut self, label: &str) -> Vec<Host> {
        let keys: Vec<String> = self.hosts.values().filter(|h| h.owner() == label).map(|h| h.key().to_string()).collect();
        keys.iter().filter_map(|k| self.take(k)).collect()
    }
    /// Every host (app exit).
    pub fn take_all(&mut self) -> Vec<Host> {
        let keys: Vec<String> = self.hosts.keys().cloned().collect();
        keys.iter().filter_map(|k| self.take(k)).collect()
    }
    fn released(&mut self, session_id: &str) {
        self.tearing_down.remove(session_id);
    }
    pub fn write(&mut self, pty_key: &str, data: &[u8]) -> std::io::Result<()> {
        if let Some(Host::Pty(h)) = self.hosts.get_mut(pty_key) {
            let now = now_secs();
            h.last_input.store(now, Ordering::Relaxed);
            if is_interrupt_keystroke(data) {
                h.last_interrupt.store(now, Ordering::Relaxed);
            }
            if data.contains(&b'\r') {
                let _ = h.first_enter.compare_exchange(0, now, Ordering::Relaxed, Ordering::Relaxed);
            }
            let mut w = h.writer.lock().map_err(|e| std::io::Error::other(e.to_string()))?;
            w.write_all(data)?;
            w.flush()?;
        }
        Ok(())
    }
    pub fn resize(&self, pty_key: &str, rows: u16, cols: u16) {
        if let Some(Host::Pty(h)) = self.hosts.get(pty_key) {
            // A resize triggers a full repaint; that burst is the user's doing.
            h.last_input.store(now_secs(), Ordering::Relaxed);
            let _ = h.master.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
        }
    }
    /// Point PTY `pty_key` at session `new_id`, unless another host already runs that session.
    pub fn rekey(&mut self, pty_key: &str, new_id: &str) -> Rekey {
        let Some(Host::Pty(h)) = self.hosts.get(pty_key) else { return Rekey::Unchanged };
        if h.session_id == new_id {
            return Rekey::Unchanged;
        }
        if let Some(other) = self.session_to_key.get(new_id).filter(|k| k.as_str() != pty_key) {
            let existing_owner = self.hosts.get(other).map(|o| o.owner().to_string()).unwrap_or_default();
            return Rekey::Conflict { old: h.session_id.clone(), owner: h.owner.clone(), existing_owner };
        }
        let Some(Host::Pty(h)) = self.hosts.get_mut(pty_key) else { return Rekey::Unchanged };
        let old = std::mem::replace(&mut h.session_id, new_id.to_string());
        if let Ok(mut shared) = h.shared_session_id.lock() {
            new_id.clone_into(&mut shared);
        }
        let owner = h.owner.clone();
        self.session_to_key.remove(&old);
        self.session_to_key.insert(new_id.to_string(), pty_key.to_string());
        self.exited.remove(new_id);
        Rekey::Bound { old, owner }
    }
}

/// Wakes the poller ahead of its 3 s tick: a spawn, a bind, a state report or an exit changes a row now.
pub struct PollerWake(Mutex<Sender<()>>);

impl PollerWake {
    pub fn new() -> (PollerWake, Receiver<()>) {
        let (tx, rx) = std::sync::mpsc::channel();
        (PollerWake(Mutex::new(tx)), rx)
    }

    /// Block until a wake or `tick`, then let a burst of wakes settle into one poll.
    pub fn wait(rx: &Receiver<()>, tick: Duration) {
        match rx.recv_timeout(tick) {
            Ok(()) => {
                std::thread::sleep(Duration::from_millis(50));
                while rx.try_recv().is_ok() {}
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => std::thread::sleep(tick),
        }
    }
}

pub fn wake_poller(app: &AppHandle) {
    if let Some(w) = app.try_state::<PollerWake>() {
        if let Ok(tx) = w.0.lock() {
            let _ = tx.send(());
        }
    }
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

/// Environment the user chose in Settings for every Claude Code session the app starts. Only adds: a variable
/// inherited from a terminal launch stays as it was when the setting is off.
pub(crate) fn session_env(cfg: &crate::config::Config) -> Vec<(&'static str, &'static str)> {
    let mut env = Vec::new();
    if cfg.sessions.even_more_dangerously_skip_permissions {
        env.push(("CLAUDE_CODE_EVEN_MORE_DANGEROUSLY_SKIP_PERMISSIONS", "1"));
    }
    env
}

/// One terminal to start: which window, under what key, for which session, and what to run.
pub struct Spawn {
    pub label: String,
    pub pty_key: String,
    pub session_id: String,
    pub provider: Provider,
    pub cwd: String,
    pub rows: u16,
    pub cols: u16,
    pub launch: Launch,
}

/// Spawn a CLI under a PTY; stream its output to the window as base64 `terminal-output` events; emit
/// `terminal-exit` on EOF, and release the session if the process ended on its own.
pub fn spawn_terminal(app: AppHandle, spec: Spawn) -> std::io::Result<PtyHandle> {
    let Spawn { label, pty_key, session_id, provider, cwd, rows, cols, launch } = spec;
    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })
        .map_err(|e| std::io::Error::other(e.to_string()))?;

    let mut cmd = CommandBuilder::new(&launch.argv[0]);
    for a in &launch.argv[1..] {
        cmd.arg(a);
    }
    cmd.cwd(&cwd);
    // Repair PATH for Finder/Dock launches (see `find_program`); overrides
    // only PATH, leaving HOME and the rest of the inherited env intact.
    if let Some(path) = &launch.path {
        cmd.env("PATH", path);
    }
    // Pin TERM/COLORTERM to the frontend emulator (xterm.js). A Finder/Dock launch
    // inherits neither, so CLIs fall back to little/no color; xterm-256color
    // terminfo is universally present and xterm.js renders 24-bit truecolor.
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    for k in &launch.env_remove {
        cmd.env_remove(k);
    }
    for (k, v) in &launch.env {
        cmd.env(k, v);
    }

    let started_at = now_secs();
    let child =
        pair.slave.spawn_command(cmd).map_err(|e| std::io::Error::other(e.to_string()))?;
    drop(pair.slave);

    let mut reader =
        pair.master.try_clone_reader().map_err(|e| std::io::Error::other(e.to_string()))?;
    let writer = pair.master.take_writer().map_err(|e| std::io::Error::other(e.to_string()))?;
    let writer = Arc::new(Mutex::new(writer));

    let owner = label.clone();
    // The TUI repaints both when the CLI talks and when the user pokes it, so
    // work = a loud burst NOT attributable to recent input (see BusyWindow).
    let last_busy = Arc::new(AtomicI64::new(0));
    // Spawn counts as input: the boot paint answers the user opening the tab.
    let last_input = Arc::new(AtomicI64::new(now_secs()));
    let last_interrupt = Arc::new(AtomicI64::new(0));
    let stamp = Arc::clone(&last_busy);
    let input_at = Arc::clone(&last_input);
    let program = Arc::new(Mutex::new(None));
    let reported = Arc::clone(&program);
    let replies = Arc::clone(&writer);
    let shared_session_id = Arc::new(Mutex::new(session_id.clone()));
    let exiting_id = Arc::clone(&shared_session_id);
    let key = pty_key.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        let mut window = BusyWindow::new(now_secs());
        let mut scanner = program_status::Scanner::default();
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let now = now_secs();
                    if window.feed(now, n, input_at.load(Ordering::Relaxed)) {
                        stamp.store(now, Ordering::Relaxed);
                    }
                    for osc in scanner.feed(&buf[..n]) {
                        match osc {
                            Osc::Probe => {
                                if let Ok(mut w) = replies.lock() {
                                    let _ = w.write_all(program_status::PROBE_REPLY);
                                    let _ = w.flush();
                                }
                            }
                            Osc::Report(r) => {
                                if let Ok(mut p) = reported.lock() {
                                    program_status::apply(&mut p, &r, now);
                                }
                                wake_poller(&app);
                            }
                        }
                    }
                    let data = base64::engine::general_purpose::STANDARD.encode(&buf[..n]);
                    let _ = app.emit_to(label.as_str(), "terminal-output", json!({ "ptyKey": key, "data": data }));
                }
            }
        }
        let sid = exiting_id.lock().map(|s| s.clone()).unwrap_or_default();
        let _ = app.emit_to(label.as_str(), "terminal-exit", json!({ "ptyKey": key, "sessionId": sid }));
        // Still pooled: the CLI exited on its own, so nothing else will reap it. A PTY a close took out of
        // the pool is reaped and released by that close.
        let own_exit = app
            .try_state::<Mutex<TerminalState>>()
            .and_then(|s| s.lock().ok().and_then(|mut g| g.take(&key)));
        if let Some(h) = own_exit {
            teardown(vec![h], Some(&app), Instant::now());
        }
    });

    let pending_id = is_pending(&session_id).then(|| session_id.clone());
    Ok(PtyHandle {
        pty_key,
        session_id,
        shared_session_id,
        pending_id,
        provider,
        log_file: launch.log_file,
        bind_stop: Arc::new(AtomicBool::new(false)),
        master: pair.master,
        writer,
        child,
        owner,
        last_busy,
        last_input,
        last_interrupt,
        first_enter: Arc::new(AtomicI64::new(0)),
        program,
        cwd,
        started_at,
    })
}

impl PtyHandle {
    /// What a pending `agy`'s bind watch reads: its log, its first Enter, and when to stop.
    pub fn bind_inputs(&self) -> (Option<PathBuf>, Arc<AtomicI64>, Arc<AtomicBool>) {
        (self.log_file.clone(), Arc::clone(&self.first_enter), Arc::clone(&self.bind_stop))
    }
    pub fn started_at(&self) -> i64 {
        self.started_at
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use claude_code_manager_core::session::status::BUSY_QUIET_SECS;

    #[test]
    fn claude_args_resume_vs_fresh() {
        assert_eq!(
            claude_args("abc-123", false),
            vec!["--dangerously-skip-permissions", "--resume", "abc-123"]
        );
        assert_eq!(
            claude_args("abc-123", true),
            vec!["--dangerously-skip-permissions", "--session-id", "abc-123"]
        );
    }

    #[test]
    fn session_env_sets_skip_permissions_only_when_chosen() {
        let mut cfg = crate::config::Config::default();
        assert!(session_env(&cfg).is_empty());
        cfg.sessions.even_more_dangerously_skip_permissions = true;
        assert_eq!(session_env(&cfg), vec![("CLAUDE_CODE_EVEN_MORE_DANGEROUSLY_SKIP_PERMISSIONS", "1")]);
    }

    #[test]
    fn the_copy_starts_claude_code_only_with_a_stand_in_and_a_sandbox() {
        let root = || Ok(Some(PathBuf::from("/sandbox")));
        let refused = || Err("its sandbox root overlaps the real /Users/x/.claude".to_string());
        assert_eq!(copy_claude_program(false, None, refused()), Ok(None), "outside the copy: claude as usual");
        assert_eq!(copy_claude_program(false, Some("/bin/x"), refused()), Ok(None), "outside the copy CM_CLAUDE_BIN is ignored");
        assert_eq!(copy_claude_program(true, Some(" /bin/x "), root()), Ok(Some("/bin/x".into())));
        assert_eq!(copy_claude_program(true, None, root()), Err(NO_STAND_IN.to_string()));
        assert_eq!(copy_claude_program(true, Some("  "), root()), Err(NO_STAND_IN.to_string()));
        let err = copy_claude_program(true, Some("/bin/x"), refused()).unwrap_err();
        assert!(err.contains("/bin/x") && err.contains("overlaps the real"), "{err}");
        assert!(copy_claude_program(true, Some("/bin/x"), Ok(None)).is_err(), "a copy with no sandbox");
        assert_eq!(
            NO_STAND_IN,
            "The agent copy starts Claude Code only with CM_CLAUDE_BIN and a sandbox, or in the real-claude lane (scripts/agent-app.sh --real-claude)"
        );
    }

    /// Re-run as a child in the agent copy: the stand-in gets the sandbox root that was judged, resolved, so a
    /// relative or linked `CLAUDE_CONFIG_DIR` cannot resolve elsewhere from the session's cwd.
    #[test]
    fn the_copys_claude_runs_on_the_root_it_was_judged_by() {
        const CHILD: &str = "CCM_TEST_LAUNCH_CHILD";
        if std::env::var_os(CHILD).is_some() {
            match terminal_launch("abc", true) {
                Ok(launch) => println!("argv={:?} env={:?}", launch.argv, launch.env),
                Err(e) => println!("refused={e}"),
            }
            return;
        }
        let tmp = std::env::temp_dir().join(format!("ccm-launch-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(tmp.join("sandbox")).unwrap();
        std::fs::create_dir_all(tmp.join("app")).unwrap();
        std::os::unix::fs::symlink(tmp.join("sandbox"), tmp.join("link")).unwrap();
        let run = |config_dir: &std::path::Path| {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "terminal::tests::the_copys_claude_runs_on_the_root_it_was_judged_by", "--nocapture"])
                .env(CHILD, "1")
                .env("CM_AGENT", "1")
                .env("CM_CLAUDE_BIN", "/bin/echo")
                .env("CLAUDE_CONFIG_DIR", config_dir)
                .env("CLAUDE_CODE_MANAGER_CONFIG_DIR", tmp.join("app"))
                .current_dir(&tmp)
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let linked = run(&tmp.join("link"));
        let root = tmp.join("sandbox").canonicalize().unwrap();
        assert!(linked.contains("argv=[\"/bin/echo\""), "{linked}");
        assert!(linked.contains(&format!("(\"CLAUDE_CONFIG_DIR\", {:?})", root.display().to_string())), "{linked}");
        let relative = run(std::path::Path::new("sandbox"));
        assert!(relative.contains("refused=") && relative.contains("not an absolute path"), "{relative}");
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn a_terminal_launch_is_program_then_args() {
        // Skips where claude isn't installed at all (CI) — resolution is
        // covered by `which_in_*` below, which needs no real claude.
        if let Ok(launch) = terminal_launch("xyz", true) {
            let v = launch.argv;
            assert!(!v[0].is_empty(), "resolved a claude entrypoint");
            assert_eq!(&v[1..], &["--dangerously-skip-permissions", "--session-id", "xyz"]);
        }
    }

    #[test]
    fn which_in_finds_only_executables_in_order() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("cm-which-{}", std::process::id()));
        let (a, b) = (base.join("a"), base.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        // A non-executable file in the FIRST dir must be ignored, so the
        // executable in the second wins — a mode bit, not just a name match.
        std::fs::write(a.join("claude"), "not executable").unwrap();
        let real = b.join("claude");
        std::fs::write(&real, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o755)).unwrap();

        let path = format!("{}:{}", a.display(), b.display());
        assert_eq!(which_in(&path, "claude"), Some(real.clone()));
        assert_eq!(which_in(&path, "nope"), None);
        // Empty segments (a trailing colon) must not resolve to the cwd.
        assert_eq!(which_in(":", "claude"), None);

        std::fs::set_permissions(a.join("claude"), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(which_in(&path, "claude"), Some(a.join("claude")), "first match wins");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn missing_claude_reports_where_it_looked() {
        // The message has to be actionable in the terminal pane: a bare
        // "No such file or directory (os error 2)" told a user nothing.
        let msg = super::resolve_entrypoint()
            .err()
            .unwrap_or_else(|| "couldn't find the `claude` executable. Looked ... in ~/.local/bin".into());
        assert!(msg.contains("claude"));
        assert!(msg.contains("~/.local/bin"), "names the directories it searched");
    }

    #[test]
    fn open_decision_spawn_reuse_busy() {
        use HostKind::{Chat, Terminal};
        assert_eq!(open_decision(None, "main", Terminal), OpenDecision::Spawn);
        assert_eq!(open_decision(None, "main", Chat), OpenDecision::Spawn);
        assert_eq!(open_decision(Some(("main", Terminal)), "main", Terminal), OpenDecision::Reuse);
        assert_eq!(open_decision(Some(("main", Chat)), "main", Chat), OpenDecision::Reuse);
        assert_eq!(open_decision(Some(("main", Terminal)), "win-1", Terminal), OpenDecision::Busy);
        assert_eq!(open_decision(Some(("main", Chat)), "win-1", Chat), OpenDecision::Busy);
        // One host per session: the other kind is busy even in the window that hosts it.
        assert_eq!(open_decision(Some(("main", Chat)), "main", Terminal), OpenDecision::Busy);
        assert_eq!(open_decision(Some(("main", Terminal)), "main", Chat), OpenDecision::Busy);
    }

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

    /// Per-second byte counts measured off a real `claude` TUI under a PTY.
    /// A turn is bursty — kilobyte repaints separated by seconds of silence —
    /// and once it ends the TUI only repaints its footer, twice in 75 seconds.
    const WORKING_TRACE: &[usize] = &[81, 2618, 0, 0, 1374, 264, 120, 1950, 0, 0, 1024, 1457];
    const IDLE_TRACE: &[usize] = &[0, 0, 0, 42, 0, 79, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    /// Seconds at which a trace would stamp the session busy. `inputs` are the
    /// seconds the user typed (or resized) — output near them is echo.
    fn busy_seconds(trace: &[usize], from: i64, inputs: &[i64]) -> Vec<i64> {
        let mut w = BusyWindow::new(from);
        (0..trace.len() as i64)
            .filter(|i| {
                let now = from + i;
                let last_input = inputs.iter().copied().filter(|t| *t <= now).max().unwrap_or(i64::MIN);
                trace[*i as usize] > 0 && w.feed(now, trace[*i as usize], last_input)
            })
            .map(|i| from + i)
            .collect()
    }

    #[test]
    fn an_idle_tui_never_looks_busy() {
        assert!(busy_seconds(IDLE_TRACE, 0, &[]).is_empty(), "a footer repaint read as work");
        // Worst case: a whole idle stretch arriving inside one second.
        let total: usize = IDLE_TRACE.iter().sum();
        assert!(!BusyWindow::new(0).feed(0, total, i64::MIN), "{total}B of idle repaints read as work");
    }

    #[test]
    fn a_working_tui_stays_busy_across_its_silent_gaps() {
        let busy = busy_seconds(WORKING_TRACE, 0, &[]);
        assert!(!busy.is_empty(), "a whole turn went unnoticed");
        // Not every working second crosses the bar (that 120B repaint doesn't);
        // what matters is that no gap between stamps outlasts the hold, or the
        // indicator would blink out mid-turn.
        let longest = busy.windows(2).map(|w| w[1] - w[0]).max().unwrap_or(0);
        assert!(longest < BUSY_QUIET_SECS, "{longest}s between stamps drops the dot mid-turn");
        // And the turn's end is what clears it, within the hold.
        assert_eq!(*busy.last().unwrap(), 11);
    }

    #[test]
    fn a_burst_split_across_reads_still_counts() {
        let mut w = BusyWindow::new(7);
        // 1kB arriving as four reads inside one second: reads are chunks, not seconds.
        let quiet = i64::MIN;
        assert!(w.feed(7, 64, quiet) || w.feed(7, 64, quiet) || w.feed(7, 64, quiet) || w.feed(7, 64, quiet));
        // …and the count does not leak into the next second.
        assert!(!w.feed(8, 79, quiet));
    }

    #[test]
    fn toggling_a_parked_question_never_looks_like_work() {
        // Arrow keys through an AskUserQuestion card: every kilobyte repaint
        // lands the same second as the keystroke that caused it. However long
        // the user browses the options, claude is still just waiting.
        let inputs: Vec<i64> = (0..30).step_by(2).collect();
        let mut trace = [0usize; 30];
        for t in inputs.iter() {
            trace[*t as usize] = 1500;
        }
        assert!(busy_seconds(&trace, 0, &inputs).is_empty(), "an echo repaint read as work");
    }

    #[test]
    fn answering_a_question_reads_as_work_once_the_echo_window_passes() {
        // Enter at t=0, claude streams from t=0 on. The first INPUT_ECHO_SECS
        // are indistinguishable from echo; everything after must count.
        let trace = [1500usize; 10];
        let busy = busy_seconds(&trace, 0, &[0]);
        assert_eq!(busy.first().copied(), Some(INPUT_ECHO_SECS), "work never attributed to claude");
        // The gap until then stays within the hold, so the dot never drops.
        const { assert!(INPUT_ECHO_SECS < BUSY_QUIET_SECS) }
    }

    /// A pooled PTY running `script` under `sh`, as `spawn_terminal` would host it.
    fn hosted_sh(key: &str, session_id: &str, provider: Provider, script: &str) -> PtyHandle {
        let pair = native_pty_system().openpty(PtySize { rows: 24, cols: 80, pixel_width: 0, pixel_height: 0 }).unwrap();
        let mut cmd = CommandBuilder::new("sh");
        cmd.args(["-c", script]);
        let child = pair.slave.spawn_command(cmd).unwrap();
        drop(pair.slave);
        let writer = Arc::new(Mutex::new(pair.master.take_writer().unwrap()));
        PtyHandle {
            pty_key: key.into(),
            session_id: session_id.into(),
            shared_session_id: Arc::new(Mutex::new(session_id.into())),
            pending_id: is_pending(session_id).then(|| session_id.to_string()),
            provider,
            log_file: None,
            bind_stop: Arc::new(AtomicBool::new(false)),
            master: pair.master,
            writer,
            child,
            owner: "main".into(),
            last_busy: Arc::new(AtomicI64::new(0)),
            last_input: Arc::new(AtomicI64::new(0)),
            last_interrupt: Arc::new(AtomicI64::new(0)),
            first_enter: Arc::new(AtomicI64::new(0)),
            program: Arc::new(Mutex::new(None)),
            cwd: "/work".into(),
            started_at: 0,
        }
    }

    const IDLE: &str = "sleep 300";

    #[test]
    fn a_pending_tab_binds_to_its_conversation_and_keeps_its_key() {
        let mut t = TerminalState::default();
        t.insert(Host::Pty(hosted_sh("k1", "pending:n", Provider::Agy, IDLE)));
        assert_eq!(t.rekey("k1", "conv"), Rekey::Bound { old: "pending:n".into(), owner: "main".into() });
        assert_eq!(t.owner("conv"), Some("main"));
        assert_eq!(t.owner("pending:n"), None, "the pending id no longer names a running session");
        assert_eq!(t.key_of("conv"), Some("k1"));
        assert_eq!(t.resolve(None, Some("pending:n")).as_deref(), Some("k1"), "a close by the old id still finds it");
        let Host::Pty(h) = &t.hosts["k1"] else { panic!("a terminal") };
        assert_eq!(h.shared_session_id.lock().unwrap().as_str(), "conv", "its exit names the conversation");
        assert_eq!(t.rekey("k1", "conv"), Rekey::Unchanged);
        teardown(t.take_all(), None, Instant::now());
    }

    #[test]
    fn a_tab_resuming_a_hosted_conversation_is_a_conflict_not_a_steal() {
        let mut t = TerminalState::default();
        t.insert(Host::Pty(hosted_sh("k1", "conv", Provider::Agy, IDLE)));
        let mut other = hosted_sh("k2", "pending:n", Provider::Agy, IDLE);
        other.owner = "win-2".into();
        t.insert(Host::Pty(other));
        assert_eq!(
            t.rekey("k2", "conv"),
            Rekey::Conflict { old: "pending:n".into(), owner: "win-2".into(), existing_owner: "main".into() }
        );
        assert_eq!(t.key_of("conv"), Some("k1"), "the hosting tab keeps it");
        assert_eq!(t.key_of("pending:n"), Some("k2"));
        teardown(t.take_all(), None, Instant::now());
    }

    #[test]
    fn a_closing_session_is_neither_hosted_nor_free_until_reaped() {
        let mut t = TerminalState::default();
        t.insert(Host::Pty(hosted_sh("k1", "conv", Provider::Agy, IDLE)));
        t.insert(Host::Pty(hosted_sh("k2", "pending:n", Provider::Agy, IDLE)));
        let h = t.take("k1").unwrap();
        assert!(t.closing("conv") == Some(HostKind::Terminal) && t.owner("conv").is_none());
        assert!(t.exits(now_secs()).contains_key("conv"));
        t.released("conv");
        assert_eq!(t.closing("conv"), None);
        let p = t.take("k2").unwrap();
        assert!(!t.exits(now_secs()).contains_key("pending:n"), "a pending id never ran a session");
        teardown(vec![h, p], None, Instant::now());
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

    #[test]
    fn exits_are_kept_until_the_backstop_covers_them() {
        let mut t = TerminalState::default();
        t.exited.insert("a".into(), 1000);
        t.exited.insert("b".into(), 1000 - RUNNING_STALE_SECS);
        assert_eq!(t.exits(1000), BTreeMap::from([("a".to_string(), 1000)]));
        assert!(t.take("never-hosted").is_none());
        assert!(!t.exited.contains_key("never-hosted"), "only a host that existed can exit");
    }

    fn kept_exit(owner: &str) -> LastExit {
        LastExit { owner: owner.into(), code: Some(1), stderr: "Error: boom".into(), during: false, heard: true, at: 1000 }
    }

    #[cfg(unix)]
    #[test]
    fn a_kept_exit_is_read_by_its_window_until_a_host_starts_on_the_session() {
        let mut t = TerminalState::default();
        t.record_exit("chat", "dead", kept_exit("main"));
        assert_eq!(t.last_exit("chat", "main"), Some(kept_exit("main")));
        assert_eq!(t.last_exit("chat", "other"), None, "another window's host is not this window's news");
        t.insert(Host::Chat(chat_sh("chat", "main", IDLE)));
        assert_eq!(t.last_exit("chat", "main"), None, "the next chat host clears it");
        t.record_exit("chat", "dead", kept_exit("main"));
        assert_eq!(t.last_exit("chat", "main"), None, "an exit reported after the next host started is dropped");
        let key = t.key_of("chat").unwrap().to_string();
        t.record_exit("chat", &key, kept_exit("main"));
        assert_eq!(t.last_exit("chat", "main"), Some(kept_exit("main")), "the pooled host's own exit is kept");
        t.record_exit("term", "dead", kept_exit("main"));
        t.insert(Host::Pty(hosted_sh("k1", "term", Provider::Claude, IDLE)));
        assert_eq!(t.last_exit("term", "main"), None, "a terminal opening on the session clears it");
        teardown(t.take_all(), None, Instant::now());
    }

    /// A chat host running `script`, as `ChatHandle::spawn` would pool it, owned by `owner`.
    #[cfg(unix)]
    fn chat_sh(session_id: &str, owner: &str, script: &str) -> ChatHandle {
        use crate::chat::host::{Flags, Process};
        let launch = Launch { argv: vec!["sh".into(), "-c".into(), script.into()], path: None, env: Vec::new(), env_remove: Vec::new(), log_file: None };
        let flags = Flags::default();
        let reporting = flags.clone();
        let process = Process::spawn(&launch, "/", |_| Vec::new(), || {}, move |_, _| {
            crate::chat::host::report_exit(&reporting, || {});
        })
        .unwrap();
        let key = format!("chat-{session_id}");
        ChatHandle::new(process, Default::default(), key, session_id.into(), owner.into(), "/w".into(), flags)
    }

    #[cfg(unix)]
    #[test]
    fn a_chat_host_and_a_terminal_share_the_pool() {
        let mut t = TerminalState::default();
        t.insert(Host::Pty(hosted_sh("k1", "term", Provider::Claude, IDLE)));
        t.insert(Host::Chat(chat_sh("chat", "main", IDLE)));
        assert_eq!(t.occupant("term"), Some(("main", HostKind::Terminal)));
        assert_eq!(t.occupant("chat"), Some(("main", HostKind::Chat)));
        assert!(t.chat("chat").is_some() && t.chat("term").is_none());
        assert_eq!(t.resolve(None, Some("chat")).as_deref(), Some("chat-chat"), "a close by session finds a chat host");
        let mut hosted: Vec<(String, HostKind, Provider)> = t.hosted().into_iter().map(|h| (h.session_id, h.kind, h.provider)).collect();
        hosted.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(hosted, vec![("chat".into(), HostKind::Chat, Provider::Claude), ("term".into(), HostKind::Terminal, Provider::Claude)]);
        t.write("chat-chat", b"ignored").unwrap();
        assert_eq!(t.rekey("chat-chat", "other"), Rekey::Unchanged, "a chat host keeps its session until piece clear");

        let taken = t.take("chat-chat").unwrap();
        assert_eq!(t.closing("chat"), Some(HostKind::Chat), "a closing chat host's kind is known");
        assert_eq!(t.occupant("chat"), None);
        teardown(vec![taken], None, Instant::now() + CLOSE_GRACE);
        teardown(t.take_all(), None, Instant::now());
    }

    /// A chat host on `sleep 300` whose exit report waits `report_after`, or never comes.
    #[cfg(unix)]
    fn slow_chat(report_after: Option<Duration>) -> (Host, crate::chat::host::Flags) {
        use crate::chat::host::{report_exit, Flags, Process};
        let launch = Launch { argv: vec!["sh".into(), "-c".into(), IDLE.into()], path: None, env: Vec::new(), env_remove: Vec::new(), log_file: None };
        let flags = Flags::default();
        let reporting = flags.clone();
        let process = Process::spawn(&launch, "/", |_| Vec::new(), || {}, move |_, _| {
            if let Some(after) = report_after {
                std::thread::sleep(after);
                report_exit(&reporting, || {});
            }
        })
        .unwrap();
        let chat = ChatHandle::new(process, Default::default(), "k".into(), "s".into(), "main".into(), "/".into(), flags.clone());
        (Host::Chat(chat), flags)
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

    #[test]
    fn only_a_bare_esc_or_ctrl_c_counts_as_an_interrupt() {
        assert!(is_interrupt_keystroke(b"\x1b"));
        assert!(is_interrupt_keystroke(b"\x03"));
        // xterm.js delivers one key event per write, so these are never "Esc".
        assert!(!is_interrupt_keystroke(b"\x1b[A"), "arrow key");
        assert!(!is_interrupt_keystroke(b"\x1b\r"), "alt-enter");
        assert!(!is_interrupt_keystroke(b"\x1b[200~x\x1b[201~"), "bracketed paste");
        assert!(!is_interrupt_keystroke(b"y"));
    }

    #[test]
    fn typing_while_claude_works_keeps_the_dot_lit() {
        // Queueing a message mid-turn: keystrokes pepper the stream, but the
        // spinner keeps painting in the pauses, and pauses longer than the echo
        // window re-stamp before the hold runs out.
        let trace = [900usize; 20];
        let inputs = [0, 1, 2, 6, 7, 12, 13];
        let busy = busy_seconds(&trace, 0, &inputs);
        let mut last = 0;
        for t in busy {
            assert!(t - last < BUSY_QUIET_SECS, "{}s unstamped drops the dot mid-turn", t - last);
            last = t;
        }
        assert!(20 - last < BUSY_QUIET_SECS);
    }
}
