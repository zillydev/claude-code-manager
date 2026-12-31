//! The Workers popover over 86 workers two deep: what it opens on, its folds, its keys and its filter.

use ccm_domain::SessionState;
use ccm_domain::backend::settings::FONT_SIZE_RANGE;
use ccm_ui::WindowShell;
use ccm_ui::list::workers::Key as Line;
use ccm_ui::tokens::size::DETAILS_W;
use ccm_ui::tokens::{MIN_WINDOW, WINDOW};
use rune::{Key, Runtime};

use super::family::{GONE, MIN, ROOT, Worker, eighty_six, family, small, worker};
use super::{asking, key, prompt, running};
use crate::support::{NARROW, TALL, TestApp, click, cmd, elements, escape, focused, rect, settle};
use crate::transcript::open;

/// The popover's lines as drawn, each indented by its depth.
fn lines(rt: &Runtime<WindowShell>) -> Vec<String> {
    let tree = elements(rt);
    let says = |line: &Line| match line {
        Line::Worker(id) => tree.text_in(&format!("worker:{id}"), "name").map(str::to_owned),
        Line::Finished(None) => tree.text_in("workers-finished", "says").map(str::to_owned),
        Line::Finished(Some(id)) => tree.text_in(&format!("workers-finished:{id}"), "says").map(str::to_owned),
    };
    let entries = rt.state.session().worker_entries();
    entries
        .iter()
        .map(|e| format!("{}{}", "  ".repeat(e.depth), says(&e.key).unwrap_or_else(|| panic!("{:?} is not drawn", e.key))))
        .collect()
}

/// The line the keys are on.
fn cursor(rt: &Runtime<WindowShell>) -> Option<String> {
    let entries = rt.state.session().worker_entries();
    let at = rt.state.session().worker_cursor(&entries)?;
    Some(lines(rt)[at].trim().to_owned())
}

fn opened(app: &mut TestApp, name: &str) {
    open(app, name);
    cmd(&mut app.rt, 'j');
    settle(&mut app.rt);
}

#[test]
fn eighty_six_workers_open_on_what_runs_with_the_rest_folded() {
    let seed = running(running(family(eighty_six()).size(TALL), "Build phase", "phase"), "Sidebar rows", "rows");
    let mut app = asking(seed, "Phase 2 step 3").start();
    prompt(&mut app, "Build phase", SessionState::Running);
    prompt(&mut app, "Sidebar rows", SessionState::Running);
    prompt(&mut app, "Phase 2 step 3", SessionState::AwaitingInput);
    opened(&mut app, ROOT);
    let tree = elements(&app.rt);
    assert_eq!(tree.text("workers-title"), Some("Workers · 86"));
    assert_eq!((tree.text("workers-running"), tree.text("workers-waiting")), (Some("2 running"), Some("· 1 waiting")));
    assert_eq!(tree.text_in("header-workers", "value"), Some("3/86"));
    let folded = ["Phase 2 step 3", "Build phase", "  Sidebar rows", "  25 finished in Build phase", "4 finished · 54 workers below"];
    assert_eq!(lines(&app.rt), folded);
    let (pop, header) = (rect(&app.rt, "workers-popover"), rect(&app.rt, "session-header"));
    assert_eq!(pop[2], DETAILS_W);
    assert!(pop[1] >= header[1] + header[3] && pop[0] + pop[2] <= header[0] + header[2], "{pop:?} under {header:?}");
    click(&mut app.rt, "workers-finished");
    settle(&mut app.rt);
    let open = lines(&app.rt);
    assert_eq!(open.len(), folded.len() + 4, "the four orchestrators, their own workers still folded: {open:?}");
    let phase = format!("worker:{}/fold", app.id("Phase 1"));
    click(&mut app.rt, &phase);
    settle(&mut app.rt);
    assert_eq!(lines(&app.rt).len(), folded.len() + 4 + 14);
    assert!(app.rt.state.session().workers_open(), "a fold opens no session");
}

