use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

use portable_pty::PtySize;

use super::now_secs;
use super::pty::{is_interrupt_keystroke, PtyHandle};
use crate::chat::errors::{LastExit, LastExits};
use crate::chat::host::ChatHandle;
use crate::chat::HostKind;
use crate::program_status::ProgramStatus;
use claude_code_manager_core::session::status::RUNNING_STALE_SECS;
use claude_code_manager_core::store::Provider;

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
    pub(super) fn released(&mut self, session_id: &str) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::test_hosts::{chat_sh, hosted_sh, IDLE};
    use crate::terminal::{teardown, CLOSE_GRACE};
    use std::time::Instant;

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
}
