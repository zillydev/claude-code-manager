//! Spawned workers through the app's real input paths: their owner alone lists in the sidebar and says what they do, the
//! Workers popover (⌘J) draws their tree, an open worker stands under its path, and a message or Keep in sidebar gives it
//! a row of its own.

mod elsewhere;
pub mod family;
mod popover;
mod view;

use ccm_domain::SessionState;
use ccm_ui::WindowShell;
use rune::{Key, Mods, Runtime};

use crate::support::{BEFORE_RESULT, Replay, Seed, TALL, TestApp, click, elements, press, rect, rect_in, reveal, settle, text_color_in};
use family::{MIN, ROOT, family, small, worker};

/// A turn held before its end, so its session keeps running until `hold` is released.
pub fn running(seed: Seed, name: &str, hold: &str) -> Seed {
    seed.replay(name, Replay::new("claude-wire/turn-reply").hold(hold, BEFORE_RESULT))
}

/// A turn that asks the user a question.
pub fn asking(seed: Seed, name: &str) -> Seed {
    seed.replay(name, Replay::new("claude-wire/question"))
}

/// Prompts fixture `name` as its supervisor does, without this app's composer, until its host is `state`.
pub fn prompt(app: &mut TestApp, name: &str, state: SessionState) {
    app.send(name, "Go on.");
    app.until_host(name, state);
    settle(&mut app.rt);
}

pub fn listed(rt: &Runtime<WindowShell>, id: &str) -> bool {
    rt.state.session().visible().any(|r| r.id.as_str() == id)
}

/// What `row` says of its workers.
pub fn count(app: &TestApp, name: &str) -> Option<String> {
    elements(&app.rt).text_in(&app.row(name), "workers-count").map(str::to_owned)
}

pub fn status(app: &TestApp, name: &str) -> Option<String> {
    elements(&app.rt).label_in(&app.row(name), "status").map(str::to_owned)
}

/// Presses the element keyed `child` inside fixture `name`'s row.
pub fn click_in(app: &mut TestApp, name: &str, child: &str) {
    let row = app.row(name);
    reveal(&mut app.rt, &row);
    let [x, y, w, h] = rect_in(&app.rt, &row, child);
    app.rt.pointer_move(x + w / 2.0, y + h / 2.0);
    app.rt.pointer_down(x + w / 2.0, y + h / 2.0);
    app.rt.pointer_up(x + w / 2.0, y + h / 2.0);
    settle(&mut app.rt);
}

pub fn key(rt: &mut Runtime<WindowShell>, key: Key) {
    press(rt, key, Mods::default());
    settle(rt);
}

#[test]
fn only_owners_list_and_the_footer_counts_the_workers_apart() {
    let mut app = family(small()).size(TALL).start();
    for w in small() {
        assert!(!listed(&app.rt, app.id(&w.name)), "{} is under its owner", w.name);
    }
    assert_eq!((count(&app, ROOT).as_deref(), status(&app, ROOT).as_deref()), (Some("5"), Some("idle")));
    let sessions = app.rt.state.session().rows().len() - 5;
    let says = |app: &TestApp| elements(&app.rt).text("count").map(str::to_owned);
    assert_eq!(says(&app), Some(format!("{sessions}/{sessions} sessions · 5 workers")));
    app.advance_clock(MIN);
    app.land_turn("Rows");
    assert_eq!(status(&app, ROOT).as_deref(), Some("idle"), "a worker's reply is its supervisor's to read");
    assert!(!listed(&app.rt, app.id("Rows")));
    let one = family(vec![worker("Rows", ROOT, MIN)]).start();
    assert!(says(&one).unwrap().ends_with(" sessions · 1 worker"));
    assert!(!says(&TestApp::read_only()).unwrap().contains("worker"), "none, so nothing is said");
}

#[test]
fn a_row_is_as_tall_with_workers_as_without() {
    let (with, without) = (family(small()).size(TALL).start(), family(Vec::new()).size(TALL).start());
    let height = |app: &TestApp| rect(&app.rt, &app.row(ROOT))[3];
    assert_eq!(height(&with), height(&without));
}

#[test]
fn an_idle_owner_reads_as_background_while_a_worker_runs_and_an_unread_reply_still_wins() {
    let mut app = running(family(small()).size(TALL), "Rows", "end").start();
    prompt(&mut app, "Rows", SessionState::Running);
    app.hold("end");
    assert_eq!((count(&app, ROOT).as_deref(), status(&app, ROOT).as_deref()), (Some("1/5"), Some("background")));
    app.advance_clock(MIN);
    app.land_turn(ROOT);
    assert_eq!(status(&app, ROOT).as_deref(), Some("unread"));
    let row = app.row(ROOT);
    let place = |app: &TestApp| app.rt.state.session().visible().position(|r| r.id == app.sid(ROOT));
    let before = place(&app);
    click(&mut app.rt, &row);
    settle(&mut app.rt);
    assert_eq!(status(&app, ROOT).as_deref(), Some("background"), "reading it leaves the worker's");
    assert_eq!(place(&app), before, "and keeps the row under the pointer");
    app.release("end");
    app.until_host("Rows", SessionState::Idle);
    settle(&mut app.rt);
    assert_eq!((count(&app, ROOT).as_deref(), status(&app, ROOT).as_deref()), (Some("5"), Some("idle")));
}

