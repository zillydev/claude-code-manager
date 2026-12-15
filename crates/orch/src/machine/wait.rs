//! One `wait`: which sessions it watches, until when, and how much silence wakes it. `check` decides from the sessions
//! as they stand, never from what changed, so the same answer comes whenever it is asked.

use std::collections::BTreeMap;

use super::session::{Outcome, Session};
use super::{ConnId, Millis};
use crate::protocol::{State, WaitSpec, Wake};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiter {
    pub conn: ConnId,
    pub spec: WaitSpec,
    /// `--timeout`, on the daemon's clock.
    pub deadline: Option<Millis>,
}

impl Waiter {
    /// The sessions' wakes when this wait is answered now, else `None`. One session (or any of several) wakes it with
    /// whatever it says; `--all` wakes once every session is done, or at once on a question, a note, a failure or a
    /// quiet warning. Past its deadline it answers with what it has, the sessions still pending timed out.
    pub fn check(
        &self,
        sessions: &BTreeMap<String, Session>,
        forwards: &BTreeMap<String, String>,
        quiet: Millis,
        now: Millis,
    ) -> Option<Vec<(String, Wake)>> {
        let quiet = self.spec.quiet_ms.unwrap_or(quiet);
        let wakes: Vec<(String, Wake)> = self
            .spec
            .sessions
            .iter()
            .map(|id| {
                let id = current(forwards, id);
                let wake = sessions
                    .get(&id)
                    .map_or(Wake::Done, |s| verdict(s, self.spec.idle, quiet, now));
                (id, wake)
            })
            .collect();
        let urgent = wakes
            .iter()
            .any(|(_, w)| !matches!(w, Wake::Done | Wake::Pending));
        let woke = if self.spec.all {
            urgent || wakes.iter().all(|(_, w)| *w == Wake::Done)
        } else {
            wakes.iter().any(|(_, w)| *w != Wake::Pending)
        };
        if woke {
            return Some(wakes);
        }
        let timed_out = self.deadline.is_some_and(|d| d <= now);
        timed_out.then(|| {
            wakes
                .into_iter()
                .map(|(id, w)| (id, if w == Wake::Pending { Wake::Timeout } else { w }))
                .collect()
        })
    }

    /// When this wait next needs a look with nothing else happening: its deadline, or a watched turn going quiet.
    pub fn next_deadline(
        &self,
        sessions: &BTreeMap<String, Session>,
        forwards: &BTreeMap<String, String>,
        quiet: Millis,
    ) -> Option<Millis> {
        let quiet = self.spec.quiet_ms.unwrap_or(quiet);
        let quiets = self
            .spec
            .sessions
            .iter()
            .filter_map(|id| sessions.get(&current(forwards, id)))
            .filter_map(|s| s.quiet_at(quiet));
        quiets.chain(self.deadline).min()
    }
}

/// What one session says to a wait: a question or an unreported note first, then how its last turn or host ended once
/// it is quiet, a quiet warning while a turn runs silent, else nothing yet. A session never started reads as done.
pub fn verdict(s: &Session, idle: bool, quiet: Millis, now: Millis) -> Wake {
    if !s.cards.is_empty() || s.state == State::AwaitingInput {
        return Wake::Question;
    }
    if s.notes.iter().any(|n| !n.delivered) {
        return Wake::Note;
    }
    match s.state {
        // A queued prompt delays success, but a failure still needs attention.
        State::Idle | State::BackgroundWork if s.waiting > 0 && s.outcome == Outcome::Done => {
            Wake::Pending
        }
        State::BackgroundWork if idle => Wake::Pending,
        State::Cold | State::Idle | State::Failed | State::BackgroundWork => match &s.outcome {
            Outcome::Failed(_) => Wake::Failed,
            Outcome::HostDied(_) => Wake::HostDied,
            Outcome::Done | Outcome::None => Wake::Done,
        },
        State::Running if s.quiet_at(quiet).is_some_and(|at| at <= now) => Wake::Quiet,
        State::Running | State::Starting | State::AwaitingInput => Wake::Pending,
    }
}

fn current(forwards: &BTreeMap<String, String>, id: &str) -> String {
    let mut id = id;
    while let Some(next) = forwards.get(id) {
        id = next;
    }
    id.to_owned()
}
