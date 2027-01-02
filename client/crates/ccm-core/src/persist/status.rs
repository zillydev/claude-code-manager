//! The session status file (`ConfigDir::status_json`, in `session-status.json`'s format), published when
//! `integrations.publishStatus` is on: which sessions run, have unread replies or are hosted, and which OS window hosts
//! them. Written only when what consumers see changed, and removed when publishing stops or the app exits, since a
//! snapshot outliving the app is worse than none.

mod outside;

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ccm_domain::backend::status::{Indicator, SessionStatus, StatusDoc};
use ccm_domain::session::{Provider, SessionId, SessionRow, SessionState};
use ccm_domain::workers::WorkerGraph;
use claude_code_manager_core::session::status as machine;

use super::file;

pub use outside::{Holder, Outside, Probed};

/// The schema version consumers check.
pub const STATUS_VERSION: u32 = 1;

/// A session with a live host, as the host manager knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostedSession {
    pub session: SessionId,
    pub provider: Provider,
    /// Where the host started; a discovered row's own cwd wins over it.
    pub cwd: Option<String>,
    /// The driver's run state: the source of truth for running and awaiting input.
    pub state: SessionState,
    /// The OS window number (`WindowHandle::window_number()`) of the window owning the host.
    pub window_number: Option<i64>,
    /// When the host started, epoch milliseconds: the last event of a session with no turn on disk yet.
    pub started_ms: i64,
}

/// Everything one status build reads, borrowed so the caller keeps its locks short.
pub struct StatusInputs<'a> {
    /// `integrations.publishStatus`.
    pub publish: bool,
    /// Discovery's rows.
    pub rows: &'a [SessionRow],
    pub workers: &'a WorkerGraph,
    /// The sessions with an open question their CLI does not wait on (`SessionMeta::open_asks`).
    pub asking: &'a BTreeSet<SessionId>,
    /// The archived sessions (`archive::archived`), whose replies are never unread.
    pub archived: &'a BTreeSet<SessionId>,
    /// Every session with a live host.
    pub hosted: &'a [HostedSession],
    /// What the activity probe and this app's host exits say of every other session.
    pub outside: &'a Outside,
    /// OS window numbers for non-hosted sessions (remembered home windows and sessions currently shown in a window).
    pub windows: &'a BTreeMap<SessionId, i64>,
    /// When the user last looked at each session, epoch milliseconds.
    pub last_viewed: &'a BTreeMap<SessionId, i64>,
    /// Epoch milliseconds, published as `updated`.
    pub now_ms: i64,
}

impl StatusInputs<'_> {
    // Keep the read mark for promotion while suppressing unread on attached and archived replies.
    fn viewed_ms(&self, id: &SessionId) -> Option<i64> {
        self.last_viewed.get(id).copied().filter(|_| !self.workers.is_attached(id) && !self.archived.contains(id))
    }

    /// An attached worker's question is its supervisor's to answer.
    fn asks(&self, id: &SessionId) -> bool {
        self.asking.contains(id) && !self.workers.is_attached(id)
    }
}

/// The snapshot to publish: sessions that run, ask something, have a reply newer than the user's last look, or are
/// hosted. A session never viewed is never unread, so a fresh install does not publish every old session. A hosted session discovery has
/// not listed yet (no turn written) is published from its host alone; one no host here runs, by core's verdict.
pub fn status_doc(inputs: &StatusInputs<'_>) -> StatusDoc {
    let hosted: BTreeMap<&SessionId, &HostedSession> = inputs.hosted.iter().map(|h| (&h.session, h)).collect();
    let mut sessions = BTreeMap::new();
    for row in inputs.rows {
        let Some(host) = hosted.get(&row.id).copied() else {
            sessions.extend(unhosted(row, inputs));
            continue;
        };
        let fact = Fact {
            id: &row.id,
            state: host.state,
            awaiting_input: row.awaiting_input,
            last_event_ms: row.last_event_ms.unwrap_or(host.started_ms),
            cwd: row.cwd.clone().or_else(|| host.cwd.clone()),
            title: row.title.clone(),
            provider: row.provider,
        };
        sessions.extend([entry(fact, host, inputs)]);
    }
    let discovered: BTreeSet<&SessionId> = inputs.rows.iter().map(|r| &r.id).collect();
    for host in inputs.hosted.iter().filter(|h| !discovered.contains(&h.session)) {
        let fact = Fact {
            id: &host.session,
            state: host.state,
            awaiting_input: false,
            last_event_ms: host.started_ms,
            cwd: host.cwd.clone(),
            title: String::new(),
            provider: host.provider,
        };
        sessions.extend([entry(fact, host, inputs)]);
    }
    StatusDoc { version: STATUS_VERSION, updated: inputs.now_ms as f64 / 1000.0, sessions }
}

