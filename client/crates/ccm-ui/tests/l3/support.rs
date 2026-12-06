//! A runtime per test over a named fake scenario, its elements for the shared lookups, and Rune's real input paths:
//! clicks, keys and drags.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ccm_core::fake::{ScenarioData, scenario_data};
use ccm_core::timing::FAKE_SCENARIO_START;
use ccm_core::{Backend, Command, FakeBackend};
use ccm_domain::backend::chat::{ChatCommand, PromptId};
use ccm_domain::{SessionId, SessionRow, WindowKey};
use ccm_ui::State;
use rune::{App, Color, Env, Key, KeyEvent, Mods, PhysicalInput, Runtime};

#[path = "../shared/gpu_slot.rs"]
pub mod gpu_slot;
#[path = "../shared/elements.rs"]
mod shared;
use shared::Element;
pub use shared::Elements;

pub const NARROW: (f32, f32) = (820.0, 560.0);
/// Device pixels a point in every runtime here, which the drawn instances are measured in.
pub const SCALE: f32 = 2.0;
/// A window every `inbox` row fits in.
pub const TALL: (f32, f32) = (1280.0, 1400.0);

/// Where picture `name` is written for a visual pass, `$CARGO_TARGET_TMPDIR/snaps/<name>.png`, only under
/// `CCM_WRITE_SNAPS=1`: the dev-profile PNG encoder costs about 50 ms a picture, so a plain run writes none.
pub fn snap_path(name: &str) -> Option<PathBuf> {
    let on = std::env::var("CCM_WRITE_SNAPS").as_deref() == Ok("1");
    on.then(|| Path::new(env!("CARGO_TARGET_TMPDIR")).join("snaps").join(format!("{name}.png")))
}

/// The app on scenario `name` at the window's opening size, dark.
pub fn runtime(name: &str) -> Runtime<State> {
    let Some(backend) = FakeBackend::scenario(name) else { panic!("no fake scenario {name:?}") };
    runtime_on(Arc::new(backend))
}

/// Scenario `name` as data, for a test to change before it runs.
pub fn data(name: &str) -> ScenarioData {
    scenario_data(name).unwrap_or_else(|| panic!("no fake scenario {name:?}"))
}

/// The app on `backend`, which the test keeps to inspect.
pub fn runtime_on(backend: Arc<FakeBackend>) -> Runtime<State> {
    runtime_with(backend, ccm_ui::tokens::WINDOW, true)
}

/// The app on `backend` in a window `size` big whose system appearance is dark or light, its first frames run: `poll`
/// has drained the list, settings and meta, and the root has reported the window's width and mounted.
pub fn runtime_with(backend: Arc<FakeBackend>, size: (f32, f32), dark: bool) -> Runtime<State> {
    mounted(strict(ccm_ui::app(backend), size, dark))
}

/// `app` (built on any backend) at the window's opening size, dark, its first frames run.
pub fn runtime_for(app: App<State>) -> Runtime<State> {
    mounted(strict(app, ccm_ui::tokens::WINDOW, true))
}

/// The app on `backend` with its setup run and no frame yet: the view has not mounted, so the window is open to the
/// router but not listening for links.
pub fn unmounted(backend: Arc<FakeBackend>) -> Runtime<State> {
    strict(ccm_ui::app(backend), ccm_ui::tokens::WINDOW, true)
}

/// A second window over `first`'s shared state, as ⌘N builds it, run beside it in its own runtime.
pub fn second_window(first: &Runtime<State>, session: Option<SessionId>) -> (WindowKey, Runtime<State>) {
    let (key, app) = ccm_ui::another_window(first.state.shared(), session);
    (key, mounted(strict(app, ccm_ui::tokens::WINDOW, true)))
}

fn strict(app: App<State>, size: (f32, f32), dark: bool) -> Runtime<State> {
    let mut rt = app.headless_runtime(size, Env::new(dark, SCALE));
    // A paint a release build would have copied stale panics here, naming the subtree.
    rt.set_paint_keep_strict(true);
    rt
}

pub fn mounted(mut rt: Runtime<State>) -> Runtime<State> {
    rt.frame(0.0);
    rt.frame(0.0);
    rt
}

/// One frame on each runtime, so an event one window routed reaches the other.
pub fn frames(rts: &mut [&mut Runtime<State>]) {
    for rt in rts.iter_mut() {
        rt.frame(0.0);
    }
}

/// Starts `session`'s host from `window` with one prompt the fake CLI echoes, and waits until it is idle again.
pub fn start_host(backend: &FakeBackend, session: &SessionId, window: &WindowKey) {
    let send = ChatCommand::Send { prompt: PromptId(format!("p-{session}")), text: "Hello.".into(), images: Vec::new() };
    backend.send(Command::Chat { session: session.clone(), window: window.to_string(), command: send });
    if backend.hooks().wait_settled(session, FAKE_SCENARIO_START).is_none() {
        panic!("{session}'s host never settled");
    }
}

