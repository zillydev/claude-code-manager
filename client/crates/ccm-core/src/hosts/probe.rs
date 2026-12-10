//! Asking a CLI what it offers before any session of it has run, so a new session's model menu lists its provider's
//! models before the first send. A provider is asked once per run (again after a Settings change if it could not say),
//! when a window shows a session that no host runs and its provider's cached info lists no models, or was read at start
//! from before Claude's aliases named their model (either provider's, for a new session no provider is chosen for
//! yet); the answer fills the cache, and `Event::ProviderInfo` brings it to every window standing in with that
//! provider's info.

use std::sync::Arc;

use ccm_domain::Event;
use ccm_domain::backend::chat::ChatInfo;
use ccm_domain::session::{Provider, SessionId};

use super::step::Step;
use super::{Hosts, Inner};
use crate::driver::{DriverError, DriverSpec, ProbeDone};

/// Where asking a provider's CLI stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Probing {
    Asking,
    /// It could not say; it is asked again after a Settings change.
    Failed,
}

impl Hosts {
    /// Asks `provider`'s CLI as `spec` says; its answer comes back through `Step::probed`, from any thread.
    pub(super) fn probe(&self, provider: Provider, spec: DriverSpec) {
        let weak = Arc::downgrade(&self.inner);
        let done: ProbeDone = Box::new(move |answer| {
            if let Some(inner) = weak.upgrade() {
                Inner::probed(inner, provider, answer);
            }
        });
        self.inner.factory.probe(provider, spec, done);
    }
}

impl Inner {
    fn probed(self: Arc<Inner>, provider: Provider, answer: Result<ChatInfo, DriverError>) {
        Hosts { inner: self }.step(|s| s.probed(provider, answer));
    }
}

impl Step<'_> {
    /// A window shows `session`, which no host runs: its provider's CLI is asked what it offers if nothing cached lists
    /// its models and it is neither being asked nor failed to say. An unborn session may run on either provider, so the
    /// windows hear both offers: each cached one at once, each missing one once its CLI answers.
    pub(super) fn want_info(&mut self, session: &SessionId) {
        if self.st.quitting || self.st.registry.slot(session).is_some() {
            return;
        }
        let sessions = self.st.sessions.get(session).map(|s| s.provider);
        match sessions.or_else(|| self.st.catalog.get(session).map(|(p, _)| *p)) {
            Some(provider) => self.ask_cli(provider, session),
            None if self.st.minted.contains_key(session) => {
                for provider in [Provider::Claude, Provider::Agy] {
                    if let Some(info) = self.st.infos.get(&provider).filter(|i| !i.models.is_empty()) {
                        self.emit(Event::ProviderInfo { info: info.clone() });
                    }
                    self.ask_cli(provider, session);
                }
            }
            None => {}
        }
    }

    fn ask_cli(&mut self, provider: Provider, session: &SessionId) {
        let cached = self.st.infos.get(&provider).is_some_and(|i| !i.models.is_empty()) && !self.st.reprobe.contains(&provider);
        if cached || self.st.probes.contains_key(&provider) {
            return;
        }
        match self.st.launch.probe_spec(provider, session) {
            Ok(spec) => {
                self.st.probes.insert(provider, Probing::Asking);
                self.probing.push((provider, spec));
            }
            // A provider this client only reads has no CLI to ask.
            Err(_) => {
                self.st.probes.insert(provider, Probing::Failed);
            }
        }
    }

    /// `provider`'s CLI answered a probe: its models fill the cache where no CLI reported any; listing none counts as
    /// failing to say.
    pub(super) fn probed(&mut self, provider: Provider, answer: Result<ChatInfo, DriverError>) {
        if self.st.quitting {
            return;
        }
        // An answer without models would leave the cache empty and every later showing asking again.
        let answer =
            answer.and_then(|info| if info.models.is_empty() { Err(DriverError::Spawn("it listed no models".into())) } else { Ok(info) });
        match answer {
            Ok(info) => {
                self.st.probes.remove(&provider);
                // A stale cache's models give way; the rest (commands, version, default) stays until a host says more.
                let stale = self.st.reprobe.remove(&provider);
                let cached =
                    self.st.infos.get(&provider).map(|c| if stale { ChatInfo { models: Vec::new(), ..c.clone() } } else { c.clone() });
                if let Some(info) = ChatInfo::with_probed(cached.as_ref(), ChatInfo { provider, ..info }) {
                    self.cache_info(&info);
                }
            }
            Err(err) => {
                self.st.probes.insert(provider, Probing::Failed);
                if !matches!(err, DriverError::Unsupported(_)) {
                    eprintln!("ccm-core: asking {} what it offers: {err}", provider.as_str());
                }
            }
        }
    }
}

/// A cache from before Claude's alias rows named the model they run (`opus` → `claude-opus-5-5`): its chip and rows
/// would show a bare `Opus` until a host of that provider said more.
pub(super) fn predates_resolved(info: &ChatInfo) -> bool {
    info.provider == Provider::Claude && info.models.iter().any(|m| m.resolved.is_none() && !m.id.starts_with("claude-"))
}
