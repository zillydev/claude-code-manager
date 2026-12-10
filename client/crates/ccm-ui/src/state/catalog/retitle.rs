//! Regenerated titles, app-wide: at most one per session, out under the ask that started it until its answer comes.
//! A title stored as the session's alias by any other hand (a Rename's Return), a delete or a newer ask ends it, so a
//! late answer naming an ended ask is dropped. A failure stays until the session's menu opens again or a retry starts.
//!
//! A fork made in this app run is armed (`Event::Forked`) and asked for its title once, quietly, when its first model
//! turn ends: no status line shows while out or on failure, and a manual ask stands over it. Nothing is stored, so a
//! restart never asks again.

use std::sync::Arc;

use ccm_domain::SessionId;
use ccm_domain::backend::TitleFailure;

use super::Data;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Retitle {
    /// Asked under `ask`; its answer is waited for. A `quiet` ask (a fork's own) shows nowhere.
    Asking { ask: u64, quiet: bool },
    /// Why the last manual ask gave no title (`TitleFailure::why`).
    Failed(String),
}

impl Data {
    /// `session`'s regenerated title, while out or failed.
    pub fn retitle(&self, session: &SessionId) -> Option<&Retitle> {
        self.titles.get(session)
    }

    /// Whether a manual ask is out for `session`, which its row, header and menu show.
    pub fn retitling(&self, session: &SessionId) -> bool {
        matches!(self.retitle(session), Some(Retitle::Asking { quiet: false, .. }))
    }

    /// Whether any ask is out for `session`, a quiet one included.
    pub fn title_out(&self, session: &SessionId) -> bool {
        matches!(self.retitle(session), Some(Retitle::Asking { .. }))
    }

    /// Whether `session` waits for its first model turn's end to be titled quietly.
    pub fn armed(&self, session: &SessionId) -> bool {
        self.armed.contains(session)
    }

    /// `session` is asked anew under `ask`: an earlier ask or failure gives way.
    pub(in crate::state) fn asking_title(&mut self, session: &SessionId, ask: u64) {
        Arc::make_mut(&mut self.titles).insert(session.clone(), Retitle::Asking { ask, quiet: false });
        self.versions.titles += 1;
    }

    /// The forks whose quiet ask the fold wants sent, each to number and send (`asking_quietly`).
    pub(in crate::state) fn take_quiet(&mut self) -> Vec<SessionId> {
        std::mem::take(&mut self.quiet_wanted)
    }

    /// `session` is asked quietly under `ask`, unless an alias or an ask came first; true when it is to be sent. A
    /// failure line left by a manual ask gives way.
    pub(in crate::state) fn asking_quietly(&mut self, session: &SessionId, ask: u64) -> bool {
        if self.aliased(session) || self.title_out(session) {
            return false;
        }
        Arc::make_mut(&mut self.titles).insert(session.clone(), Retitle::Asking { ask, quiet: true });
        self.versions.titles += 1;
        true
    }

    /// A fork this app made: titled once its first model turn ends.
    pub(super) fn arm_title(&mut self, fork: SessionId) {
        self.armed.insert(fork);
    }

    /// A model turn of `session` ended (ok, failed or interrupted; never a local command's): an armed fork is disarmed
    /// and wanted asked, unless it has an alias or an ask is out already.
    pub(super) fn model_turn_ended(&mut self, session: &SessionId) {
        if !self.armed.remove(session) {
            return;
        }
        if !self.aliased(session) && !self.title_out(session) && !self.quiet_wanted.contains(session) {
            self.quiet_wanted.push(session.clone());
        }
    }

    /// Whether `session` has an alias, stored or answered and not yet stored.
    fn aliased(&self, session: &SessionId) -> bool {
        let stored = self.meta.sessions.get(session.as_str()).and_then(|m| m.alias.as_deref()).is_some_and(|a| !a.trim().is_empty());
        stored || self.named.iter().any(|(named, _)| named == session)
    }

    /// `ask`'s answer: a title goes out as the alias (`take_named`), a manual ask's failure stays to be read. A quiet
    /// ask's failure shows nowhere: a slice too short to name re-arms the fork for its next turn, and anything but an
    /// opt-out leaves one stderr line. One for an ended ask is dropped.
    pub(super) fn retitled(&mut self, session: SessionId, ask: u64, title: Result<String, TitleFailure>) {
        let quiet = match self.titles.get(&session) {
            Some(Retitle::Asking { ask: out, quiet }) if *out == ask => *quiet,
            _ => return,
        };
        let titles = Arc::make_mut(&mut self.titles);
        match title {
            Ok(title) => {
                titles.remove(&session);
                self.named.push((session, title));
            }
            Err(failure) if quiet => {
                titles.remove(&session);
                match failure {
                    TitleFailure::TooShort => self.arm_title(session),
                    TitleFailure::OptedOut => {}
                    failure => eprintln!("ccm-ui: no title for fork {session}: {}", failure.why()),
                }
            }
            Err(failure) => {
                titles.insert(session, Retitle::Failed(failure.why()));
            }
        }
        self.versions.titles += 1;
    }

    /// Ends whatever `session`'s title is doing, an answer not yet stored included; with `failed_only`, only a failure
    /// goes. True when one went.
    pub(in crate::state) fn end_title(&mut self, session: &SessionId, failed_only: bool) -> bool {
        if !failed_only {
            self.named.retain(|(named, _)| named != session);
        }
        let ends = match self.titles.get(session) {
            Some(Retitle::Failed(_)) => true,
            Some(Retitle::Asking { .. }) => !failed_only,
            None => false,
        };
        if ends {
            Arc::make_mut(&mut self.titles).remove(session);
            self.versions.titles += 1;
        }
        ends
    }

    /// The sessions `gone` names lose their titles' state and their arming, and an answer not yet stored never is: on
    /// the Delete's send and again on `Event::Deleted`.
    pub(in crate::state) fn forget_titles(&mut self, gone: &[SessionId]) {
        self.named.retain(|(named, _)| !gone.contains(named));
        self.armed.retain(|id| !gone.contains(id));
        self.quiet_wanted.retain(|id| !gone.contains(id));
        if gone.iter().any(|id| self.titles.contains_key(id)) {
            Arc::make_mut(&mut self.titles).retain(|id, _| !gone.contains(id));
            self.versions.titles += 1;
        }
    }

    /// The CLI renamed `from`: its title's state, its arming, and an answer not yet stored, follow it.
    pub(super) fn rekey_title(&mut self, from: &SessionId, to: &SessionId) {
        self.named.iter_mut().filter(|(named, _)| named == from).for_each(|(named, _)| *named = to.clone());
        self.quiet_wanted.iter_mut().filter(|id| *id == from).for_each(|id| *id = to.clone());
        if self.armed.remove(from) {
            self.armed.insert(to.clone());
        }
        if let Some(state) = self.titles.get(from).cloned() {
            let titles = Arc::make_mut(&mut self.titles);
            titles.remove(from);
            titles.insert(to.clone(), state);
            self.versions.titles += 1;
        }
    }

    /// The titles answered since the last call, each to store as its session's alias.
    pub(in crate::state) fn take_named(&mut self) -> Vec<(SessionId, String)> {
        std::mem::take(&mut self.named)
    }
}

#[cfg(test)]
mod tests;