/// A newer turn lands in each of `ids`' files while the app runs, so each reads as unread (`list::unread`).
pub fn newer_turns(rt: &mut Runtime<State>, backend: &FakeBackend, ids: &[SessionId]) {
    let rows: Vec<_> = rt.state.rows().iter().filter(|r| ids.contains(&r.id)).cloned().map(newer).collect();
    backend.hooks().inject_sessions(rows);
    rt.frame(0.0);
}

/// Every listed reply that handed the turn back and runs no host gets a newer turn: a scenario's finished replies read
/// as unread, as they would had they landed while the app ran.
pub fn fresh_replies(rt: &mut Runtime<State>, backend: &FakeBackend) {
    let ids: Vec<SessionId> =
        rt.state.rows().iter().filter(|r| r.awaiting_input && rt.state.activity(&r.id).is_none()).map(|r| r.id.clone()).collect();
    newer_turns(rt, backend, &ids);
}

fn newer(mut row: SessionRow) -> SessionRow {
    let last = row.last_event_ms.unwrap_or(row.mtime_ms);
    (row.last_event_ms, row.mtime_ms) = (Some(last + 1), row.mtime_ms.max(last + 1));
    row
}

/// The commands sent so far that `pick` keeps.
pub fn sent<T>(backend: &FakeBackend, pick: impl Fn(Command) -> Option<T>) -> Vec<T> {
    backend.sent().into_iter().filter_map(pick).collect()
}

pub fn sid(raw: &str) -> SessionId {
    SessionId::new(raw).unwrap_or_else(|e| panic!("{e}"))
}

/// The runtime's laid-out elements, for the shared lookups.
pub fn elements(rt: &Runtime<State>) -> Elements {
    Elements(
        rt.elements()
            .into_iter()
            .map(|e| Element {
                key: e.key,
                path: e.path,
                text: e.text,
                label: e.label,
                top: f64::from(e.rect[1]),
                width: f64::from(e.rect[2]),
                exiting: e.exiting,
            })
            .collect(),
    )
}

/// The key of the focused element, if any.
pub fn focused(rt: &Runtime<State>) -> Option<String> {
    rt.elements().into_iter().find(|e| e.focused && !e.exiting).and_then(|e| e.key)
}

/// A click at the centre of `key`, then a frame for its handler's commit. The frame steps past the double-click
/// interval: presses at one virtual instant count as one multi-click, and the third drops.
pub fn click(rt: &mut Runtime<State>, key: &str) {
    let Some((x, y)) = rt.find(key) else { panic!("nothing keyed {key:?} to click") };
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    let past_double_click = rt.double_click_interval + 0.01;
    rt.frame(past_double_click);
}

/// Wheels the session list until the row keyed `key` lies whole inside it, as a user scrolls to a row before pressing
/// it; a row already in view stays put.
pub fn reveal(rt: &mut Runtime<State>, key: &str) {
    for _ in 0..REVEAL_TRIES {
        let [_, ly, _, lh] = rect(rt, "session-rows");
        let [_, ry, _, rh] = rect(rt, key);
        let by = if ry < ly {
            ly - ry
        } else if ry + rh > ly + lh {
            ly + lh - (ry + rh)
        } else {
            return;
        };
        let Some((x, y)) = rt.find("session-rows") else { panic!("no session list") };
        rt.pointer_move(x, y);
        rt.wheel(x, y, by);
        settle(rt);
    }
    panic!("{key:?} never scrolled into view");
}

const REVEAL_TRIES: usize = 8;

/// A right-click at `x`, `y` (window points), then a frame for its handler's commit.
pub fn right_click_at(rt: &mut Runtime<State>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.0);
}

/// A right-click at the centre of `key`.
pub fn right_click(rt: &mut Runtime<State>, key: &str) {
    let Some((x, y)) = rt.find(key) else { panic!("nothing keyed {key:?} to right-click") };
    right_click_at(rt, x, y);
}

/// The laid-out rect (x, y, w, h) of the live element keyed `key`.
pub fn rect(rt: &Runtime<State>, key: &str) -> [f32; 4] {
    let all = rt.elements();
    let found = all.into_iter().find(|e| e.key.as_deref() == Some(key) && !e.exiting);
    found.map(|e| e.rect).unwrap_or_else(|| panic!("no {key:?}"))
}

/// `click` with `mods` held, as the keyboard reports them to the window, then released.
pub fn click_with(rt: &mut Runtime<State>, key: &str, mods: Mods) {
    rt.physical_input(PhysicalInput::Modifiers(mods));
    click(rt, key);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
}