#[test]
fn a_count_draws_in_one_colour_on_the_row_and_in_the_header() {
    let mut app = asking(running(family(small()).size(TALL), "Build phase", "end"), "Rows").start();
    let root = app.sid(ROOT);
    app.rt.update(|s, _| s.session_mut().select(&root));
    settle(&mut app.rt);
    let p = ccm_ui::tokens::palette(true);
    let inks = |app: &TestApp| (text_color_in(&app.rt, &app.row(ROOT), "workers-count"), text_color_in(&app.rt, "header-workers", "value"));
    assert_eq!(inks(&app), (Some(p.muted), Some(p.muted)), "at rest");
    prompt(&mut app, "Build phase", SessionState::Running);
    assert_eq!((count(&app, ROOT).as_deref(), inks(&app)), (Some("1/5"), (Some(p.at_work(false)), Some(p.at_work(false)))));
    prompt(&mut app, "Rows", SessionState::AwaitingInput);
    assert_eq!((count(&app, ROOT).as_deref(), inks(&app)), (Some("2/5"), (Some(p.at_work(true)), Some(p.at_work(true)))));
}

#[test]
fn a_worker_waiting_on_a_running_supervisor_escalates_after_two_minutes_without_an_event() {
    let seed = asking(running(family(small()).size(TALL), "Build phase", "end"), "Rows");
    let mut app = seed.start();
    prompt(&mut app, "Build phase", SessionState::Running);
    prompt(&mut app, "Rows", SessionState::AwaitingInput);
    let asked = app.now_ms();
    assert_eq!((count(&app, ROOT).as_deref(), status(&app, ROOT).as_deref()), (Some("2/5"), Some("background")));
    let row = app.row(ROOT);
    app.pump_until("the wait to reach the user", |rt| elements(rt).label_in(&row, "status") == Some("waiting for you"));
    let waited = app.now_ms() - asked;
    assert!((119_000..125_000).contains(&waited), "woken by its own timer after {waited} ms");
    assert_eq!(count(&app, ROOT).as_deref(), Some("1 waiting"));
    assert_eq!(app.rt.state.session().visible().next().map(|r| r.id.clone()), Some(app.sid(ROOT)), "above everything else");
}

#[test]
fn a_worker_waiting_on_an_idle_supervisor_escalates_at_once_and_its_badge_opens_it_on_top() {
    let mut app = asking(family(small()).size(TALL), "Rows").start();
    prompt(&mut app, "Rows", SessionState::AwaitingInput);
    assert_eq!((count(&app, ROOT).as_deref(), status(&app, ROOT).as_deref()), (Some("1 waiting"), Some("waiting for you")));
    click_in(&mut app, ROOT, "workers");
    assert_eq!(app.rt.state.session().active_id(), Some(&app.sid(ROOT)));
    let first = app.rt.state.session().worker_entries().into_iter().next().map(|e| e.key);
    assert_eq!(first, Some(ccm_ui::list::workers::Key::Worker(app.sid("Rows"))));
    let line = format!("worker:{}", app.id("Rows"));
    assert!(elements(&app.rt).text_in(&line, "waiting").is_some_and(|t| t.starts_with("waiting")));
}

#[test]
fn a_deleted_parents_workers_stay_hidden_from_the_sidebar_until_kept() {
    let orphans = vec![worker("Rows", family::GONE, 5 * MIN), worker("Header", family::GONE, 6 * MIN), worker("Deep", "Rows", 7 * MIN)];
    let mut app = family(orphans).size(TALL).start();
    assert!(!listed(&app.rt, app.id(family::GONE)), "no placeholder row for a deleted parent");
    for name in ["Rows", "Header", "Deep"] {
        assert!(!listed(&app.rt, app.id(name)), "{name} stays hidden from the top level");
    }
    assert!(!elements(&app.rt).text("count").unwrap_or_default().contains("worker"), "footer counts only listed owners' workers");
    // Still reachable by direct id (deep link or Find), and Keep in sidebar via the header menu promotes it.
    let rows = app.sid("Rows");
    app.rt.update(|s, _| s.session_mut().select(&rows));
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().active_id(), Some(&rows));
    crate::support::right_click(&mut app.rt, "session-header");
    click(&mut app.rt, "action-keep");
    assert!(listed(&app.rt, app.id("Rows")), "kept orphan enters the sidebar");
    assert!(!listed(&app.rt, app.id("Deep")), "its own unpromoted child stays attached under it");
}

#[test]
fn the_narrowest_sidebar_keeps_the_workers_inside_the_row() {
    let seed = asking(family(small()).settings(|c| c.ui.sidebar_width = 200), "Rows");
    let mut app = seed.start();
    prompt(&mut app, "Rows", SessionState::AwaitingInput);
    let (row, badge) = (rect(&app.rt, &app.row(ROOT)), rect_in(&app.rt, &app.row(ROOT), "workers"));
    assert!(badge[0] >= row[0] && badge[0] + badge[2] <= row[0] + row[2], "{badge:?} in {row:?}");
    assert_eq!(count(&app, ROOT).as_deref(), Some("1 waiting"));
}

#[test]
fn hovering_an_unselected_rows_workers_badge_paints_a_distinct_highlight() {
    let mut app = family(small()).size(TALL).start();
    assert_ne!(app.rt.state.session().active_id(), Some(&app.sid(ROOT)));
    let row = app.row(ROOT);
    let b = rect_in(&app.rt, &row, "workers");
    app.rt.pointer_move(b[0] + b[2] / 2.0, b[1] + b[3] / 2.0);
    settle(&mut app.rt);
    let p = ccm_ui::tokens::palette(true);
    assert!(crate::support::paints_in(&app.rt, &row, p.hover), "the unselected row takes hover");
    assert!(crate::support::paints_in(&app.rt, &row, p.bg), "the badge stands out on top of the hovered row");
}
