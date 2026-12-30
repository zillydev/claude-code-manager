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
pub mod windows;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use ccm_core::Backend;
use ccm_domain::window::{MAIN_LABEL, WindowKind};
use ccm_domain::{SessionId, WindowKey};
pub use rune;
use rune::{App, AppSpec, MenuItem, Shortcut};
pub use state::{Shared, State as SessionState};
pub use update::{
    BuildIdentity, NoopUpdateHost, RELAUNCH_WINDOWS, RelaunchFilters, RelaunchSidebar, RelaunchWindow, UpdateHost, UpdateState,
    relaunch_windows, relaunch_windows_args,
};
pub use windows::{SessionSeed, TodosSeed, WindowShell, WindowSpawn};

pub const TITLE: &str = ccm_domain::window::SESSION_CAPS.title;
/// The Rune revision the app is built on, as Settings → About names it; `src/tests.rs` holds it to the workspace pin.
pub const RUNE_REV: &str = "d863b17d";

/// The app on `backend`: its first window, keyed `main#<nonce>`, whose `on_ready` hands its native handle to the
/// shared registry. The binary runs it; tests call `headless_runtime` on it.
pub fn app(backend: Arc<dyn Backend>) -> App<WindowShell> {
    app_drawing(backend, views::transcript::capture::render)
}

/// `app` with Copy as image drawn by `draw`.
pub fn app_drawing(backend: Arc<dyn Backend>, draw: state::capture::Draw) -> App<WindowShell> {
    app_with(backend, draw, Arc::new(NoopUpdateHost), Vec::new())
}

pub struct AppLaunch {
    pub app: App<WindowShell>,
    pub shared: Arc<Shared>,
}

pub fn app_with_update(backend: Arc<dyn Backend>, update: Arc<dyn UpdateHost>, windows: Vec<RelaunchWindow>) -> AppLaunch {
    launch(backend, views::transcript::capture::render, update, windows)
}

pub fn app_with(
    backend: Arc<dyn Backend>,
    draw: state::capture::Draw,
    update: Arc<dyn UpdateHost>,
    windows: Vec<RelaunchWindow>,
) -> App<WindowShell> {
    launch(backend, draw, update, windows).app
}

fn launch(backend: Arc<dyn Backend>, draw: state::capture::Draw, update: Arc<dyn UpdateHost>, windows: Vec<RelaunchWindow>) -> AppLaunch {
    let shared = Shared::watching(backend, draw, update);
    let seeds: Vec<_> = windows.into_iter().filter_map(windows::Restore::decode).collect();
    for w in &seeds {
        w.spawn.locate(&shared);
    }
    let mut seeds = seeds.into_iter();
    let first = seeds.next().unwrap_or_else(|| windows::Restore::fresh(WindowSpawn::default_for(WindowKind::dock_reopen_kind())));
    let extras = seeds.collect();
    let kind = first.spawn.kind();
    let key = shared.register(MAIN_LABEL, &first.spawn);
    let (owner, registry, ready) = (shared.clone(), shared.clone(), key.clone());
    let mut app = window(kind, move || WindowShell::new(owner, key, first.spawn, extras)).on_ready(move |handle| {
        registry.finish_window_ready(ready.clone(), handle.clone(), first.space);
        registry.start_usage(rune::is_headless());
    });
    if let Some(p) = first.placement {
        app = app.window_placement(p);
    }
    AppLaunch { app, shared }
}

pub fn another_window(shared: &Arc<Shared>, session: Option<SessionId>) -> (WindowKey, App<WindowShell>) {
    another_kind(shared, WindowSpawn::showing(session))
}

pub fn another_kind(shared: &Arc<Shared>, spawn: WindowSpawn) -> (WindowKey, App<WindowShell>) {
    let kind = spawn.kind();
    let caps = kind.capabilities();
    let key = shared.register(if caps.hosts_sessions { "window" } else { caps.slug }, &spawn);
    let state = WindowShell::new(shared.clone(), key.clone(), spawn, Vec::new());
    (key, window(kind, move || state))
}

fn window(kind: WindowKind, init: impl FnOnce() -> WindowShell + 'static) -> App<WindowShell> {
    let caps = kind.capabilities();
    assert!(caps.keeps_app_alive, "independent main windows keep Rune alive");

    let spec = AppSpec {
        min_size: Some(tokens::points(caps.min_size)),
        setup: Some(state::setup),
        poll: Some(state::poll),
        on_key: Some(WindowShell::on_key),
        ..AppSpec::new(caps.title, tokens::points(caps.default_size), detached, views::view)
    };
    let mut app = App::new(spec)
        .chrome(tokens::CHROME)
        .init(init)
        .on_close_request(state::close_request)
        .on_quit_request(state::quit_request)
        .on_close(state::on_close)
        .on_quit(state::on_quit)
        .on_focus(state::on_focus)
        .on_open_url(state::open_url)
        .on_reopen(state::on_reopen);
    if !caps.native_tabbing {
        app = app.macos_window(rune::MacWindowOptions::default().tabbing_mode(rune::MacTabbingMode::Disallowed));
    }
    for &kind in WindowKind::ALL {
        if let Some(m) = kind.capabilities().menu_item {
            let mut item = MenuItem::new(m.label, windows::menu_handler(kind)).id(m.id).menu(m.menu).keys_first();
            if let Ok(key) = m.shortcut.parse::<Shortcut>() {
                item = item.key_equivalent(key);
            }
            app = app.menu_item(item);
        }
    }
    app
}

fn detached() -> WindowShell {
    unreachable!("every window uses App::init")
}
