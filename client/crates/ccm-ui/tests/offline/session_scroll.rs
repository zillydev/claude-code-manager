//! The session list's scroll as rows move under it: at its top a risen session shows; scrolled down, the rows being read
//! hold still through a poll, filter, sort or pick; a session the window comes to show scrolls into view.

use ccm_domain::{Provider, SessionState};
use ccm_ui::WindowShell;
use ccm_ui::list::filter::last_turn_ms;
use ccm_ui::list::{Column, TimeWindow};
use rune::Runtime;

use crate::support::{Seed, TestApp, click, menu_item, new_session, rect, rect_in, reveal, settle};
use crate::test_app::Replay;

/// How far the list is scrolled.
fn offset(rt: &Runtime<WindowShell>) -> f32 {
    rect(rt, "session-rows")[1] - rect(rt, "session-list")[1]
}

/// The row drawn first in the list's viewport, and where it sits.
fn first_shown(rt: &Runtime<WindowShell>) -> (String, f32) {
    let [_, top, ..] = rect(rt, "session-rows");
    let rows = rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("session:")));
    let shown = rows.filter(|e| e.rect[1] + e.rect[3] > top + 1.0).map(|e| (e.key.unwrap_or_default(), e.rect[1]));
    shown.min_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or_else(|| panic!("no row shows"))
}

fn wheel_list(rt: &mut Runtime<WindowShell>, by: f32) {
    let Some((x, y)) = rt.find("session-rows") else { panic!("no session list") };
    rt.pointer_move(x, y);
    rt.wheel(x, y, by);
    settle(rt);
}

/// The lowest-listed Claude fixture, which a turn landing in raises to the head of the list sorted by last turn.
fn lowest(app: &TestApp) -> String {
    let claude = app.rt.state.session().visible().filter(|r| r.provider == Provider::Claude).map(|r| r.id.to_string()).collect::<Vec<_>>();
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
    let at = |rt: &Runtime<WindowShell>| {
        let (row, y) = first_shown(rt);
        (offset(rt), row, y)
    };
    let before = at(&app.rt);
    app.land_turn(&name);
    settle(&mut app.rt);
    assert_eq!(
        app.rt.state.session().visible().next().map(|r| format!("session:{}", r.id)),
        Some(raised.clone()),
        "{name} rose to the head"
    );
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

/// Rows by key, and where each sits.
type Placed = Vec<(String, f32)>;

/// The rows drawn in the list's viewport, top to bottom, and where each sits below the viewport's top.
fn shown(rt: &Runtime<WindowShell>) -> Placed {
    let [_, top, _, h] = rect(rt, "session-rows");
    let rows = rt.elements().into_iter().filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("session:")));
    let mut shown: Placed = rows
        .filter(|e| e.rect[1] + e.rect[3] > top + 1.0 && e.rect[1] < top + h)
        .map(|e| (e.key.unwrap_or_default(), e.rect[1] - top))
        .collect();
    shown.sort_by(|a, b| a.1.total_cmp(&b.1));
    shown.dedup_by(|a, b| a.0 == b.0);
    shown
}

/// Scrolled down with a Claude fixture's row first in view, part of it above the viewport's top: its name and key.
fn scrolled_to_a_claude_row(app: &mut TestApp) -> (String, String) {
    settle(&mut app.rt);
    wheel_list(&mut app.rt, -300.0);
    let claude: Vec<String> =
        app.rt.state.session().visible().filter(|r| r.provider == Provider::Claude).map(|r| r.id.to_string()).collect();
    let named = |key: &str| {
        let id = key.strip_prefix("session:").unwrap_or_default();
        let name = app.ids.iter().find(|(_, v)| *v == id).map(|(name, _)| name.clone());
        name.filter(|_| claude.iter().any(|c| c == id))
    };
    let Some((name, key)) = shown(&app.rt).iter().skip(1).find_map(|(key, _)| named(key).map(|n| (n, key.clone()))) else {
        panic!("no Claude fixture shows")
    };
    let [_, top, ..] = rect(&app.rt, "session-rows");
    let [_, y, ..] = rect(&app.rt, &key);
    wheel_list(&mut app.rt, top - y - 10.0);
    assert_eq!(first_shown(&app.rt).0, key, "{name} shows first");
    (name, key)
}

/// Scrolled down, the first row shown rises to the head of the list as `promote` moves it there: the rows that were
/// shown under it, before and after.
fn promote_first_shown(mut app: TestApp, promote: impl FnOnce(&mut TestApp, &str)) -> (Placed, Placed) {
    let (name, key) = scrolled_to_a_claude_row(&mut app);
    let before: Placed = shown(&app.rt).into_iter().filter(|(k, _)| *k != key).collect();
    assert!(before.len() >= 3, "rows under {name}: {before:?}");
    promote(&mut app, &name);
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().visible().next().map(|r| format!("session:{}", r.id)), Some(key), "{name} rose to the head");
    let after = shown(&app.rt);
    let held = before.iter().map(|(k, _)| after.iter().find(|(a, _)| a == k).cloned().unwrap_or_else(|| (k.clone(), f32::NAN))).collect();
    (before, held)
}

