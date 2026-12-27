//! What the user has read of the open session: its last turn, only while this focused window shows its bottom. The daemon
//! hears of that bottom, so a turn ending there is read before the status file is written and one elsewhere is not.

use ccm_core::Command;
use ccm_domain::{SessionId, SessionState};

use super::State;
use super::catalog::SessionChat;
use super::transcript::unread::{Move, Read};
use crate::list::filter::last_turn_ms;
use crate::list::tier::Tier;

/// The last `WindowReading` this window sent since its last `WindowShows`.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Reported {
    session: SessionId,
    at_bottom: bool,
    seen_ms: i64,
}

impl State {
    /// Follows where the window is in the open session: marks what it reads and reports it; true when what the window
    /// draws changed.
    pub(super) fn follow_reading(&mut self) -> bool {
        self.read_while(self.window_focused)
    }

    /// The window is about to stop reading the open session (it blurs, closes or shows another): what it drew until now
    /// is read, though the list may not have heard of the last of it.
    pub(super) fn stop_reading(&mut self) -> bool {
        self.read_while(false)
    }

    fn read_while(&mut self, focused: bool) -> bool {
        let Some(id) = self.active.clone() else {
            self.reading = false;
            return false;
        };
        let at_bottom = self.transcript.at_end() && self.transcript.session() == Some(&id);
        let reads = at_bottom && focused;
        let was = std::mem::replace(&mut self.reading, reads);
        if reads && !was {
            self.hold_active();
        }
        if reads
            && self.whose_move(&id) == Move::Asking
            && let Some(call) = self.transcript.asked_call()
            && self.data.see_call(&id, &call)
        {
            self.shared.saw_call(&self.key, &id, &call);
        }
        let stopped = was && !reads;
        let marked = self.read_to(&id, reads, stopped).is_some_and(|at| self.mark_read(&id, at));
        self.report_reading(id, at_bottom, stopped);
        let regrouped = marked && {
            self.regroup();
            true
        };
        self.place_unread() | regrouped
    }

    /// How far the open session `id` is read now, `None` when that has not moved. A session no window showed before
    /// starts read up to here, so its next reply has a mark to be newer than.
    fn read_to(&self, id: &SessionId, reads: bool, stopped: bool) -> Option<i64> {
        let last = self.data.row(id).map(last_turn_ms);
        if !self.data.viewed.contains_key(id) {
            return last.or_else(|| self.data.created.contains_key(id).then(|| self.shared.now_ms()));
        }
        if reads {
            return last;
        }
        let drawn = self.transcript.newest_ms(self.whose_move(id)).filter(|_| stopped)?;
        Some(drawn.min(self.shared.now_ms()))
    }

    /// `id` is read up to `at_ms`, in every window; false when it was already.
    fn mark_read(&mut self, id: &SessionId, at_ms: i64) -> bool {
        let moved = self.data.view(id, at_ms);
        if moved {
            self.shared.viewed(&self.key, id, at_ms);
        }
        moved
    }

    /// Tells the daemon when the window reaches or leaves the bottom, and what it read as it stops reading.
    fn report_reading(&mut self, session: SessionId, at_bottom: bool, stopped: bool) {
        let Some(&seen_ms) = self.data.viewed.get(&session) else { return };
        let known = self.reported.as_ref().filter(|r| r.session == session && r.at_bottom == at_bottom);
        if known.is_some_and(|r| !stopped || r.seen_ms >= seen_ms) {
            return;
        }
        let (key, reported) = (self.key.to_string(), Reported { session: session.clone(), at_bottom, seen_ms });
        self.reported = Some(reported);
        self.shared.send(Command::WindowReading { key, session, at_bottom, seen_ms });
    }

    /// The unread replies again, by the list's word on the shown session; true when what ↓ draws changed.
    pub(super) fn place_unread(&mut self) -> bool {
        let read = self.transcript.session().and_then(|id| {
            let row = self.data.row(id)?;
            let (seen_ms, seen_call) = (*self.data.viewed.get(id)?, self.data.seen_calls.get(id).cloned());
            Some(Read { seen_ms, seen_call, unread: self.data.unread(row), turn: self.whose_move(id) })
        });
        self.transcript.place_unread(read)
    }

    fn whose_move(&self, id: &SessionId) -> Move {
        let state = self.data.activity_of(id).map(|a| a.state).or_else(|| self.data.row(id).map(|r| r.state));
        // `Background` alone does not tell work that outlived its turn from an Agy turn still open while its tasks run.
        let open = self.data.chat_of(id).is_some_and(SessionChat::busy);
        match state {
            Some(SessionState::AwaitingInput) => Move::Asking,
            Some(SessionState::Running) => Move::Running,
            _ if open => Move::Running,
            Some(SessionState::Background | SessionState::Idle) | None => Move::Ended,
        }
    }

    /// What the user has read of the shown session is known: its list came, or it is a new one no list holds yet.
    pub(super) fn knows_reading(&self) -> bool {
        self.transcript
            .session()
            .is_none_or(|id| self.data.created.contains_key(id) || self.data.docs_of(&self.data.machine_of(id)).is_some_and(|d| d.listed))
    }

    /// Holds the open session among the unread while it reads as unread, before it is marked read.
    fn hold_active(&mut self) {
        if let Some(id) = self.active.as_ref().filter(|id| self.data.row(id).is_some_and(|r| self.status_tier(r) == Tier::Unread)) {
            self.held = Some(super::Held { id: id.clone(), mark: self.turn_mark(id) });
        }
    }
}
