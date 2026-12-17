//! Claude Code Manager's Rune views, design tokens and window wiring over `ccm_core::Backend`: tests point it at
//! fixture folders and recorded CLIs and drive the views under Rune's virtual clock.

#![deny(clippy::unwrap_used, clippy::expect_used)]

pub mod chat;
pub mod list;
pub mod search;
pub mod state;
pub mod tokens;
pub mod transcript;
pub mod update;
pub mod views;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use ccm_core::Backend;
use ccm_domain::window::MAIN_LABEL;
use ccm_domain::{SessionId, SessionKey, WindowKey};
pub use rune;
use rune::{App, AppSpec, MenuItem, Shortcut};
pub use state::{Shared, State};
pub use update::{BuildIdentity, NoopUpdateHost, RELAUNCH_SESSION, UpdateHost, UpdateState, relaunch_args, relaunch_session};

pub const TITLE: &str = "Claude Code Manager";
/// The Rune revision the app is built on, as Settings → About names it; `src/tests.rs` holds it to the workspace pin.
pub const RUNE_REV: &str = "d863b17d";

/// The app on `backend`: its first window, keyed `main#<nonce>`, whose `on_ready` hands its native handle to the
/// shared registry. The binary runs it; tests call `headless_runtime` on it.
pub fn app(backend: Arc<dyn Backend>) -> App<State> {
    app_drawing(backend, views::transcript::capture::render)
}

/// `app` with Copy as image drawn by `draw`.
pub fn app_drawing(backend: Arc<dyn Backend>, draw: state::capture::Draw) -> App<State> {
    app_with(backend, draw, Arc::new(NoopUpdateHost), None)
}

/// The desktop launch: `update` watches the installed bundle, and the first window opens `session` (the one a restart
/// into an update left).
pub fn app_with_update(backend: Arc<dyn Backend>, update: Arc<dyn UpdateHost>, session: Option<SessionKey>) -> App<State> {
    app_with(backend, views::transcript::capture::render, update, session)
}

/// `app_with_update` with Copy as image drawn by `draw`.
pub fn app_with(
    backend: Arc<dyn Backend>,
    draw: state::capture::Draw,
    update: Arc<dyn UpdateHost>,
    session: Option<SessionKey>,
) -> App<State> {
    let shared = Shared::watching(backend, draw, update);
    if let Some(session) = session.as_ref().filter(|s| s.machine != ccm_domain::MachineId::Local) {
        // A remote's list arrives later; its session's commands go there from the first frame.
        shared.locate(session);
    }
    let session = session.map(|s| s.id);
    let key = shared.open_window(MAIN_LABEL, session.clone());
    let (registry, ready) = (Arc::clone(&shared), key.clone());
    window(move || State::new(shared, key, session)).on_ready(move |handle| registry.set_handle(&ready, handle.clone()))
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
        .menu_item(new_window_item())
}

/// The native File › New Window item's id.
pub const NEW_WINDOW_ITEM: &str = "new-window";
/// Its key equivalent, which `keys::on_window_key` also binds.
pub const NEW_WINDOW_KEY: &str = "cmd+n";

/// File › New Window on ⌘N. A key window's own handling sees ⌘N first (`keys_first`); with none, AppKit hands the key to
/// the menu bar, whose items are those of the window focused last.
fn new_window_item() -> MenuItem<State> {
    let item = MenuItem::new("New Window", state::new_window).id(NEW_WINDOW_ITEM).menu("File").keys_first();
    match NEW_WINDOW_KEY.parse::<Shortcut>() {
        Ok(key) => item.key_equivalent(key),
        Err(_) => item,
    }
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

/// `AppSpec` needs a capture-free first state, but every window sets `App::init`, which Rune builds the first state
/// from instead (rune app.rs:1337), so this is never called.
fn detached() -> State {
    unreachable!("every ccm-ui window sets App::init, so Rune never calls AppSpec::init")
}