struct Fact<'a> {
    id: &'a SessionId,
    state: SessionState,
    awaiting_input: bool,
    last_event_ms: i64,
    cwd: Option<String>,
    title: String,
    provider: Provider,
}

/// A hosted session: its host's state is the truth, and it is always published.
fn entry(fact: Fact<'_>, host: &HostedSession, inputs: &StatusInputs<'_>) -> (String, SessionStatus) {
    let unread = inputs.viewed_ms(fact.id).is_some_and(|viewed| fact.last_event_ms > viewed);
    let background = fact.state == SessionState::Background;
    let asks = inputs.asks(fact.id);
    let state = match fact.state {
        _ if asks => Indicator::Waiting,
        SessionState::AwaitingInput => Indicator::Waiting,
        SessionState::Running => Indicator::Running,
        SessionState::Background => Indicator::Background,
        SessionState::Idle if unread => Indicator::Unread,
        SessionState::Idle => Indicator::Idle,
    };
    let status = SessionStatus {
        state,
        background,
        awaiting_input: asks || fact.awaiting_input || fact.state == SessionState::AwaitingInput,
        last_event_at: fact.last_event_ms.div_euclid(1000),
        cwd: fact.cwd,
        title: fact.title,
        window: host.window_number,
        hosted: true,
        provider: fact.provider,
    };
    (fact.id.to_string(), status)
}

/// A session no host here runs, published while it asks something or core's verdict says it runs or is unread.
fn unhosted(row: &SessionRow, inputs: &StatusInputs<'_>) -> Option<(String, SessionStatus)> {
    let v = inputs.outside.verdict(row, inputs.viewed_ms(&row.id), inputs.now_ms);
    let asks = inputs.asks(&row.id);
    let state = match v.indicator {
        _ if asks => Indicator::Waiting,
        machine::Indicator::Running => Indicator::Running,
        machine::Indicator::Unread => Indicator::Unread,
        machine::Indicator::Idle => return None,
    };
    let status = SessionStatus {
        state,
        background: false,
        awaiting_input: asks || v.awaiting_input,
        last_event_at: v.last_event_at?,
        cwd: row.cwd.clone(),
        title: row.title.clone(),
        window: inputs.windows.get(&row.id).copied(),
        hosted: false,
        provider: row.provider,
    };
    Some((row.id.to_string(), status))
}

/// What one `StatusPublisher::tick` did to the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Published {
    /// The snapshot changed and was written.
    Wrote,
    /// What consumers see is what the file already holds.
    Unchanged,
    /// Publishing is off and this process's file was removed.
    Removed,
    /// Publishing is off and this process had no file out.
    Off,
}

/// The status file at one path and what this process last wrote to it. Only the app-wide poller holds one.
#[derive(Debug)]
pub struct StatusPublisher {
    path: PathBuf,
    lock: Arc<Mutex<u64>>,
    last: Option<StatusDoc>,
}

impl StatusPublisher {
    /// The file at `path`; nothing is read until the first call.
    pub fn new(path: impl Into<PathBuf>) -> StatusPublisher {
        let path = path.into();
        let lock = file::lock_for(&path);
        StatusPublisher { path, lock, last: None }
    }

    /// The file this store reads and writes.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Publishes the snapshot of `inputs` when publishing is on and its sessions or version changed (`updated` alone
    /// never rewrites the file); removes this process's file when publishing is off.
    pub fn tick(&mut self, inputs: &StatusInputs<'_>) -> io::Result<Published> {
        if !inputs.publish {
            return self.unpublish().map(|removed| if removed { Published::Removed } else { Published::Off });
        }
        let next = status_doc(inputs);
        if self.last.as_ref().is_some_and(|last| last.version == next.version && last.sessions == next.sessions) {
            return Ok(Published::Unchanged);
        }
        let _held = file::hold(&self.lock);
        file::write_json(&self.path, &next)?;
        self.last = Some(next);
        Ok(Published::Wrote)
    }

    /// Removes the file if it still holds what this process last wrote (a file another process wrote since is left
    /// alone); whether it did.
    pub fn unpublish(&mut self) -> io::Result<bool> {
        let Some(last) = self.last.take() else { return Ok(false) };
        let _held = file::hold(&self.lock);
        let ours = match file::read_doc::<StatusDoc>(&self.path) {
            Ok(file::OnDisk::Doc(doc)) => doc == last,
            Ok(file::OnDisk::Missing | file::OnDisk::Malformed) => false,
            Err(e) => {
                self.last = Some(last);
                return Err(e);
            }
        };
        if !ours {
            return Ok(false);
        }
        match std::fs::remove_file(&self.path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                self.last = Some(last);
                Err(e)
            }
            _ => Ok(true),
        }
    }
}