#[test]
fn a_long_name_gives_way_and_its_model_stays_whole_at_every_window_size() {
    const LONG: &str = "Review the auth patch for the session refresh race, its retries and the sign-in tests";
    for font_size in [14, FONT_SIZE_RANGE.1] {
        for size in [WINDOW, NARROW, MIN_WINDOW] {
            let long = Worker { model: "claude-sonnet-5-5", ..worker(LONG, "Build phase", 6 * MIN) };
            let seed = family(vec![worker("Build phase", ROOT, 5 * MIN), long]).size(size);
            let mut app = asking(seed.settings(move |c| c.typography.font_size = font_size), LONG).start();
            prompt(&mut app, LONG, SessionState::AwaitingInput);
            let root = app.sid(ROOT);
            app.rt.update(|s, _| s.session_mut().select(&root));
            app.until_shown(&root);
            cmd(&mut app.rt, 'j');
            settle(&mut app.rt);
            let line = format!("worker:{}", app.id(LONG));
            let drawn = app.rt.elements();
            let part = |key: &str| drawn.iter().find(|e| e.key.as_deref() == Some(key) && e.path.contains(&line)).unwrap();
            let (name, model, pop) = (part("name"), part("model"), rect(&app.rt, "workers-popover"));
            let whole = |e: &rune::ElementInfo| !e.text_cut && e.text_size.is_some_and(|text| text[0] <= e.rect[2] + 0.5);
            assert!(whole(model), "{font_size}pt at {size:?}: the model is whole: {:?} in {:?}", model.text_size, model.rect);
            assert!(name.text_cut || size != MIN_WINDOW, "{font_size}pt: the name gives way in the smallest window: {:?}", name.rect);
            assert!(name.rect[2] >= 80.0 && name.rect[0] + name.rect[2] <= model.rect[0], "{font_size}pt at {size:?}: {:?}", name.rect);
            let tail = part("waiting").rect;
            assert!(tail[0] + tail[2] <= pop[0] + pop[2], "{font_size}pt at {size:?}: {tail:?} inside {pop:?}");
        }
    }
}

#[test]
fn with_every_worker_finished_the_direct_ones_show_and_their_own_stay_folded() {
    let mut app = family(small()).size(TALL).start();
    opened(&mut app, ROOT);
    assert_eq!(lines(&app.rt), ["Build phase", "Lint sweep", "Docs phase"]);
    assert_eq!(elements(&app.rt).text_in("header-workers", "value"), Some("5"));
    assert!(!elements(&app.rt).has("workers-running"));
}

#[test]
fn the_arrows_move_fold_and_unfold_and_return_opens() {
    let mut app = family(small()).size(TALL).start();
    opened(&mut app, ROOT);
    let rt = &mut app.rt;
    assert_eq!(cursor(rt), None, "nothing is marked until a key moves");
    key(rt, Key::Down);
    assert_eq!(cursor(rt).as_deref(), Some("Build phase"));
    key(rt, Key::Right);
    assert_eq!(lines(rt), ["Build phase", "  Rows", "  Header", "Lint sweep", "Docs phase"]);
    key(rt, Key::Down);
    assert_eq!(cursor(rt).as_deref(), Some("Rows"));
    key(rt, Key::Left);
    assert_eq!(cursor(rt).as_deref(), Some("Build phase"), "left leaves a leaf for its parent");
    key(rt, Key::Left);
    assert_eq!(lines(rt), ["Build phase", "Lint sweep", "Docs phase"]);
    for _ in 0..5 {
        key(rt, Key::Down);
    }
    assert_eq!(cursor(rt).as_deref(), Some("Docs phase"), "the last line holds");
    key(rt, Key::Up);
    key(rt, Key::Enter);
    assert_eq!(app.rt.state.session().active_id(), Some(&app.sid("Lint sweep")));
    assert!(!app.rt.state.session().workers_open(), "the transcript it opened is in view");
}

