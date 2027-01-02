//! The seeds the offline cases start `TestApp` on, its elements for the shared lookups, and Rune's real input paths: clicks,
//! keys and drags.

use std::path::{Path, PathBuf};

use ccm_domain::backend::meta::{MetaDoc, SessionMeta, TagDef};
use ccm_ui::WindowShell;
use rune::{Color, Cursor, Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode, Runtime};

pub use crate::test_app::{Ids, Replay, SCALE, Seed, TestApp, messages};

#[path = "../shared/gpu_slot.rs"]
pub mod gpu_slot;
#[path = "../shared/elements.rs"]
mod shared;
use shared::Element;
pub use shared::Elements;

pub const NARROW: (f32, f32) = (820.0, 560.0);
/// A window every listed row fits in.
pub const TALL: (f32, f32) = (1280.0, 1400.0);

/// Where picture `name` is written for a visual pass, `$CARGO_TARGET_TMPDIR/snaps/<name>.png`, only under
/// `CCM_WRITE_SNAPS=1`: the dev-profile PNG encoder costs about 50 ms a picture, so a plain run writes none.
pub fn snap_path(name: &str) -> Option<PathBuf> {
    let on = std::env::var("CCM_WRITE_SNAPS").as_deref() == Ok("1");
    on.then(|| Path::new(env!("CARGO_TARGET_TMPDIR")).join("snaps").join(format!("{name}.png")))
}

/// The window drawn offscreen and written as `name` under `CCM_WRITE_SNAPS=1` (`support::snap_path`).
pub fn snap(rt: &mut Runtime<WindowShell>, (w, h): (f32, f32), name: &str) {
    use rune::render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer, write_png};
    let Some(path) = snap_path(name) else { return };
    let _slot = gpu_slot::take();
    let gpu = Gpu::test_headless().unwrap_or_else(|| panic!("a picture needs a GPU adapter"));
    let mut renderer = Renderer::new(&gpu.device, OFFSCREEN_FORMAT);
    let (pw, ph) = ((w * SCALE) as u32, (h * SCALE) as u32);
    let target = Offscreen::new(&gpu.device, pw, ph);
    renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, &target, rt);
    write_png(&path, pw, ph, &target.read(&gpu.device)).unwrap_or_else(|e| panic!("writing {}: {e}", path.display()));
}

/// The tags `inbox` defines: one archived, one long.
pub const LONG_TAG: &str = "needs-a-long-investigation-before-the-release";

/// The captured sessions with the Manager's own marks on them: tags (one archived, one long, four on one session),
/// aliases (one in Hebrew), a note and bookmarks on a reply and on a prompt and a reply.
pub fn inbox() -> Seed {
    Seed::new().meta(inbox_meta)
}

pub fn inbox_meta(meta: &mut MetaDoc, ids: &Ids) {
    let tag = |name: &str, color: &str, archived: bool| TagDef { name: name.into(), color: color.into(), archived };
    meta.tags = vec![
        tag("bug", "#f85149", false),
        tag("feature", "#3fb950", false),
        tag("docs", "#58a6ff", false),
        tag("q3", "#d29922", true),
        tag(LONG_TAG, "#a371f7", false),
    ];
    let tags = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
    let alias = |a: &str| Some(a.to_owned());
    let entries = [
        ("inbox/login", SessionMeta { tags: tags(&["bug"]), ..SessionMeta::default() }),
        (
            "inbox/discovery",
            SessionMeta {
                note: alias("Re-run after the cache fix."),
                bookmarks: vec![reply("inbox/discovery", 0)],
                ..SessionMeta::default()
            },
        ),
        ("inbox/dark", SessionMeta { tags: tags(&["feature"]), ..SessionMeta::default() }),
        ("inbox/notes", SessionMeta { alias: alias("Release notes 0.9"), tags: tags(&["docs"]), ..SessionMeta::default() }),
        (
            "inbox/store",
            SessionMeta {
                tags: tags(&["feature", "bug"]),
                bookmarks: vec![prompt("inbox/store", 0), reply("inbox/store", 0)],
                ..SessionMeta::default()
            },
        ),
        ("inbox/links", SessionMeta { alias: alias("תיקון קישורים שבורים"), ..SessionMeta::default() }),
        ("inbox/long-names", SessionMeta { tags: tags(&[LONG_TAG, "bug", "q3", "feature"]), ..SessionMeta::default() }),
        ("inbox/tokens", SessionMeta { alias: alias("Tokens"), ..SessionMeta::default() }),
    ];
    for (name, entry) in entries {
        meta.sessions.insert(id(ids, name).to_owned(), entry);
    }
}

