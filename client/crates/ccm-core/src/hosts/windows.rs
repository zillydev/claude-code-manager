//! The window commands and links, through the focus `Router`: which windows are open and what each shows, each host's
//! home window (a closing window's hosts move to one that stays; a detached host has no home), and which window
//! a `claude-code-manager://` link opens in.

use ccm_domain::Event;
use ccm_domain::backend::chat::ChatInfo;
use ccm_domain::deep_link::DeepLink;
use ccm_domain::machines::focus::RouterInput;
use ccm_domain::session::SessionId;
use ccm_domain::window::WindowKey;

use super::step::Step;
use crate::util::now_ms;

impl Step<'_> {
    pub(super) fn window_opened(&mut self, key: &str, window_number: Option<i64>) {
        if let Some(window) = WindowKey::parse(key) {
            self.router(RouterInput::Opened { window, window_number });
        }
    }

    /// The window hears events from now on, each provider's cached models first: its panel names another provider's
    /// default model before any session of that provider is shown.
    pub(super) fn window_listening(&mut self, key: &str) {
        let Some(window) = WindowKey::parse(key) else { return };
        self.router(RouterInput::Listening { window });
        let cached: Vec<ChatInfo> = self.st.infos.values().filter(|i| !i.models.is_empty()).cloned().collect();
        for info in cached {
            self.emit(Event::ProviderInfo { info });
        }
    }

    pub(super) fn window_focused(&mut self, key: &str) {
        if let Some(window) = WindowKey::parse(key) {
            self.router(RouterInput::Focused { window });
        }
    }

    pub(super) fn window_shows(&mut self, key: &str, session: Option<SessionId>) {
        if let Some(window) = WindowKey::parse(key) {
            self.router(RouterInput::Shows { window, session });
        }
    }

    /// Re-homes live sessions and remembers ended sessions' last window after a restart or daemon hot-swap.
    pub(super) fn window_claim_hosts(&mut self, key: &str, sessions: Vec<SessionId>) {
        let Some(window) = WindowKey::parse(key) else { return };
        for session in sessions {
            let session = self.st.forwards.get(&session).cloned().unwrap_or(session);
            let live = self.st.registry.slot(&session).is_some_and(|slot| {
                matches!(
                    slot.phase,
                    ccm_domain::backend::chat::HostPhase::Starting
                        | ccm_domain::backend::chat::HostPhase::Live
                        | ccm_domain::backend::chat::HostPhase::Closing
                )
            });
            if !live {
                self.router(RouterInput::RememberHome { session, window: window.clone() });
                continue;
            }
            let run = self.st.sessions.get(&session).map(|s| s.state()).unwrap_or_default();
            self.router(RouterInput::HostClaimed { session, window: window.clone(), run });
        }
    }

    /// The window is gone: its hosts move home to a window that stays, or lose their home.
    pub(super) fn window_closed(&mut self, key: &str) {
        if let Some(window) = WindowKey::parse(key) {
            self.router(RouterInput::Closed { window });
        }
    }

    pub(super) fn open_url(&mut self, url: &str) {
        if self.st.quitting {
            return;
        }
        match DeepLink::parse(url) {
            Ok(DeepLink::Session(session)) => self.router(RouterInput::Link { session, now_ms: now_ms() }),
            Err(err) => self.emit(Event::LinkRefused { url: url.to_string(), reason: err.to_string() }),
        }
    }
}
