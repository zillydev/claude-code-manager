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
use ccm_domain::{SessionId, WindowKey};
pub use rune;
use rune::{App, AppSpec, MenuItem, Shortcut};
pub use state::{Shared, State};
pub use update::{
    BuildIdentity, NoopUpdateHost, RELAUNCH_SESSION, RELAUNCH_WINDOWS, RelaunchFilters, RelaunchSidebar, RelaunchWindow, UpdateHost,
    UpdateState, relaunch_args, relaunch_session, relaunch_windows, relaunch_windows_args,
};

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
    app_with(backend, draw, Arc::new(NoopUpdateHost), Vec::new())
}

/// The desktop launch: `update` watches the installed bundle, and `windows` reopens every window an update restart
/// left (active window first).
pub fn app_with_update(backend: Arc<dyn Backend>, update: Arc<dyn UpdateHost>, windows: Vec<RelaunchWindow>) -> App<State> {
    app_with(backend, views::transcript::capture::render, update, windows)
}

/// `app_with_update` with Copy as image drawn by `draw`.
pub fn app_with(
    backend: Arc<dyn Backend>,
    draw: state::capture::Draw,
    update: Arc<dyn UpdateHost>,
    windows: Vec<RelaunchWindow>,
) -> App<State> {
    let shared = Shared::watching(backend, draw, update);
    for w in &windows {
        for session in w.session.iter().chain(&w.hosted).filter(|s| s.machine != ccm_domain::MachineId::Local) {
            // A remote's list arrives later; its session's commands go there from the first frame.
            shared.locate(session);
        }
    }
    let mut iter = windows.into_iter();
    let first = iter.next().unwrap_or_default();
    let extras: Vec<RelaunchWindow> = iter.collect();
    let session = first.session.map(|s| s.id);
    let first_space = first.space;
    let first_hosted = first.hosted;
    let key = shared.open_window(MAIN_LABEL, session.clone());
    let (registry, ready) = (Arc::clone(&shared), key.clone());
    let mut app = window(move || State::new_restored(shared, key, session, first.sidebar, first.filters, extras, first_hosted)).on_ready(
        move |handle| {
            registry.finish_window_ready(ready.clone(), handle.clone(), first_space, None);
            registry.start_usage(rune::is_headless());
        },
    );
    if let Some(placement) = first.placement.filter(update::valid_placement) {
        app = app.window_placement(placement);
    }
    app
}

/// Another window over `shared` showing `session`, with its key: what ⌘N and a link for a new window open through
/// `open_window`, and what a test runs as a second window beside the first.
pub fn another_window(shared: &Arc<Shared>, session: Option<SessionId>) -> (WindowKey, App<State>) {
    another_window_restored(shared, session, None, None, Vec::new())
}

/// `another_window`, seeded with a restored sidebar, filters, and hosted sessions from an update restart.
pub(crate) fn another_window_restored(
    shared: &Arc<Shared>,
    session: Option<SessionId>,
    sidebar: Option<RelaunchSidebar>,
    filters: Option<RelaunchFilters>,
    hosted: Vec<ccm_domain::SessionKey>,
) -> (WindowKey, App<State>) {
    let key = shared.open_window("window", session.clone());
    let state = State::new_restored(Arc::clone(shared), key.clone(), session, sidebar, filters, Vec::new(), hosted);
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