#[test]
fn scrolled_down_the_rows_under_the_first_shown_hold_still_as_it_rises_to_waiting() {
    let app = Seed::new().copied().replay_any(Replay::new("claude-wire/question")).start();
    let (before, after) = promote_first_shown(app, |app, name| {
        app.send(name, "Which one?");
        app.until_host(name, SessionState::AwaitingInput);
    });
    assert_eq!(after, before, "the rows under the risen session hold their places");
}

#[test]
fn scrolled_down_the_rows_under_the_first_shown_hold_still_as_a_turn_raises_it() {
    let app = Seed::new().copied().start();
    let (before, after) = promote_first_shown(app, |app, name| {
        app.advance_clock(60_000);
        app.land_turn(name);
    });
    assert_eq!(after, before, "the rows under the risen session hold their places");
}

/// Replies land in a few fixtures and then `name`, which opens and so is held last among the unread: its key.
fn open_unread(app: &mut TestApp, name: &str) -> String {
    for unread in ["inbox/store", "inbox/notes", "inbox/login", "inbox/dark"].into_iter().filter(|n| *n != name).chain([name]) {
        app.advance_clock(60_000);
        app.land_turn(unread);
    }
    let key = app.row(name);
    click(&mut app.rt, &key);
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().active_id(), Some(&app.sid(name)));
    key
}

/// Sorted by title, the lowest Claude fixture held open among the unread and scrolled to show first, part of it above
/// the viewport's top: its key, and the rows shown under it with where each sits.
fn held_open_row_first_shown(app: &mut TestApp) -> (String, Placed) {
    click(&mut app.rt, Column::Title.key());
    let name = lowest(app);
    let key = open_unread(app, &name);
    let [_, top, ..] = rect(&app.rt, "session-rows");
    let [_, y, ..] = rect(&app.rt, &key);
    wheel_list(&mut app.rt, top - y - 10.0);
    assert_eq!(first_shown(&app.rt).0, key, "{name} shows first");
    let under: Placed = shown(&app.rt).into_iter().filter(|(k, _)| *k != key).collect();
    assert!(under.len() >= 3, "rows under {name}: {under:?}");
    (key, under)
}

/// Where `key`'s row is listed.
fn place(rt: &Runtime<WindowShell>, key: &str) -> Option<usize> {
    rt.state.session().visible().position(|r| key.strip_prefix("session:") == Some(r.id.as_str()))
}

/// Where each of `before`'s rows is drawn now.
fn placed_now(rt: &Runtime<WindowShell>, before: &Placed) -> Placed {
    let after = shown(rt);
    before.iter().map(|(k, _)| after.iter().find(|(a, _)| a == k).cloned().unwrap_or_else(|| (k.clone(), f32::NAN))).collect()
}

#[test]
fn scrolled_down_the_rows_being_read_hold_still_as_opening_one_of_them_lets_the_held_row_settle() {
    let mut app = Seed::new().copied().start();
    let (held, before) = held_open_row_first_shown(&mut app);
    let (other, _) = before[1].clone();
    click(&mut app.rt, &other);
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().active_id().map(|id| format!("session:{id}")), Some(other), "the picked row opens");
    assert!(place(&app.rt, &held) > place(&app.rt, &before[0].0), "the row once open settles among the rest");
    assert_eq!(placed_now(&app.rt, &before), before, "the rows under it hold their places");
}

#[test]
fn scrolled_down_the_rows_being_read_hold_still_as_a_filter_lets_the_held_row_settle() {
    let mut app = Seed::new().copied().start();
    let (held, before) = held_open_row_first_shown(&mut app);
    let now = app.now_ms();
    assert!(app.rt.state.session().rows().iter().all(|r| TimeWindow::Month.admits(last_turn_ms(r), now)), "the month keeps every row");
    click(&mut app.rt, "filter-time");
    let month = menu_item(&app.rt, "Last 30 days");
    click(&mut app.rt, &month);
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().filters.window, Some(TimeWindow::Month));
    assert!(place(&app.rt, &held) > place(&app.rt, &before[0].0), "the filter lets the open row settle among the rest");
    assert_eq!(placed_now(&app.rt, &before), before, "the rows under it hold their places");
}

/// Whether `key`'s row lies whole inside the list's viewport.
fn in_view(rt: &Runtime<WindowShell>, key: &str) -> bool {
    let [_, top, _, h] = rect(rt, "session-rows");
    let row = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).map(|e| e.rect);
    row.is_some_and(|[_, y, _, rh]| y >= top - 0.5 && y + rh <= top + h + 0.5)
}

