//! The window commands and links, through the focus `Router`: which windows are open and what each shows, who owns
//! which host (a closing window closes the hosts it owns), and which window a `claude-code-manager://` link opens in.

use ccm_domain::Event;
use ccm_domain::backend::chat::ChatInfo;
use ccm_domain::deep_link::DeepLink;
use ccm_domain::machines::focus::RouterInput;
use ccm_domain::machines::queue::QueueInput;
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

    /// The window is gone: every host it owns closes, and what those hosts never read is kept on disk.
    pub(super) fn window_closed(&mut self, key: &str) {
        let Some(window) = WindowKey::parse(key) else { return };
        self.router(RouterInput::Closed { window });
        if self.st.quitting {
            return;
        }
        // The router releases the hosts it saw start; the registry also knows one whose start the router refused.
        let owned: Vec<SessionId> = self.st.registry.slots().filter(|(_, slot)| slot.owner == key).map(|(id, _)| id.clone()).collect();
        for session in owned {
            self.close(&session, QueueInput::Close);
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