/// The uuid of fixture `name`'s `n`th prompt.
pub fn prompt(name: &str, n: usize) -> String {
    nth(name, n, true)
}

/// The uuid of fixture `name`'s `n`th reply.
pub fn reply(name: &str, n: usize) -> String {
    nth(name, n, false)
}

fn nth(name: &str, n: usize, user: bool) -> String {
    let all = messages(name);
    let found = all.into_iter().filter(|m| m.user == user).nth(n).map(|m| m.uuid);
    found.unwrap_or_else(|| panic!("{name} has no {} {n}", if user { "prompt" } else { "reply" }))
}

/// The text of fixture `name`'s message `uuid`.
pub fn said(name: &str, uuid: &str) -> String {
    let found = messages(name).into_iter().find(|m| m.uuid == uuid).map(|m| m.text);
    found.unwrap_or_else(|| panic!("{name} has no message {uuid}"))
}

pub fn id<'a>(ids: &'a Ids, name: &str) -> &'a str {
    ids.get(name).unwrap_or_else(|| panic!("no fixture session {name:?}"))
}

/// What `busy` holds a turn before: its result, so the reply has streamed and the turn has not ended.
pub const BEFORE_RESULT: &str = "\"type\":\"result\"";

/// `seed` with fixture `name`'s session running: its host plays a recorded turn held before the turn's end (hold
/// `end`), so the sidebar shows it working, a window hosting it refuses to close and the app refuses to quit.
pub fn busy(seed: Seed, name: &str) -> TestApp {
    let mut app = seed.replay(name, Replay::new("claude-wire/turn-reply").hold("end", BEFORE_RESULT)).start();
    app.send(name, "Fix it without a retry.");
    app.hold("end");
    let id = app.sid(name);
    app.pump_until(&format!("{name} running"), |rt| {
        rt.state.session().rows().iter().any(|r| r.id == id && r.state == ccm_domain::SessionState::Running)
    });
    app
}

/// What a held turn waits before to keep its CLI from saying it runs: it has the prompt, and the box's run is still idle.
pub const BEFORE_RUNNING: &str = "\"subtype\":\"session_state_changed\",\"state\":\"running\"";

/// What a Stop sends a Claude CLI.
pub const INTERRUPT: &str = "\"subtype\":\"interrupt\"";

/// `seed` with fixture `name`'s turn running until a Stop: its host plays a recorded turn that streams some text and
/// then waits for the interrupt, which it answers by ending the turn. The CLI's stdin is logged (`TestApp::wire`).
pub fn stoppable(seed: Seed, name: &str) -> TestApp {
    let mut app = seed.replay(name, Replay::new("claude-wire/turn-interrupt-text")).start();
    app.send(name, "Explain it slowly.");
    app.until_host(name, ccm_domain::SessionState::Running);
    app
}

/// Frames until fixture `name`'s CLI has been sent `count` Stops.
pub fn stops_reach(app: &mut TestApp, name: &str, count: usize) {
    let id = app.id(name).to_owned();
    let log = app.config.path().join("cli").join(format!("stdin-{id}.log"));
    let sent = move || std::fs::read_to_string(&log).unwrap_or_default().matches(INTERRUPT).count() >= count;
    assert!(ccm_core::timing::poll_until(crate::test_app::NEVER, sent), "{name}'s CLI never got {count} Stop(s)");
}

/// One frame on each runtime, so an event one window routed reaches the other.
pub fn frames(rts: &mut [&mut Runtime<WindowShell>]) {
    for rt in rts.iter_mut() {
        rt.frame(0.0);
    }
}

/// The runtime's laid-out elements, for the shared lookups.
pub fn elements(rt: &Runtime<WindowShell>) -> Elements {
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
                baseline: None,
                exiting: e.exiting,
            })
            .collect(),
    )
}

/// The key of the focused element, if any.
pub fn focused(rt: &Runtime<WindowShell>) -> Option<String> {
    rt.elements().into_iter().find(|e| e.focused && !e.exiting).and_then(|e| e.key)
}

/// Scrolls a session row, or the archived rows' fold, into the list's view first, as a user does before pressing it.
fn into_view(rt: &mut Runtime<WindowShell>, key: &str) {
    if (key.starts_with("session:") || key == ccm_ui::state::archive::FOLD) && rt.find("session-rows").is_some() {
        reveal(rt, key);
    }
}

