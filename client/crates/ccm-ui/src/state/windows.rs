//! Opening and focusing further windows through Rune's `open_window`, each keyed by the domain's
//! nonce allocator so a reused label never names an older window.

use std::sync::{Arc, OnceLock};

use ccm_domain::WindowKey;
use rune::WindowHandle;

use super::State;

/// A window this one opened, and the handle that places, focuses and closes it.
pub struct OpenedWindow {
    pub key: WindowKey,
    pub handle: WindowHandle,
}

impl State {
    /// Opens another window over the same shared state, returning its key. Rune starts it at the end of
    /// the turn; a headless run opens nothing, and the handle then has no window number.
    pub fn open_window(&mut self) -> WindowKey {
        let key = self.shared.keys().open("window");
        let own = Arc::new(OnceLock::new());
        let state = State::with_key(Arc::clone(&self.shared), key.clone(), Arc::clone(&own));
        let handle = rune::open_window(crate::window_spec(key.to_string(), state));
        own.set(handle.clone()).ok();
        self.opened.push(OpenedWindow { key: key.clone(), handle });
        key
    }

    /// Asks Rune to bring the window keyed `key` forward; false when this window did not open it.
    pub fn focus_window(&mut self, key: &WindowKey) -> bool {
        let Some(window) = self.opened.iter().find(|w| &w.key == key) else { return false };
        window.handle.focus();
        self.focused = Some(key.clone());
        true
    }
}
