//! Nothing in the app moves: every change through Rune's real input (a dialog, a menu, a tab, a filter, a hover, a
//! jump) lands in the frame that commits it, and a running session's dot holds still, so the frame after the commit
//! has nothing left to animate.

use ccm_ui::State;
use rune::{Key, Mods, Runtime};

use crate::support::{click, cmd, escape, menu_item, press, rect, runtime, type_text};
use crate::transcript::{FRAME, SCROLL, at_bottom, long, wheel};

/// Fails naming `what`, and every element still in motion, when the frame after its commit still animates or anything
/// is still fading out.
pub fn still(rt: &mut Runtime<State>, what: &str) {
    let animates = rt.frame(FRAME);
    let between = |v: f32| v > 0.0 && v < 1.0;
    let moving: Vec<String> = rt
        .elements()
        .into_iter()
        .filter(|e| e.exiting || e.moving || e.revealing || e.scrolling || between(e.hover) || between(e.press))
        .map(|e| {
            format!(
                "{} (moving {}, revealing {}, scrolling {}, hover {}, press {})",
                e.path, e.moving, e.revealing, e.scrolling, e.hover, e.press
            )
        })
        .collect();
    assert!(!animates && moving.is_empty(), "{what}: the frame after the commit still animates: {moving:#?}");
}

/// Two seconds of frames: any loop on the dot would move its opacity within them.
const PULSE_FRAMES: usize = 120;

fn hover(rt: &mut Runtime<State>, key: &str) {
    let Some((x, y)) = rt.find(key) else { panic!("nothing keyed {key:?} to hover") };
    rt.pointer_move(x, y);
    rt.frame(0.0);
}

#[test]
fn settings_menus_tabs_filters_and_hovers_land_in_the_frame_that_commits_them() {
    let mut rt = runtime("inbox");
    still(&mut rt, "the opened window");

    cmd(&mut rt, ',');
    still(&mut rt, "Settings opening");
    click(&mut rt, "settings-default-mode");
    still(&mut rt, "the mode picker opening");
    escape(&mut rt);
    still(&mut rt, "the mode picker closing");
    click(&mut rt, "settings-close");
    still(&mut rt, "Settings closing");
    assert!(!rt.state.settings_open());

    for tab in ["tab-bookmarks", "tab-find", "tab-open", "tab-sessions"] {
        click(&mut rt, tab);
        still(&mut rt, &format!("switching to {tab}"));
    }

    click(&mut rt, "filter-time");
    still(&mut rt, "the time menu opening");
    let day = menu_item(&rt, "Last 24 hours");
    click(&mut rt, &day);
    still(&mut rt, "a time filter thinning the list");
    click(&mut rt, "filters-clear");
    still(&mut rt, "the filters clearing");
    click(&mut rt, "session-filter");
    type_text(&mut rt, "zz-no-session-says-this");
    still(&mut rt, "the name box emptying the list");
    press(&mut rt, Key::Escape, Mods::default());
    click(&mut rt, "filters-clear");
    still(&mut rt, "the list coming back");

    let row = format!("session:{}", rt.state.rows()[0].id);
    hover(&mut rt, &row);
    still(&mut rt, "a row's hover fill and ⋯");
    hover(&mut rt, "sidebar-handle");
    still(&mut rt, "the pointer leaving the row");
    let [x, y, w, h] = rect(&rt, &row);
    rt.secondary_down(x + w / 2.0, y + h / 2.0);
    rt.secondary_up(x + w / 2.0, y + h / 2.0);
    rt.frame(0.0);
    still(&mut rt, "a row's menu opening");
    escape(&mut rt);
    still(&mut rt, "a row's menu closing");
}

#[test]
fn a_running_sessions_dot_holds_still() {
    let mut rt = runtime("busy");
    assert!(rt.state.rows().iter().any(|r| r.state.is_busy()), "busy runs a session");
    let mut seen = Vec::new();
    for _ in 0..PULSE_FRAMES {
        rt.frame(FRAME);
        seen.extend(rt.elements().into_iter().filter(|e| e.key.as_deref() == Some("status") && !e.exiting).map(|e| e.opacity));
    }
    assert!(!seen.is_empty(), "a status dot draws");
    assert!(seen.iter().all(|&o| o == 1.0), "a running dot's opacity moves: {seen:?}");
    still(&mut rt, "a running session's dot");
}

/// The transcript's scroll offset as the last frame drew it.
fn offset(rt: &Runtime<State>) -> f32 {
    let scroll = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(SCROLL));
    scroll.map(|e| e.scrolled[1]).unwrap_or_else(|| panic!("no {SCROLL}"))
}

/// Presses `key` and fails unless the transcript is at `want`'s end in the frame of the press and stays there, nothing
/// moving, while the virtual list mounts the rows around it over the next frames.
fn jumps(rt: &mut Runtime<State>, key: &str, want: impl Fn(&Runtime<State>) -> bool) {
    click(rt, key);
    let landed = offset(rt);
    assert!(want(rt), "{key}: the commit frame shows the transcript at {landed}, short of its end");
    for _ in 0..PULSE_FRAMES {
        let more = rt.frame(FRAME);
        assert_eq!(offset(rt), landed, "{key}: the scroll moved after the frame that committed the jump");
        assert!(rt.elements().iter().all(|e| !e.moving && !e.scrolling), "{key}: something still moves");
        if !more {
            return;
        }
    }
    panic!("{key}: the list never settled");
}

#[test]
fn the_jump_buttons_land_in_the_frame_that_commits_them() {
    let (_backend, mut rt) = long();
    wheel(&mut rt, 2000.0);
    jumps(&mut rt, "jump-top", |rt| offset(rt) == 0.0);
    jumps(&mut rt, "jump-latest", at_bottom);
}