/// A click at the centre of `key` (a session row scrolled into view first), then a frame for its handler's commit.
/// The frame steps past the double-click interval: presses at one virtual instant count as one multi-click, and the
/// third drops.
pub fn click(rt: &mut Runtime<WindowShell>, key: &str) {
    into_view(rt, key);
    let Some((x, y)) = rt.find(key) else { panic!("nothing keyed {key:?} to click") };
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    let past_double_click = rt.double_click_interval + 0.01;
    rt.frame(past_double_click);
}

/// "+ New", then, when it offers the folders first (All projects), Enter on the highlighted one.
pub fn new_session(rt: &mut Runtime<WindowShell>) {
    click(rt, "new-session");
    if rt.state.session().open_menu_kind().is_some() {
        press(rt, Key::Enter, Mods::default());
    }
}

/// Wheels the session list until the row keyed `key` lies whole inside it, as a user scrolls to a row before pressing
/// it; a row already in view stays put. A row the list has not mounted yet is scrolled towards by its place in the list.
pub fn reveal(rt: &mut Runtime<WindowShell>, key: &str) {
    for _ in 0..REVEAL_TRIES {
        let [_, ly, _, lh] = rect(rt, "session-rows");
        let mounted = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && !e.exiting).map(|e| e.rect);
        let by = match mounted {
            Some([_, ry, ..]) if ry < ly => ly - ry,
            Some([_, ry, _, rh]) if ry + rh > ly + lh => ly + lh - (ry + rh),
            Some(_) => return,
            None => {
                let s = rt.state.session();
                let index = |k: &str| (0..s.entries_len()).position(|at| s.entry_key(at).as_deref() == Some(k));
                let Some(want) = index(key) else { panic!("{key:?} is not in the list") };
                let shown = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| index(e.key.as_deref()?)).next();
                if shown.is_some_and(|at| at > want) { lh * 0.8 } else { -lh * 0.8 }
            }
        };
        let Some((x, y)) = rt.find("session-rows") else { panic!("no session list") };
        rt.pointer_move(x, y);
        rt.wheel(x, y, by);
        settle(rt);
    }
    panic!("{key:?} never scrolled into view");
}

const REVEAL_TRIES: usize = 16;

/// A right-click at `x`, `y` (window points), then a frame for its handler's commit.
pub fn right_click_at(rt: &mut Runtime<WindowShell>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.0);
}

/// The cursor the window shows with the pointer resting at the centre of `key` (a session row scrolled into view
/// first).
pub fn cursor_over(rt: &mut Runtime<WindowShell>, key: &str) -> Cursor {
    into_view(rt, key);
    let Some((x, y)) = rt.find(key) else { panic!("nothing keyed {key:?} to hover") };
    rt.pointer_move(x, y);
    rt.cursor()
}

/// A right-click at the centre of `key`, a session row scrolled into view first.
pub fn right_click(rt: &mut Runtime<WindowShell>, key: &str) {
    into_view(rt, key);
    let Some((x, y)) = rt.find(key) else { panic!("nothing keyed {key:?} to right-click") };
    right_click_at(rt, x, y);
}

/// The reading column's text box (x, y, w, h): its rect less the room it keeps either side for the jump buttons.
pub fn reading_column(rt: &Runtime<WindowShell>) -> [f32; 4] {
    let [x, y, w, h] = rect(rt, ccm_ui::views::transcript::ROWS);
    let room = ccm_ui::tokens::theme(rt.state.session().config(), true).jump_room();
    [x + room, y, w - 2.0 * room, h]
}

/// The laid-out rect (x, y, w, h) of the live element keyed `key`.
pub fn rect(rt: &Runtime<WindowShell>, key: &str) -> [f32; 4] {
    let all = rt.elements();
    let found = all.into_iter().find(|e| e.key.as_deref() == Some(key) && !e.exiting);
    found.map(|e| e.rect).unwrap_or_else(|| panic!("no {key:?}"))
}

/// `click` with `mods` held, as the keyboard reports them to the window, then released.
pub fn click_with(rt: &mut Runtime<WindowShell>, key: &str, mods: Mods) {
    rt.physical_input(PhysicalInput::Modifiers(mods));
    click(rt, key);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
}

