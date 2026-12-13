//! What a client with no windows (the `ccm session` daemon) asks of the host manager besides `Command::Chat`: a new
//! session started under an id it chose, a session found on disk, the environment a session's CLI starts with, and the
//! id a rekeyed session goes by now. Its `Command::Chat`s come from one window it opens and never closes, so the
//! router never releases its hosts.

use std::path::PathBuf;

use ccm_domain::session::{Provider, SessionId};

use super::session::Session;
use super::{Hosts, Minted};

impl Hosts {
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
