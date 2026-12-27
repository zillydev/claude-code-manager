//! Delete admission and send admission share the state lock. Ownership extends into native archive callbacks.
use super::{Hosts, SessionId};
use crate::util::wait;
use std::collections::BTreeSet;
use std::time::Instant;

pub const DELETING: &str = "this session is being deleted";

pub(crate) struct Reservation {
    hosts: Hosts,
    pub(crate) sessions: Vec<SessionId>,
    pub(crate) refused: Vec<(SessionId, String)>,
}

impl Reservation {
    /// Only release marks owned by this request. Another delete can own a directly refused id.
    pub(crate) fn release(&mut self, ids: &BTreeSet<SessionId>) {
        let mut state = self.hosts.inner.lock();
        self.sessions.retain(|id| {
            if ids.contains(id) {
                state.deleting.remove(id);
                return false;
            }
            true
        });
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut state = self.hosts.inner.lock();
        for id in &self.sessions {
            state.deleting.remove(id);
        }
    }
}

impl Hosts {
    pub(crate) fn reserve_delete(&self, sessions: Vec<SessionId>) -> Reservation {
        let mut state = self.inner.lock();
        let mut reserved = Reservation { hosts: self.clone(), sessions: vec![], refused: vec![] };
        let mut seen = BTreeSet::new();
        for id in sessions {
            let id = state.forwards.get(&id).cloned().unwrap_or(id);
            if !seen.insert(id.clone()) {
                continue;
            }
            if state.activity.iter().any(|a| a.session == id && a.state.is_busy()) {
                reserved.refused.push((id, crate::real::BUSY.into()));
            } else if !state.deleting.insert(id.clone()) {
                reserved.refused.push((id, DELETING.into()));
            } else {
                reserved.sessions.push(id);
            }
        }
        reserved
    }
    pub fn deleting(&self, id: &SessionId) -> bool {
        let state = self.inner.lock();
        state.deleting.contains(state.forwards.get(id).unwrap_or(id))
    }

    pub(crate) fn wait_gone(&self, sessions: &[SessionId], deadline: Instant) -> Vec<SessionId> {
        let mut state = self.inner.lock();
        loop {
            let left: Vec<_> = sessions.iter().filter(|id| state.registry.slot(id).is_some()).cloned().collect();
            let rest = deadline.saturating_duration_since(Instant::now());
            if left.is_empty() || rest.is_zero() {
                return left;
            }
            state = wait(&self.inner.released, state, rest);
        }
    }
}
