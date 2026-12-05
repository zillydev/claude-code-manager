//! Claude Code Manager's Rune views, design tokens and window wiring, driven only through
//! `ccm_core::Backend`, so every view runs deterministically on `FakeBackend` under Rune's virtual clock.

#![deny(clippy::unwrap_used, clippy::expect_used)]

pub mod chat;
pub mod list;
pub mod search;
pub mod state;
pub mod tokens;
pub mod transcript;
pub mod views;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use ccm_core::{Backend, FakeBackend};
use ccm_domain::window::MAIN_LABEL;
use ccm_domain::{SessionId, WindowKey};
pub use rune;
use rune::{App, AppSpec};
pub use state::{Shared, State};

pub const TITLE: &str = "Claude Code Manager";
/// The Rune revision the app is built on, as Settings → About names it; `src/tests.rs` holds it to the workspace pin.
pub const RUNE_REV: &str = "86df731b";

/// The app on `backend`: its first window, keyed `main#<nonce>`, whose `on_ready` hands its native handle to the
/// shared registry. The binary runs it; tests call `headless_runtime` on it.
pub fn app(backend: Arc<dyn Backend>) -> App<State> {
    app_drawing(backend, views::transcript::capture::render)
}

/// `app` with Copy as image drawn by `draw`.
pub fn app_drawing(backend: Arc<dyn Backend>, draw: state::capture::Draw) -> App<State> {
    let shared = Shared::new(backend, draw);
    let key = shared.open_window(MAIN_LABEL, None);
    let (registry, ready) = (Arc::clone(&shared), key.clone());
    window(move || State::new(shared, key, None)).on_ready(move |handle| registry.set_handle(&ready, handle.clone()))
}

/// Another window over `shared` showing `session`, with its key: what ⌘N and a link for a new window open through
/// `open_window`, and what a test runs as a second window beside the first.
pub fn another_window(shared: &Arc<Shared>, session: Option<SessionId>) -> (WindowKey, App<State>) {
    let key = shared.open_window("window", session.clone());
    let state = State::new(Arc::clone(shared), key.clone(), session);
    (key, window(move || state))
}

/// Every window, the first and each `open_window` one, is built here, so each carries every hook: `open_window`
/// windows are main windows (rune window/spec.rs:1258), and the last one open runs the quit teardown.
fn window(init: impl FnOnce() -> State + 'static) -> App<State> {
    App::new(spec())
        .chrome(tokens::CHROME)
        .init(init)
        .on_close_request(state::close_request)
        .on_quit_request(state::quit_request)
        .on_close(state::on_close)
        .on_quit(state::on_quit)
        .on_focus(state::on_focus)
        .on_open_url(state::open_url)
}

fn spec() -> AppSpec<State> {
    AppSpec {
        min_size: Some(tokens::MIN_WINDOW),
        setup: Some(state::setup),
        poll: Some(state::poll),
        on_key: Some(state::keys::on_window_key),
        ..AppSpec::new(TITLE, tokens::WINDOW, detached, views::view)
    }
}

/// `AppSpec` needs a capture-free first state; `App::init` replaces it with the real one.
fn detached() -> State {
    let shared = Shared::new(Arc::new(FakeBackend::new()), views::transcript::capture::render);
    let key = shared.open_window(MAIN_LABEL, None);
    State::new(shared, key, None)
}