/// ⌘ as macOS reports it (with `logo`), and ⇧.
pub const CMD: Mods = Mods { cmd: true, logo: true, alt: false, ctrl: false, shift: false };
pub const SHIFT: Mods = Mods { cmd: false, logo: false, alt: false, ctrl: false, shift: true };

/// The laid-out rect (x, y, w, h) of the element keyed `child` under the element keyed `scope`.
pub fn rect_in(rt: &Runtime<State>, scope: &str, child: &str) -> [f32; 4] {
    let all = rt.elements();
    let Some(outer) = all.iter().find(|e| e.key.as_deref() == Some(scope) && !e.exiting) else { panic!("no {scope:?}") };
    let inside = format!("{}/", outer.path);
    let found = all.iter().find(|e| e.path.starts_with(&inside) && e.key.as_deref() == Some(child) && !e.exiting);
    found.map(|e| e.rect).unwrap_or_else(|| panic!("no {child:?} under {scope:?}"))
}

/// The key of the open menu's item labelled `label`.
pub fn menu_item(rt: &Runtime<State>, label: &str) -> String {
    let Some(menu) = rt.state.open_menu_kind() else { panic!("no menu is open") };
    let items = rt.state.menu_items(menu);
    let at = items.iter().position(|i| i.label == label).unwrap_or_else(|| panic!("no {label:?} in {items:?}"));
    ccm_ui::state::menus::item_key(at)
}

/// Frames until two in a row animate nothing, at most a few seconds of them: a frame whose layout handler changed state
/// (the dock's cap from the pane's height) reports nothing moving, and its commit lands only on the next one.
pub fn settle(rt: &mut Runtime<State>) {
    let mut quiet = 0;
    for _ in 0..240 {
        quiet = if rt.frame(FRAME) { 0 } else { quiet + 1 };
        if quiet == 2 {
            break;
        }
    }
}

const FRAME: f64 = 1.0 / 60.0;

/// Presses the first element in view whose label is `label`, as a reader clicks the first such control they see.
pub fn press_labelled(rt: &mut Runtime<State>, label: &str) {
    let found = rt.elements().into_iter().find(|e| !e.exiting && e.visible[3] > 0.0 && e.label.as_deref() == Some(label));
    let Some(e) = found else { panic!("nothing labelled {label:?} in view") };
    let (x, y) = (e.visible[0] + e.visible[2] / 2.0, e.visible[1] + e.visible[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(rt.double_click_interval + 0.01);
    settle(rt);
}

pub fn press(rt: &mut Runtime<State>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(0.0);
}

pub fn cmd(rt: &mut Runtime<State>, c: char) {
    press(rt, Key::Command(c), Mods { cmd: true, ..Mods::default() });
}

pub fn cmd_shift(rt: &mut Runtime<State>, c: char) {
    press(rt, Key::Command(c), Mods { cmd: true, shift: true, ..Mods::default() });
}

pub fn escape(rt: &mut Runtime<State>) {
    press(rt, Key::Escape, Mods::default());
}

pub fn type_text(rt: &mut Runtime<State>, s: &str) {
    press(rt, Key::Text(s.to_owned()), Mods::default());
}

/// A press on `key`'s centre, a move `dx` points across in steps, and the release.
pub fn drag(rt: &mut Runtime<State>, key: &str, dx: f32) {
    let Some((x, y)) = rt.find(key) else { panic!("nothing keyed {key:?} to drag") };
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.0);
    for step in 1..=4 {
        rt.pointer_move(x + dx * step as f32 / 4.0, y);
        rt.frame(0.0);
    }
    rt.pointer_up(x + dx, y);
    rt.frame(0.0);
    rt.frame(0.0);
}

/// The width `key` lays out at.
pub fn width(rt: &Runtime<State>, key: &str) -> f64 {
    elements(rt).width(key).unwrap_or_else(|| panic!("no {key:?}"))
}

/// Whether the last frame drew a fill of `color`, at full opacity, inside the element keyed `key`.
pub fn paints_in(rt: &Runtime<State>, key: &str, color: Color) -> bool {
    let Some([x, y, w, h]) = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).map(|e| e.rect.map(|v| v * SCALE)) else {
        panic!("no {key}")
    };
    let want = if rt.srgb_blend() { color.premul_srgb(1.0) } else { color.premul(1.0) };
    let inside = |[ix, iy, iw, ih]: [f32; 4]| ix >= x - 1.0 && iy >= y - 1.0 && ix + iw <= x + w + 1.0 && iy + ih <= y + h + 1.0;
    rt.instances.iter().any(|i| inside(i.rect) && i.fill.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.002))
}

/// Whether the last frame drew a fill of `color`, at full opacity.
pub fn paints(rt: &Runtime<State>, color: Color) -> bool {
    let want = if rt.srgb_blend() { color.premul_srgb(1.0) } else { color.premul(1.0) };
    rt.instances.iter().any(|i| i.fill.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.002))
}
