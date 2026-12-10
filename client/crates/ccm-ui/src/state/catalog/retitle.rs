//! Regenerated titles, app-wide: at most one per session, out under the ask that started it until its answer comes.
//! A title stored as the session's alias by any other hand (a Rename's Return), a delete or a newer ask ends it, so a
//! late answer naming an ended ask is dropped. A failure stays until the session's menu opens again or a retry starts.

use std::sync::Arc;

use ccm_domain::SessionId;
use ccm_domain::backend::TitleFailure;

use super::Data;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Retitle {
    /// Asked under this ask; its answer is waited for.
    Asking(u64),
    /// Why the last ask gave no title (`TitleFailure::why`).
    Failed(String),
}

impl Data {
    /// `session`'s regenerated title, while out or failed.
    pub fn retitle(&self, session: &SessionId) -> Option<&Retitle> {
        self.titles.get(session)
    }

    pub fn retitling(&self, session: &SessionId) -> bool {
        matches!(self.retitle(session), Some(Retitle::Asking(_)))
    }

    /// `session` is asked anew under `ask`: an earlier ask or failure gives way.
    pub(in crate::state) fn asking_title(&mut self, session: &SessionId, ask: u64) {
        Arc::make_mut(&mut self.titles).insert(session.clone(), Retitle::Asking(ask));
        self.versions.titles += 1;
    }

    /// `ask`'s answer: a title goes out as the alias (`take_named`), a failure stays to be read. One for an ended ask is
    /// dropped.
    pub(super) fn retitled(&mut self, session: SessionId, ask: u64, title: Result<String, TitleFailure>) {
        if self.titles.get(&session) != Some(&Retitle::Asking(ask)) {
            return;
        }
        let titles = Arc::make_mut(&mut self.titles);
        match title {
            Ok(title) => {
                titles.remove(&session);
                self.named.push((session, title));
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
            Some(Retitle::Asking(_)) => !failed_only,
            None => false,
        };
        if ends {
            Arc::make_mut(&mut self.titles).remove(session);
            self.versions.titles += 1;
        }
        ends
    }

    /// The sessions `gone` names lose their titles' state, and an answer in the same batch is never stored.
    pub(super) fn forget_titles(&mut self, gone: &[SessionId]) {
        self.named.retain(|(named, _)| !gone.contains(named));
        if gone.iter().any(|id| self.titles.contains_key(id)) {
            Arc::make_mut(&mut self.titles).retain(|id, _| !gone.contains(id));
            self.versions.titles += 1;
        }
    }

    /// The CLI renamed `from`: its title's state, and an answer not yet stored, follow it.
    pub(super) fn rekey_title(&mut self, from: &SessionId, to: &SessionId) {
        self.named.iter_mut().filter(|(named, _)| named == from).for_each(|(named, _)| *named = to.clone());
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
