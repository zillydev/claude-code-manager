//! Claude Code Manager's Rune views, design tokens and window wiring, driven only through
//! `ccm_core::Backend`, so every view runs deterministically on `FakeBackend` under Rune's virtual clock.

#![deny(clippy::unwrap_used, clippy::expect_used)]

pub mod state;
pub mod tokens;
pub mod views;

#[cfg(test)]
mod tests;

use std::sync::{Arc, OnceLock};

use ccm_core::{Backend, FakeBackend};
pub use rune;
use rune::{App, AppSpec, WindowSpec};
pub use state::{LinkOutcome, OpenedWindow, Shared, State};

pub const TITLE: &str = "Claude Code Manager";

/// The app on `backend`: its first window, whose `on_ready` hands the native handle to its state. The
/// binary runs it; tests call `headless_runtime` on it.
pub fn app(backend: Arc<dyn Backend>) -> App<State> {
    let shared = Shared::new(backend);
    let own = Arc::new(OnceLock::new());
    let ready = Arc::clone(&own);
    window(move || State::main(shared, own)).on_ready(move |window| {
        ready.set(window.clone()).ok();
    })
}

/// A further window keyed `key` showing `state`.
pub(crate) fn window_spec(key: String, state: State) -> WindowSpec<State> {
    WindowSpec::from_app(key, window(move || state))
}

/// Every window, the first and each `open_window` one, is built here, so each carries every hook: `open_window`
/// windows are main windows (rune window/spec.rs:1258), and the last one open runs the quit teardown.
fn window(init: impl FnOnce() -> State + 'static) -> App<State> {
    App::new(spec())
        .init(init)
        .on_close_request(state::close_request)
        .on_quit_request(state::quit_request)
        .on_close(state::on_close)
        .on_quit(state::on_quit)
        .on_open_url(state::open_url)
}

fn spec() -> AppSpec<State> {
    AppSpec {
        min_size: Some(tokens::MIN_WINDOW),
        setup: Some(state::setup),
        poll: Some(state::poll),
        ..AppSpec::new(TITLE, tokens::WINDOW, detached, views::view)
    }
}

/// `AppSpec` needs a capture-free first state; `App::init` replaces it with the real one.
fn detached() -> State {
    State::main(Shared::new(Arc::new(FakeBackend::new())), Arc::new(OnceLock::new()))
}
