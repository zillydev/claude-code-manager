//! The session list's scroll as sessions change under it: read from its top, a session rising to the head of the list
//! shows there and the list stays at its top; scrolled down, the rows being read hold still while one moves above them.
//! A session the window comes to show is scrolled into view once the list holds it: a new one when its first turn lists
//! it, a parent opened from its fork's origin badge at once.

use ccm_domain::Provider;
use ccm_ui::State;
use rune::Runtime;

use crate::support::{Seed, TestApp, click, rect, rect_in, reveal, settle};

/// How far the list is scrolled.
fn offset(rt: &Runtime<State>) -> f32 {
    rect(rt, "session-rows")[1] - rect(rt, "session-list")[1]
}

/// The row drawn first in the list's viewport, and where it sits.
fn first_shown(rt: &Runtime<State>) -> (String, f32) {
    let [_, top, ..] = rect(rt, "session-rows");
    let rows = rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("session:")));
    let shown = rows.filter(|e| e.rect[1] + e.rect[3] > top + 1.0).map(|e| (e.key.unwrap_or_default(), e.rect[1]));
    shown.min_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or_else(|| panic!("no row shows"))
}

fn wheel_list(rt: &mut Runtime<State>, by: f32) {
    let Some((x, y)) = rt.find("session-rows") else { panic!("no session list") };
    rt.pointer_move(x, y);
    rt.wheel(x, y, by);
    settle(rt);
}

/// The lowest-listed Claude fixture, which a turn landing in raises to the head of the list sorted by last turn.
fn lowest(app: &TestApp) -> String {
    let claude = app.rt.state.visible().filter(|r| r.provider == Provider::Claude).map(|r| r.id.to_string()).collect::<Vec<_>>();
    let name = |id: &String| app.ids.iter().find(|(_, v)| *v == id).map(|(name, _)| name.clone());
    claude.iter().rev().find_map(name).unwrap_or_else(|| panic!("no Claude fixture listed"))
}

/// The list as a turn lands in its lowest session: `(offset, first row shown)` before and after, and that session's row.
fn raise_lowest(scroll: f32) -> ((f32, String, f32), (f32, String, f32), String) {
    let mut app = Seed::new().copied().start();
    settle(&mut app.rt);
    if scroll != 0.0 {
        wheel_list(&mut app.rt, -scroll);
    }
    let name = lowest(&app);
    let raised = app.row(&name);
    let at = |rt: &Runtime<State>| {
        let (row, y) = first_shown(rt);
        (offset(rt), row, y)
    };
    let before = at(&app.rt);
    app.land_turn(&name);
    settle(&mut app.rt);
    assert_eq!(app.rt.state.visible().next().map(|r| format!("session:{}", r.id)), Some(raised.clone()), "{name} rose to the head");
    (before, at(&app.rt), raised)
}

#[test]
fn read_from_its_top_the_list_stays_there_and_shows_a_session_rising_to_its_head() {
    let (before, after, raised) = raise_lowest(0.0);
    assert_eq!(before.0, 0.0);
    assert_eq!(after.0, 0.0, "the list stays at its top: no anchoring scrolls it down a row");
    assert_eq!(after.1, raised, "the risen session shows first");
}

#[test]
fn scrolled_down_the_rows_being_read_hold_still_as_a_session_moves_above_them() {
    let (before, after, _) = raise_lowest(300.0);
    assert!(before.0 > 0.0, "scrolled: {before:?}");
    assert_eq!((after.1.as_str(), after.2), (before.1.as_str(), before.2), "the first row read stays where it was");
}

/// Whether `key`'s row lies whole inside the list's viewport.
fn in_view(rt: &Runtime<State>, key: &str) -> bool {
    let [_, top, _, h] = rect(rt, "session-rows");
    let row = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).map(|e| e.rect);
    row.is_some_and(|[_, y, _, rh]| y >= top - 0.5 && y + rh <= top + h + 0.5)
}

#[test]
fn a_new_session_scrolled_away_from_shows_once_its_first_turn_lists_it() {
    let mut app = Seed::new().copied().start();
    settle(&mut app.rt);
    wheel_list(&mut app.rt, -600.0);
    assert!(offset(&app.rt) > 0.0);
    click(&mut app.rt, "new-session");
    app.pump_until("the new session", |rt| rt.state.fresh_session().is_some());
    let made = app.rt.state.active_id().cloned().unwrap_or_else(|| panic!("no new session"));
    let cwd = app.rt.state.fresh_session().map(|(_, cwd)| cwd.to_owned()).unwrap_or_default();
    app.advance_clock(1_000);
    app.land_first_turn(&made, &cwd);
    settle(&mut app.rt);
    let key = format!("session:{made}");
    assert_eq!(app.rt.state.visible().next().map(|r| &r.id), Some(&made), "listed at the head");
    assert!(in_view(&app.rt, &key), "the list scrolls to the new session's row");
}

#[test]
fn a_parent_opened_from_its_forks_origin_badge_scrolls_into_view() {
    let mut app = Seed::new().copied().start();
    settle(&mut app.rt);
    let fork = app.row("lineage-family/fork-a");
    let root = app.row("lineage-family/root");
    reveal(&mut app.rt, &fork);
    // The fork's row at the viewport's top and its parent's out of view, whichever side of it the parent lists.
    for _ in 0..8 {
        if !in_view(&app.rt, &root) {
            break;
        }
        let [_, top, ..] = rect(&app.rt, "session-rows");
        let [_, y, ..] = rect(&app.rt, &fork);
        wheel_list(&mut app.rt, top - y);
        if in_view(&app.rt, &root) {
            wheel_list(&mut app.rt, -40.0);
        }
    }
    assert!(!in_view(&app.rt, &root), "the parent starts out of view");
    let [x, y, w, h] = rect_in(&app.rt, &fork, "origin");
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    app.rt.pointer_move(x, y);
    app.rt.pointer_down(x, y);
    app.rt.pointer_up(x, y);
    settle(&mut app.rt);
    assert_eq!(app.rt.state.active_id(), Some(&app.sid("lineage-family/root")));
    assert!(in_view(&app.rt, &root), "the parent's row scrolls into view");
}
