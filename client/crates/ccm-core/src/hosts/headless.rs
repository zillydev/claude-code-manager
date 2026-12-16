//! CLI starts and the catalog details the daemon uses to admit a first UI prompt.

use std::path::PathBuf;

use ccm_domain::backend::chat::Applied;
use ccm_domain::session::{Provider, SessionId};

use super::session::Session;
use super::{Hosts, Minted};

impl Hosts {
    pub fn is_minted(&self, id: &SessionId) -> bool {
        self.inner.lock().minted.contains_key(id)
    }

    pub fn admission(&self, id: &SessionId) -> Option<(Provider, String, Applied)> {
        let state = self.inner.lock();
        let (provider, cwd) = state.catalog.get(id).cloned()?;
        let picks = state.sessions.get(id).map(|s| s.wants.applied(provider)).unwrap_or_default();
        Some((provider, cwd?, picks))
    }

    /// A new session in `cwd` on `provider` under `session`, as `NewSession` then `SetProvider` make one: its CLI has
    /// written nothing yet, so its first start starts it fresh (Agy and Codex then rekey it to their own id).
    pub fn mint(&self, session: SessionId, provider: Provider, cwd: String) {
        let mut state = self.inner.lock();
        state.catalog.insert(session.clone(), (provider, Some(cwd.clone())));
        state.minted.insert(session, Minted { cwd, hosted: false });
    }

    /// A session found on disk, which the next `Send` resumes: as `learn` notes a listed one.
    pub fn know(&self, session: SessionId, provider: Provider, cwd: String) {
        let mut state = self.inner.lock();
        state.minted.remove(&session);
        state.catalog.insert(session, (provider, Some(cwd)));
    }

    /// Variables every later start of `session`'s CLI adds to its environment; a running CLI keeps what it started with.
    pub fn set_env(&self, session: &SessionId, env: Vec<(String, String)>) {
        let mut state = self.inner.lock();
        let Some((provider, Some(cwd))) = state.catalog.get(session).cloned() else { return };
        state.sessions.entry(session.clone()).or_insert_with(|| Session::new(provider, PathBuf::from(cwd))).env = env;
    }

    /// The id `session` goes by now: the one its CLI rekeyed it to, else itself.
    pub fn current(&self, session: &SessionId) -> SessionId {
        let state = self.inner.lock();
        state.forwards.get(session).unwrap_or(session).clone()
    }
}