#[test]
fn scrolled_down_the_rows_being_read_hold_still_as_a_held_row_above_them_settles_below() {
    let mut app = Seed::new().copied().start();
    click(&mut app.rt, Column::Title.key());
    let name = lowest(&app);
    let held = open_unread(&mut app, &name);
    let [_, top, ..] = rect(&app.rt, "session-rows");
    let [_, y, _, h] = rect(&app.rt, &held);
    wheel_list(&mut app.rt, top - y - 2.5 * h);
    assert!(!in_view(&app.rt, &held) && place(&app.rt, &held) < place(&app.rt, &first_shown(&app.rt).0), "{name} above the view");
    let before = shown(&app.rt);
    let (other, _) = before[1].clone();
    click(&mut app.rt, &other);
    settle(&mut app.rt);
    assert!(place(&app.rt, &held) > place(&app.rt, &other), "the row once open settles below the view");
    assert_eq!(placed_now(&app.rt, &before), before, "the rows being read hold their places");
}

#[test]
fn a_row_opened_at_the_views_foot_stays_whole_as_the_held_row_settles_just_above_it() {
    let mut app = Seed::new().copied().start();
    click(&mut app.rt, Column::Title.key());
    let inbox = ["inbox/store", "inbox/notes", "inbox/login", "inbox/dark"].map(|n| app.row(n));
    let order: Vec<String> = app.rt.state.session().visible().map(|r| format!("session:{}", r.id)).filter(|k| !inbox.contains(k)).collect();
    let named = |key: &str| app.ids.iter().find(|(_, id)| key.strip_prefix("session:") == Some(id.as_str())).map(|(n, _)| n.clone());
    let claude = |key: &str| {
        app.rt.state.session().visible().any(|r| r.provider == Provider::Claude && key.strip_prefix("session:") == Some(r.id.as_str()))
    };
    let pick = order.windows(2).skip(12).find_map(|w| Some((named(&w[0]).filter(|_| claude(&w[0]))?, w[1].clone())));
    let Some((name, foot)) = pick else { panic!("no Claude fixture with a row after it, far enough down: {order:?}") };
    let held = open_unread(&mut app, &name);
    reveal(&mut app.rt, &foot);
    let [_, top, _, h] = rect(&app.rt, "session-rows");
    let [_, y, _, rh] = rect(&app.rt, &foot);
    assert!((y + rh - (top + h)).abs() < 1.0, "{foot} is the last whole row: {y} + {rh} against {top} + {h}");
    assert!(!in_view(&app.rt, &held) && place(&app.rt, &held) < place(&app.rt, &first_shown(&app.rt).0), "{name} above the view");
    click(&mut app.rt, &foot);
    settle(&mut app.rt);
    assert_eq!(place(&app.rt, &held).map(|p| p + 1), place(&app.rt, &foot), "{name} settles just above the opened row");
    assert!(in_view(&app.rt, &foot), "the opened row stays whole in view");
}

#[test]
fn scrolled_down_a_projects_rows_hold_still_as_the_sort_reverses() {
    let mut app = Seed::new().copied().start();
    settle(&mut app.rt);
    click(&mut app.rt, Column::Project.key());
    settle(&mut app.rt);
    let listed: Vec<(String, String)> =
        app.rt.state.session().visible().map(|r| (format!("session:{}", r.id), r.project.clone())).collect();
    let block: Vec<String> = listed
        .chunk_by(|a, b| a.1 == b.1)
        .max_by_key(|block| block.len())
        .map(|block| block.iter().map(|(k, _)| k.clone()).collect())
        .unwrap_or_default();
    assert!(block.len() >= 3, "a project with a few sessions: {listed:?}");
    reveal(&mut app.rt, &block[0]);
    let [_, top, ..] = rect(&app.rt, "session-rows");
    let [_, y, ..] = rect(&app.rt, &block[0]);
    wheel_list(&mut app.rt, top - y - 10.0);
    assert_eq!(first_shown(&app.rt).0, block[0], "the project's first row shows first");
    let before: Placed = shown(&app.rt).into_iter().filter(|(k, _)| block.contains(k)).collect();
    assert!(before.len() >= 2, "the project's rows in view: {before:?}");
    click(&mut app.rt, Column::Project.key());
    settle(&mut app.rt);
    assert!(!app.rt.state.session().sort.descending, "the second press reverses the sort");
    assert_eq!(placed_now(&app.rt, &before), before, "the project's rows hold their places");
}

#[test]
fn a_new_session_scrolled_away_from_shows_once_its_first_turn_lists_it() {
    let mut app = Seed::new().copied().start();
    settle(&mut app.rt);
    wheel_list(&mut app.rt, -600.0);
    assert!(offset(&app.rt) > 0.0);
    new_session(&mut app.rt);
    app.pump_until("the new session", |rt| rt.state.session().fresh_session().is_some());
    let made = app.rt.state.session().active_id().cloned().unwrap_or_else(|| panic!("no new session"));
    let cwd = app.rt.state.session().fresh_session().map(str::to_owned).unwrap_or_default();
    app.advance_clock(1_000);
    app.land_first_turn(&made, &cwd);
    settle(&mut app.rt);
    let key = format!("session:{made}");
    assert_eq!(app.rt.state.session().visible().next().map(|r| &r.id), Some(&made), "listed at the head");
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
    assert_eq!(app.rt.state.session().active_id(), Some(&app.sid("lineage-family/root")));
    assert!(in_view(&app.rt, &root), "the parent's row scrolls into view");
}