#[test]
fn command_j_escape_and_a_press_outside_close_it_and_without_workers_it_does_nothing() {
    let mut app = family(small()).size(TALL).start();
    cmd(&mut app.rt, 'j');
    assert!(!app.rt.state.session().workers_open(), "no session is open");
    open(&mut app, "inbox/dark");
    cmd(&mut app.rt, 'j');
    assert!(!app.rt.state.session().workers_open() && !elements(&app.rt).has("header-workers"), "it spawned none");
    opened(&mut app, ROOT);
    assert!(elements(&app.rt).has("workers-popover"));
    cmd(&mut app.rt, 'j');
    assert!(!app.rt.state.session().workers_open());
    click(&mut app.rt, "header-workers");
    assert!(app.rt.state.session().workers_open());
    escape(&mut app.rt);
    assert!(!app.rt.state.session().workers_open());
    click(&mut app.rt, "header-workers");
    app.rt.pointer_move(700.0, 1300.0);
    app.rt.pointer_down(700.0, 1300.0);
    app.rt.pointer_up(700.0, 1300.0);
    settle(&mut app.rt);
    assert!(!app.rt.state.session().workers_open());
}

#[test]
fn opening_on_a_deep_worker_reveals_its_branch_and_marks_it_checked() {
    let mut app = family(eighty_six()).size(TALL).start();
    let step = app.sid("Phase 3 step 1");
    app.rt.update(|s, _| s.session_mut().select(&step));
    settle(&mut app.rt);
    cmd(&mut app.rt, 'j');
    settle(&mut app.rt);
    let line = format!("worker:{}", app.id("Phase 3 step 1"));
    assert!(
        app.rt.elements().iter().any(|e| e.key.as_deref() == Some("viewing") && e.path.contains(&line)),
        "it opens unfolded down to the one in view with a check"
    );
}

#[test]
fn the_popover_closes_with_the_last_worker() {
    let mut app = running(family(vec![worker("Rows", ROOT, MIN)]).size(TALL), "Rows", "end").start();
    prompt(&mut app, "Rows", SessionState::Running);
    opened(&mut app, ROOT);
    let rows = app.sid("Rows");
    app.rt.update(|s, _| s.session_mut().set_promoted(rows.clone(), true));
    settle(&mut app.rt);
    assert!(!app.rt.state.session().workers_open(), "nothing is left for Escape to close unseen");
}

/// Tabs until the element keyed `to` has focus.
fn tab_to(rt: &mut Runtime<WindowShell>, to: &str) {
    for _ in 0..32 {
        if focused(rt).as_deref() == Some(to) {
            return;
        }
        key(rt, Key::Tab);
    }
    panic!("Tab never reached {to:?}, last on {:?}", focused(rt));
}

#[test]
fn return_presses_the_button_tab_reached_and_the_line_only_from_the_popover() {
    let mut app = family(small()).size(TALL).start();
    opened(&mut app, ROOT);
    let rt = &mut app.rt;
    assert_eq!(focused(rt).as_deref(), Some("workers-popover"));
    key(rt, Key::Down);
    tab_to(rt, "fold");
    key(rt, Key::Enter);
    assert_eq!(lines(rt), ["Build phase", "  Rows", "  Header", "Lint sweep", "Docs phase"], "the fold it is on opens");
    assert!(rt.state.session().workers_open());
    key(rt, Key::Down);
    assert_eq!(cursor(rt).as_deref(), Some("Rows"), "the arrows still move from a button");
    key(rt, Key::Enter);
    assert_eq!(lines(rt), ["Build phase", "Lint sweep", "Docs phase"], "Return is still the fold's, not the marked line's");
    let root = app.sid(ROOT);
    assert_eq!(app.rt.state.session().active_id(), Some(&root), "no worker opened");
    assert_eq!(focused(&app.rt).as_deref(), Some("fold"));
    cmd(&mut app.rt, 'j');
    assert!(!app.rt.state.session().workers_open(), "⌘J closes it from a button too");
}

