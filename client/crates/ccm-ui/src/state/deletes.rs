//! A window's deletes: every one it asked for stays in flight until an answer naming exactly its sessions comes, in
//! whatever order the answers come (another window's delete of an overlapping set ends none of this window's), and the answers to this window's deletes since it last asked one merge into its report,
//! which shows while anything in it was refused or warned of.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use ccm_domain::{SessionId, SessionKey};

use super::catalog::Deleted;

#[cfg(test)]
mod tests;

/// What an open confirm asks about; `State::deleting` reads what that comes to now.
#[derive(Clone, Debug, PartialEq)]
pub struct DeleteAsk {
    /// Each where it lived when the confirm opened.
    pub targets: Vec<SessionKey>,
}

/// Where a window showing `active` goes once `gone` are deleted and `rekeyed` are followed: to nothing when the session
/// went under its old id or its new one, to its new id when it only moved, and nowhere (`None`) when it stays.
pub fn followed(active: &SessionId, gone: &[SessionId], rekeyed: &BTreeMap<SessionId, SessionId>) -> Option<Option<SessionId>> {
    let to = rekeyed.get(active);
    if gone.contains(active) || to.is_some_and(|to| gone.contains(to)) {
        return Some(None);
    }
    to.map(|to| Some(to.clone()))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Deletes {
    /// The sessions of each delete asked for and not yet answered, oldest first.
    pending: Vec<Vec<SessionId>>,
    /// The number of the last catalog answer this window read.
    seen: u64,
    /// This window's answers since its last ask, merged.
    answered: Option<Deleted>,
}

impl Deletes {
    /// One delete across machines, each machine's part answered on its own (`batches`), and `skipped` sessions refused
    /// here (an offline machine's) without asking: the earlier report goes once and every part merges into the next.
    pub fn ask_each(&mut self, batches: Vec<Vec<SessionId>>, skipped: Vec<(SessionId, String)>) {
        self.answered = None;
        self.pending.extend(batches.into_iter().filter(|b| !b.is_empty()));
        if !skipped.is_empty() {
            self.merge(&Deleted { refused: skipped, ..Deleted::default() });
        }
    }

    /// Reads the catalog's answers past the last one read: each naming exactly the sessions of a delete in flight ends
    /// it and merges into the report. The sessions those answers deleted, whoever asked.
    pub fn follow(&mut self, answers: &VecDeque<(u64, Arc<Deleted>)>) -> Vec<SessionId> {
        let (mut gone, seen) = (Vec::new(), self.seen);
        for (number, done) in answers.iter().filter(|(n, _)| *n > seen) {
            self.seen = *number;
            gone.extend(done.sessions.iter().cloned());
            let named: Vec<&SessionId> = done.sessions.iter().chain(done.refused.iter().map(|(id, _)| id)).collect();
            let exactly = |asked: &Vec<SessionId>| asked.len() == named.len() && asked.iter().all(|id| named.contains(&id));
            if let Some(at) = self.pending.iter().position(exactly) {
                self.pending.remove(at);
                self.merge(done);
            }
        }
        gone
    }

    fn merge(&mut self, done: &Deleted) {
        let report = self.answered.get_or_insert_with(Deleted::default);
        report.sessions.extend(done.sessions.iter().cloned());
        report.refused.extend(done.refused.iter().cloned());
        for warning in &done.warnings {
            if !report.warnings.contains(warning) {
                report.warnings.push(warning.clone());
            }
        }
    }

    /// The merged answers, while any of them refused a session or warned of something.
    pub fn report(&self) -> Option<&Deleted> {
        self.answered.as_ref().filter(|d| !d.refused.is_empty() || !d.warnings.is_empty())
    }

    pub fn dismiss(&mut self) {
        self.answered = None;
    }
}
