//! Fork from here: `Event::Forked` reaches every window, so each fork carries an ask number and only the window that
//! asked opens the session its answer names (I10), tags it with its source's tags (an alias, a note and bookmarks are
//! not inherited) and shows its resume command until dismissed or the next fork. A failure shows in that window alone.

use std::sync::Arc;

use ccm_core::Command;
use ccm_domain::SessionId;
use ccm_domain::backend::MetaCommand;

use super::State;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Forking {
    /// Forks asked for and not yet answered, oldest first.
    pending: Vec<Pending>,
    /// The session the last fork made: its banner shows while it is open.
    made: Option<SessionId>,
    /// Why the last fork failed, shown while its source is open.
    failed: Option<(SessionId, String)>,
}

/// A fork asked for: its ask number, and from which session and row.
#[derive(Clone, Debug, PartialEq)]
struct Pending {
    ask: u64,
    from: SessionId,
    row: String,
}

impl State {
    /// Forks the open session at row `row`'s turn: past the tool results answering its calls (`fork_uuid`), else at
    /// its head.
    pub fn fork_from(&mut self, row: &str) {
        let tv = &self.transcript;
        let Some(turn) = tv.rows().iter().find(|r| r.key == row).and_then(|r| tv.turns().get(r.turn)) else { return };
        let Some(from) = tv.session().cloned() else { return };
        let at_message = turn.fork_uuid.clone().unwrap_or_else(|| turn.uuid.clone());
        let ask = self.shared.next_number();
        self.fork.pending.push(Pending { ask, from: from.clone(), row: row.to_owned() });
        (self.fork.made, self.fork.failed) = (None, None);
        self.shared.send(Command::Fork { session: from, at_message, ask });
    }

    /// Whether row `row`'s fork is on its way.
    pub fn forking(&self, row: &str) -> bool {
        self.fork.pending.iter().any(|p| p.row == row)
    }

    /// The fork this window made, while it is the open session.
    pub fn fork_made(&self) -> Option<&SessionId> {
        self.fork.made.as_ref().filter(|made| self.active.as_ref() == Some(*made))
    }

    /// Why this window's last fork failed, while its source is open.
    pub fn fork_failed(&self) -> Option<&str> {
        let (from, why) = self.fork.failed.as_ref()?;
        (self.active.as_ref() == Some(from)).then_some(why.as_str())
    }

    pub fn dismiss_fork(&mut self) {
        self.fork.made = None;
        self.fork.failed = None;
    }

    /// The catalog's outcomes moved: each of this window's forks now answered opens here with its source's tags, or
    /// its failure shows.
    pub(super) fn follow_fork(&mut self) {
        let forked = Arc::clone(&self.data.forked);
        let (answered, waiting): (Vec<Pending>, Vec<Pending>) =
            std::mem::take(&mut self.fork.pending).into_iter().partition(|p| forked.contains_key(&p.ask));
        self.fork.pending = waiting;
        for p in answered {
            match forked.get(&p.ask) {
                Some(Ok(made)) => {
                    let tags = self.data.meta.sessions.get(p.from.as_str()).map(|m| m.tags.clone()).unwrap_or_default();
                    if !tags.is_empty() {
                        self.shared.edit_meta(MetaCommand::SetTags { session: made.clone(), tags });
                    }
                    (self.fork.made, self.fork.failed) = (Some(made.clone()), None);
                    self.select(made);
                }
                Some(Err(why)) => self.fork.failed = Some((p.from, why.clone())),
                None => {}
            }
        }
    }
}
