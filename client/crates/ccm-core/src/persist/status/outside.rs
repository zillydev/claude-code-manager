//! Sessions no host here runs, read out by core's status machine (`session::status::verdict`): an unfinished turn in the
//! file runs while it is fresh, unless the outside process holding the session (Agy's lock) says otherwise or a host
//! here stopped running the session after it.

use std::collections::BTreeMap;

use ccm_domain::session::{Provider, SessionId, SessionRow, SessionState};
use claude_code_manager_core::session::status::{self as machine, ExternalState, FileTurn, Indicator, Verdict, verdict};

/// What a process outside this app holding a session is doing, as Agy's lock and its recorded run state say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holder {
    Running,
    /// At its prompt or on a permission it asked for, since then (epoch milliseconds).
    Parked {
        since_ms: i64,
    },
    /// No process outside this app holds it.
    Free,
}

/// What the activity probe read of one session's file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Probed {
    /// The newest conversation turn, epoch milliseconds.
    pub last_event_ms: Option<i64>,
    pub awaiting_input: bool,
    /// `None` where the files cannot say (Claude Code).
    pub holder: Option<Holder>,
}

/// What is known of sessions no host here runs beyond discovery's rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outside {
    /// The activity probe's last look: recently written sessions, every Agy session an outside process holds and every
    /// OpenCode session with a turn open.
    pub probed: BTreeMap<SessionId, Probed>,
    /// When a host here last stopped running each session, epoch milliseconds.
    pub exited: BTreeMap<SessionId, i64>,
}

impl Outside {
    /// Core's verdict at `now_ms` for `row` run by no host here, the user having last looked at it at `viewed_ms`.
    pub(crate) fn verdict(&self, row: &SessionRow, viewed_ms: Option<i64>, now_ms: i64) -> Verdict {
        let secs = |ms: i64| ms.div_euclid(1000);
        let probed = self.probed.get(&row.id);
        let (last, awaiting) = probed.map_or((row.last_event_ms, row.awaiting_input), |p| (p.last_event_ms, p.awaiting_input));
        // The probe lists every Agy session an outside process holds, so one it left out is held by none.
        let holder = probed.map_or((row.provider == Provider::Agy).then_some(Holder::Free), |p| p.holder);
        let external = holder.map(|h| match h {
            Holder::Running => ExternalState::Running,
            Holder::Parked { since_ms } => ExternalState::IdleParked { since: secs(since_ms) },
            Holder::Free => ExternalState::Free,
        });
        let turn_ms = match (awaiting, holder) {
            (true, _) => last,
            (false, Some(Holder::Parked { since_ms })) => Some(since_ms),
            _ => None,
        };
        // Core's verdict compares whole seconds; keep sub-second newer replies unread like hosted entries and the UI.
        let viewed = viewed_ms.map(|v| {
            let vs = secs(v);
            if turn_ms.is_some_and(|t| t > v && secs(t) == vs) { vs - 1 } else { vs }
        });
        let state = machine::SessionState {
            file: FileTurn::from_last(last.map(secs), awaiting),
            exited_at: self.exited.get(&row.id).copied().map(secs),
            viewed,
            external,
        };
        verdict(&state, secs(now_ms))
    }

    /// Reading `row` up to this time (epoch milliseconds) reads its newest turn and any wait an outside process is in.
    pub(crate) fn seen_ms(&self, row: &SessionRow) -> i64 {
        let probed = self.probed.get(&row.id);
        let parked = probed.and_then(|p| match p.holder {
            Some(Holder::Parked { since_ms }) => Some(since_ms),
            _ => None,
        });
        let last = row.last_event_ms.unwrap_or(row.mtime_ms);
        [probed.and_then(|p| p.last_event_ms), parked].into_iter().flatten().fold(last, i64::max)
    }

    /// The state `row` shows while no host here runs it.
    pub fn state(&self, row: &SessionRow, now_ms: i64) -> SessionState {
        match self.verdict(row, None, now_ms).indicator {
            Indicator::Running => SessionState::Running,
            Indicator::Unread | Indicator::Idle => SessionState::Idle,
        }
    }
}