/// ⌘ as macOS reports it (with `logo`), and ⇧.
pub const CMD: Mods = Mods { cmd: true, logo: true, alt: false, ctrl: false, shift: false };
pub const SHIFT: Mods = Mods { cmd: false, logo: false, alt: false, ctrl: false, shift: true };

/// The laid-out rect (x, y, w, h) of the element keyed `child` under the element keyed `scope`.
pub fn rect_in(rt: &Runtime<WindowShell>, scope: &str, child: &str) -> [f32; 4] {
    let all = rt.elements();
    let Some(outer) = all.iter().find(|e| e.key.as_deref() == Some(scope) && !e.exiting) else { panic!("no {scope:?}") };
    let inside = format!("{}/", outer.path);
    let found = all.iter().find(|e| e.path.starts_with(&inside) && e.key.as_deref() == Some(child) && !e.exiting);
    found.map(|e| e.rect).unwrap_or_else(|| panic!("no {child:?} under {scope:?}"))
}

/// The key of the open menu's item labelled `label`.
pub fn menu_item(rt: &Runtime<WindowShell>, label: &str) -> String {
    let Some(menu) = rt.state.session().open_menu_kind() else { panic!("no menu is open") };
    let items = rt.state.session().menu_items(menu);
    let at = items.iter().position(|i| i.label == label).unwrap_or_else(|| panic!("no {label:?} in {items:?}"));
    ccm_ui::state::menus::item_key(at)
}

/// Frames until two in a row animate nothing, at most a few seconds of them: a frame whose layout handler changed state
/// (the dock's cap from the pane's height) reports nothing moving, and its commit lands only on the next one.
pub fn settle(rt: &mut Runtime<WindowShell>) {
    settle_with(|dt| rt.frame(dt));
}

/// The same two quiet frames when a test paints each frame as well as advancing the runtime.
pub fn settle_with(mut frame: impl FnMut(f64) -> bool) {
    let mut quiet = 0;
    for _ in 0..240 {
        quiet = if frame(FRAME) { 0 } else { quiet + 1 };
        if quiet == 2 {
            break;
        }
    }
}

const FRAME: f64 = 1.0 / 60.0;

/// Presses the first element in view whose label is `label`, as a reader clicks the first such control they see.
pub fn press_labelled(rt: &mut Runtime<WindowShell>, label: &str) {
    let found = rt.elements().into_iter().find(|e| !e.exiting && e.visible[3] > 0.0 && e.label.as_deref() == Some(label));
    press_found(rt, found, label);
}

/// Presses the last element in view whose label is `label`: opening a card bottom-up never pushes the next one out of
/// view.
pub fn press_last_labelled(rt: &mut Runtime<WindowShell>, label: &str) {
    let found = rt.elements().into_iter().rfind(|e| !e.exiting && e.visible[3] > 0.0 && e.label.as_deref() == Some(label));
    press_found(rt, found, label);
}

