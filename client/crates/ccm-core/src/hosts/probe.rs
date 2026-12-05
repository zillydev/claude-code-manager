//! Asking a CLI what it offers before any session of it has run, so a new session's model menu lists its provider's
//! models before the first send. A provider is asked once per run (again after a Settings change if it could not say),
//! when a window shows a session that no host runs and its provider's cached info lists no models; the answer fills
//! the cache, and `Event::ProviderInfo` brings it to every window standing in with that provider's info.

use std::sync::Arc;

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
    /// A window shows `session`: its provider's CLI is asked what it offers if no host runs it, nothing cached lists
    /// its models, and it is neither being asked nor failed to say.
    pub(super) fn want_info(&mut self, session: &SessionId) {
        if self.st.quitting || self.st.registry.slot(session).is_some() {
            return;
        }
        let sessions = self.st.sessions.get(session).map(|s| s.provider);
        let Some(provider) = sessions.or_else(|| self.st.catalog.get(session).map(|(p, _)| *p)) else { return };
        if self.st.infos.get(&provider).is_some_and(|i| !i.models.is_empty()) || self.st.probes.contains_key(&provider) {
            return;
        }
        self.st.probes.insert(provider, Probing::Asking);
        let spec = self.st.launch.probe_spec(provider, session);
        self.probing.push((provider, spec));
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
                if let Some(info) = ChatInfo::with_probed(self.st.infos.get(&provider), ChatInfo { provider, ..info }) {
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