#[test]
fn main_session_button_returns_from_a_worker_and_hides_otherwise() {
    let mut workers = small();
    workers.push(worker("Orphan", GONE, 4 * MIN));
    let mut app = family(workers).size(TALL).start();

    opened(&mut app, ROOT);
    assert!(!elements(&app.rt).has("workers-main"), "hidden when already viewing the main session");

    let child = app.sid("Rows");
    app.rt.update(|s, _| s.session_mut().select(&child));
    settle(&mut app.rt);
    cmd(&mut app.rt, 'j');
    settle(&mut app.rt);
    assert_eq!(elements(&app.rt).text_in("workers-main", "value"), Some("Main session"));
    click(&mut app.rt, "workers-main");
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().active_id(), Some(&app.sid(ROOT)), "clicking returns to the main session");
    assert!(!app.rt.state.session().workers_open(), "the popover closes on return");

    // Keyboard: Tab reaches the button first and Return activates it.
    app.rt.update(|s, _| s.session_mut().select(&child));
    settle(&mut app.rt);
    cmd(&mut app.rt, 'j');
    settle(&mut app.rt);
    tab_to(&mut app.rt, "workers-main");
    key(&mut app.rt, Key::Enter);
    assert_eq!(app.rt.state.session().active_id(), Some(&app.sid(ROOT)));
    assert!(!app.rt.state.session().workers_open());

    // A worker whose parent was deleted has no listed main session to return to.
    let orphan = app.sid("Orphan");
    app.rt.update(|s, _| s.session_mut().select(&orphan));
    settle(&mut app.rt);
    cmd(&mut app.rt, 'j');
    settle(&mut app.rt);
    assert!(elements(&app.rt).has("workers-popover"));
    assert!(!elements(&app.rt).has("workers-main"), "hidden when the owner is a deleted parent");
}

#[test]
fn main_session_button_fits_inside_popover_at_every_window_and_font_size() {
    for font_size in [14, FONT_SIZE_RANGE.1] {
        for size in [WINDOW, NARROW, MIN_WINDOW] {
            let seed = running(running(family(eighty_six()).size(size), "Build phase", "phase"), "Sidebar rows", "rows");
            let mut app = asking(seed.settings(move |c| c.typography.font_size = font_size), "Phase 2 step 3").start();
            prompt(&mut app, "Build phase", SessionState::Running);
            prompt(&mut app, "Sidebar rows", SessionState::Running);
            prompt(&mut app, "Phase 2 step 3", SessionState::AwaitingInput);
            let child = app.sid("Sidebar rows");
            app.rt.update(|s, _| s.session_mut().select(&child));
            app.until_shown(&child);
            cmd(&mut app.rt, 'j');
            settle(&mut app.rt);
            let pop = rect(&app.rt, "workers-popover");
            let main_btn = rect(&app.rt, "workers-main");
            let drawn = app.rt.elements();
            let value =
                drawn.iter().find(|e| e.key.as_deref() == Some("value") && e.path.contains("workers-main")).expect("workers-main label");
            assert!(
                !value.text_cut && value.text_size.is_some_and(|text| text[0] <= value.rect[2] + 0.5),
                "{font_size}pt at {size:?}: label stays whole: {:?} in {:?}",
                value.text_size,
                value.rect
            );
            assert!(
                main_btn[0] >= pop[0] && main_btn[0] + main_btn[2] <= pop[0] + pop[2],
                "{font_size}pt at {size:?}: button {main_btn:?} stays inside popover {pop:?}"
            );
            let title = rect(&app.rt, "workers-title");
            let same_row = (main_btn[1] - title[1]).abs() < title[3];
            assert!(
                !same_row || title[0] + title[2] <= main_btn[0],
                "{font_size}pt at {size:?}: button {main_btn:?} overlaps title {title:?}"
            );
        }
    }
}