fn press_found(rt: &mut Runtime<WindowShell>, found: Option<rune::ElementInfo>, label: &str) {
    let Some(e) = found else { panic!("nothing labelled {label:?} in view") };
    let (x, y) = (e.visible[0] + e.visible[2] / 2.0, e.visible[1] + e.visible[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(rt.double_click_interval + 0.01);
    settle(rt);
}

pub fn press(rt: &mut Runtime<WindowShell>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(0.0);
}

/// `key` pressed at `code`, as a native host delivers it: a fresh press, or one of a held key's auto-repeats.
pub fn key_down(rt: &mut Runtime<WindowShell>, code: PhysicalKeyCode, key: Key, repeat: bool) {
    let mods = Mods::default();
    let input = PhysicalInput::Key { key: code, mods, pressed: true, repeat, text: None, consumed_mods: Mods::default() };
    rt.physical_key_input(input, KeyEvent { key, mods }, None);
    rt.frame(0.0);
}

pub fn cmd(rt: &mut Runtime<WindowShell>, c: char) {
    press(rt, Key::Command(c), Mods { cmd: true, ..Mods::default() });
}

pub fn cmd_shift(rt: &mut Runtime<WindowShell>, c: char) {
    press(rt, Key::Command(c), Mods { cmd: true, shift: true, ..Mods::default() });
}

pub fn escape(rt: &mut Runtime<WindowShell>) {
    press(rt, Key::Escape, Mods::default());
}

pub fn type_text(rt: &mut Runtime<WindowShell>, s: &str) {
    press(rt, Key::Text(s.to_owned()), Mods::default());
}

/// A press on `key`'s centre, a move `dx` points across in steps, and the release.
pub fn drag(rt: &mut Runtime<WindowShell>, key: &str, dx: f32) {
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
pub fn width(rt: &Runtime<WindowShell>, key: &str) -> f64 {
    elements(rt).width(key).unwrap_or_else(|| panic!("no {key:?}"))
}

/// The colour `key`'s text inside `scope` draws in.
pub fn text_color_in(rt: &Runtime<WindowShell>, scope: &str, key: &str) -> Option<Color> {
    let all = rt.elements();
    let outer = all.iter().find(|e| e.key.as_deref() == Some(scope) && !e.exiting)?.path.clone();
    all.into_iter().find(|e| e.path.starts_with(&format!("{outer}/")) && e.key.as_deref() == Some(key) && !e.exiting)?.text_color
}

/// Whether the last frame drew a fill of `color`, at full opacity, inside the element keyed `key`.
pub fn paints_in(rt: &Runtime<WindowShell>, key: &str, color: Color) -> bool {
    let Some([x, y, w, h]) = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).map(|e| e.rect.map(|v| v * SCALE)) else {
        panic!("no {key}")
    };
    let want = if rt.srgb_blend() { color.premul_srgb(1.0) } else { color.premul(1.0) };
    let inside = |[ix, iy, iw, ih]: [f32; 4]| ix >= x - 1.0 && iy >= y - 1.0 && ix + iw <= x + w + 1.0 && iy + ih <= y + h + 1.0;
    rt.instances.iter().any(|i| inside(i.rect) && i.fill.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.002))
}

/// Whether the last frame drew a fill of `color`, at full opacity.
pub fn paints(rt: &Runtime<WindowShell>, color: Color) -> bool {
    let want = if rt.srgb_blend() { color.premul_srgb(1.0) } else { color.premul(1.0) };
    rt.instances.iter().any(|i| i.fill.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.002))
}

/// `session-meta.json` as the backend last wrote it.
pub fn stored_meta(app: &TestApp) -> MetaDoc {
    let stored = ccm_core::persist::MetaStore::new(app.config.meta_json()).load();
    stored.unwrap_or_else(|e| panic!("session-meta.json: {e}")).doc
}

/// `inbox` on a copy with a sidebar dot of every kind: `inbox/login` running (hold `end`), `inbox/dark` waiting on a
/// question card, `inbox/notes` unread (a reply landed while the app ran), the rest idle.
pub fn every_status(seed: Seed) -> TestApp {
    let seed = seed.copied().replay("inbox/dark", Replay::new("claude-wire/question"));
    let mut app = busy(seed, "inbox/login");
    app.send("inbox/dark", "Which one?");
    app.until_host("inbox/dark", ccm_domain::SessionState::AwaitingInput);
    app.land_turn("inbox/notes");
    app
}

/// `config.json` as the backend last wrote it.
pub fn stored_settings(app: &TestApp) -> ccm_domain::backend::settings::Config {
    ccm_core::persist::ConfigStore::new(app.config.config_json()).load()
}

/// Wheels the transcript until the turn row keyed `key` lies in view, as a reader scrolls to it; one the list has not
/// mounted is scrolled towards by its place in the transcript.
pub fn reveal_turn(rt: &mut Runtime<WindowShell>, key: &str) {
    const SCROLL: &str = "transcript-scroll";
    for _ in 0..64 {
        let [_, vy, _, vh] = rect(rt, SCROLL);
        let mounted = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && !e.exiting).map(|e| e.rect);
        let by = match mounted {
            Some([_, ry, _, rh]) if ry + rh.min(vh) > vy + vh => (vy + vh - (ry + rh.min(vh))).max(-vh),
            Some([_, ry, ..]) if ry < vy => (vy - ry).min(vh),
            Some(_) => return,
            None => {
                let tv = rt.state.session().transcript_view();
                let index = |k: &str| tv.rows().iter().position(|r| r.key == k);
                let Some(want) = index(key) else { panic!("{key:?} is not in the transcript") };
                let shown = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| index(e.key.as_deref()?)).next();
                if shown.is_some_and(|at| at > want) { vh * 0.8 } else { -vh * 0.8 }
            }
        };
        let Some((x, y)) = rt.find(SCROLL) else { panic!("no transcript") };
        rt.pointer_move(x, y);
        rt.wheel(x, y, by);
        settle(rt);
    }
    panic!("{key:?} never scrolled into view");
}
