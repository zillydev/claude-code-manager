//! What a Todos window is: many at once, each with its own scope, tab and title; what ⌘T opens; its list and narrow
//! drill-in; what a restart brings back.

use std::sync::{Arc, Mutex};

use ccm_domain::backend::todos::TodoScope;
use ccm_domain::window::WindowKind;
use ccm_ui::state::todos::{MenuKind, SEARCH, Stop, When};
use ccm_ui::{TodosSeed, WindowSpawn, relaunch_windows, relaunch_windows_args};
use rune::{Key, Mods};

use super::fixture::{
    ATTACHMENTS, CHIP, RESIZE, Todo, agent_edits, backlog, has, hold_store, manager, on, personal, popover_session, ready, says, seeded,
    start,
};
use crate::registry::{pid, registry_seed, session_id};
use crate::support::{NARROW, SCALE, click, cmd, drag, elements, escape, focused, press, rect, rect_in, settle, type_text};

fn key(app: &mut crate::support::TestApp, k: Key) {
    press(&mut app.rt, k, Mods::default());
    app.settle();
}

fn letter(app: &mut crate::support::TestApp, c: &str) {
    type_text(&mut app.rt, c);
    app.settle();
}

#[test]
fn windows_hold_their_own_scope_tab_and_title() {
    let mut app = start(backlog(), on(personal()));
    let (_, mut repo) = app.sibling(WindowSpawn::todos(manager(), None));
    let (_, mut workspace) = app.sibling(WindowSpawn::todos(TodoScope::Workspace(pid("selector")), None));
    let (_, mut kb) = app.sibling(WindowSpawn::todos(TodoScope::Repo(pid("pkb")), None));
    for rt in [&mut repo, &mut workspace, &mut kb] {
        settle(rt);
    }
    let titles = [&app.rt, &repo, &workspace, &kb].map(|rt| rt.state.title().unwrap_or_default().to_owned());
    assert_eq!(titles, ["Todos — Personal", "Todos — claude-manager", "Todos — Selector Redesign", "Todos — kb"]);
    cmd(&mut repo, '2');
    settle(&mut repo);
    assert!(repo.state.todos().done_tab() && !app.rt.state.todos().done_tab(), "a tab is one window's");
    assert!(elements(&repo).text("section-name").is_some_and(|s| s.starts_with("Today")), "{:?}", elements(&repo).text("section-name"));
    assert_eq!(app.rt.state.title(), Some("Todos — Personal"), "a tab never changes a title");
    app.rt.update(|w, _| w.todos_mut().set_scope(TodoScope::All));
    app.settle();
    assert_eq!((app.rt.state.title(), repo.state.title()), (Some("Todos — All"), Some("Todos — claude-manager")));
    let kinds: Vec<_> = app.rt.state.open_window_keys().iter().map(|k| k.to_string()).collect();
    assert_eq!(kinds, ["main#1", "todos#2", "todos#3", "todos#4"]);
}

#[test]
fn a_name_two_spaces_share_says_its_space() {
    let mut app = registry_seed()
        .files(|config, _| {
            let path = config.path().join("registry.json");
            let mut doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            doc["repos"][pid("core")]["name"] = "claude-manager".into();
            crate::registry::write(&path, &doc.to_string());
        })
        .envelopes(vec![ccm_ui::RelaunchWindow {
            kind: WindowKind::Todos,
            placement: None,
            space: None,
            state: WindowSpawn::todos(TodoScope::Repo(pid("core")), None).encode(),
        }])
        .start();
    app.poll_until("the registry", |rt| !rt.state.todos().projects().spaces.is_empty());
    app.settle();
    assert_eq!(app.rt.state.title(), Some("Todos — claude-manager (Acme)"));
}

/// ⌘T from a session lists the repo it works on at once, with no question asked; ⌘P changes that later.
#[test]
fn cmd_t_opens_straight_onto_the_sessions_repo() {
    let mut app = popover_session();
    let opened_on = |app: &mut crate::support::TestApp| {
        cmd(&mut app.rt, 't');
        let key = app.rt.state.open_window_keys().pop().unwrap();
        let saved = relaunch_windows(&relaunch_windows_args(&app.rt.state.shared().relaunch_windows(&key)));
        match WindowSpawn::decode(saved[0].kind, &saved[0].state) {
            Some(WindowSpawn::Todos(seed)) => seed.scope,
            _ => panic!("⌘T opens a Todos window: {saved:?}"),
        }
    };
    assert_eq!(opened_on(&mut app), manager(), "its session is in a workspace linked to that repo");
    let unlinked = app.row("session-4");
    click(&mut app.rt, &unlinked);
    app.settle();
    assert_eq!(opened_on(&mut app), TodoScope::Workspace(pid("rune")), "a workspace on no repo stands for itself");

    let (_, mut window) = app.sibling(WindowSpawn::launched(WindowKind::Todos, Some(manager())));
    settle(&mut window);
    assert_eq!((window.state.title(), window.state.todos().picker.is_some()), (Some("Todos — claude-manager"), false));
    assert!(window.state.todos().selected_id().is_some() && focused(&window).is_none(), "the keys walk the list at once");
    cmd(&mut window, 'p');
    settle(&mut window);
    assert!(window.state.todos().picker.is_some());

    // From a Todos window, which works on no repo, it lists everything.
    let (_, mut plain) = app.sibling(WindowSpawn::launched(WindowKind::Todos, None));
    settle(&mut plain);
    assert_eq!((plain.state.title(), plain.state.todos().picker.is_some()), (Some("Todos — All"), false));
}

#[test]
fn the_picker_counts_todos_searches_and_shows_archived_work() {
    let mut app = start(backlog(), on(personal()));
    cmd(&mut app.rt, 'p');
    app.settle();
    let rows = |app: &crate::support::TestApp| {
        let rows = app.rt.state.todos().picker_rows();
        rows.into_iter().map(|r| (r.label.text(), r.count)).collect::<Vec<_>>()
    };
    let count = |app: &crate::support::TestApp, name: &str| rows(app).into_iter().find(|r| r.0 == name).and_then(|r| r.1);
    assert_eq!(count(&app, "claude-manager").as_deref(), Some("12 todos"), "its own and its workspaces'");
    type_text(&mut app.rt, "redesign");
    app.settle();
    assert_eq!(rows(&app)[0].0, "claude-manager · Selector Redesign");
    key(&mut app, Key::Enter);
    assert_eq!(app.rt.state.title(), Some("Todos — Selector Redesign"));
    assert_eq!(app.rt.state.todos().open_count(), 1);
    cmd(&mut app.rt, 'p');
    type_text(&mut app.rt, "claims");
    app.settle();
    assert_eq!(rows(&app)[0].0, "1 archived match");
    crate::support::cmd_shift(&mut app.rt, 'a');
    app.settle();
    assert!(rows(&app).iter().any(|r| r.0 == "claude-manager · Todo Claims"), "{:?}", rows(&app));
}

#[test]
fn spaces_stand_apart_with_headings_and_todo_rings_aligned() {
    let mut app = start(
        vec![
            Todo::new("ac0001", "Build", 1).repo("cm"),
            Todo::new("ac0002", "Ship", 2).space("acme").repo("core"),
            Todo::new("ac0003", "Plan", 3),
        ],
        on(TodoScope::All),
    );
    let left = rect_in(&app.rt, "space-head", "section-name")[0];
    assert_eq!(rect_in(&app.rt, "fold", "name")[0], left, "align the repo name with its space");
    assert_eq!(rect_in(&app.rt, "todo:ac0002", "ring")[0], left, "align the top-level todo circle with its repo");
    assert_eq!(rect_in(&app.rt, "todos-loose:personal", "section-name")[0], left, "keep No repo on the same edge");
    key(&mut app, Key::Left);
    let [repo, top, _, height] = rect(&app.rt, "fold");
    assert_eq!(rect_in(&app.rt, "fold", "name")[0], left, "folding a repo must preserve its alignment");
    let [x, y, _, _] = rect(&app.rt, "space-rule");
    assert!(x > repo && y > top + height, "leave room for a divider after a folded repo");
    key(&mut app, Key::Right);
    assert!(has(&app, "todo:ac0002") && has(&app, "space-rule"), "keep the divider when a repo opens");
}

#[test]
fn a_space_folds_without_changing_either_repos_state() {
    let mut app = start(
        vec![Todo::new("ac0001", "Build", 1).repo("cm"), Todo::new("ac0002", "Ship", 2).space("acme").repo("core")],
        on(TodoScope::All),
    );
    let rows = |app: &crate::support::TestApp| app.rt.state.todos().list.rows().iter().map(|r| r.key()).collect::<Vec<_>>();
    let expanded = rows(&app);
    assert!(expanded.contains(&"todo:ac0002".into()) && !expanded.contains(&"todo:ac0001".into()));
    click(&mut app.rt, "space-head");
    app.settle();
    assert_eq!(rows(&app), ["todos-space:acme".to_owned(), "todos-space:personal".to_owned(), format!("todos-repo:{}", pid("cm"))]);
    assert!(elements(&app.rt).texts_under("space-head").contains(&"1"), "keep the collapsed total");
    key(&mut app, Key::Right);
    assert_eq!(rows(&app), expanded);
    key(&mut app, Key::Down);
    key(&mut app, Key::Left);
    key(&mut app, Key::Left);
    assert_eq!(rows(&app).len(), 3, "← on a closed repo folds the enclosing space");
    key(&mut app, Key::Enter);
    assert_eq!(rows(&app).len(), 4, "restore the repo as folded");
}

#[test]
fn folding_a_space_from_a_todo_in_a_narrow_window_returns_to_its_heading() {
    let mut app = start(vec![Todo::new("ac0001", "Build", 1)], on(TodoScope::All));
    app.rt.set_viewport((640.0, 420.0), SCALE);
    app.settle();
    key(&mut app, Key::Enter);
    assert!(has(&app, "todo-back"));
    key(&mut app, Key::Left);
    assert!(has(&app, "space-head") && !has(&app, "todo-back") && !has(&app, "line"));
    key(&mut app, Key::Enter);
    assert!(has(&app, "line"), "the heading stays selected and reopens the space");
}

#[test]
fn a_filter_reveals_a_closed_space_without_forgetting_its_fold() {
    let mut app = start(
        vec![
            Todo::new("ab0001", "Build", 1),
            Todo::new("ab0002", "Ship", 2).repo("cm"),
            Todo::new("ab0003", "Plan", 3).claim("uuid", None),
        ],
        on(TodoScope::All),
    );
    click(&mut app.rt, "space-head");
    app.settle();
    let listed = |app: &crate::support::TestApp, id: &str| app.rt.state.todos().list.leaves().any(|leaf| leaf.id == id);
    assert!(listed(&app, "ab0003") && !listed(&app, "ab0001") && !listed(&app, "ab0002"));
    letter(&mut app, "/");
    letter(&mut app, "Ship");
    assert!(listed(&app, "ab0002"));
    click(&mut app.rt, "space-head");
    app.settle();
    assert!(!listed(&app, "ab0002"), "matches can be folded while searching");
    click(&mut app.rt, "space-head");
    app.settle();
    assert!(listed(&app, "ab0002"));
    app.rt.update(|w, _| w.todos_mut().clear_search());
    app.settle();
    assert!(!listed(&app, "ab0001") && !listed(&app, "ab0002"), "restore the unfiltered fold");
    app.rt.update(|w, _| w.todos_mut().go_to("ab0002"));
    app.settle();
    assert!(listed(&app, "ab0002") && listed(&app, "ab0001"), "going to a todo opens its space");
}

#[test]
fn claims_come_first_then_repos_that_fold() {
    let mut app = start(backlog(), on(personal()));
    let keys = |app: &crate::support::TestApp| app.rt.state.todos().list.rows().iter().map(|r| r.key()).collect::<Vec<_>>();
    let rows = keys(&app);
    assert_eq!(rows[..3], ["todos-head:Claimed".to_owned(), format!("todo:{ATTACHMENTS}"), format!("todo:{CHIP}")]);
    assert_eq!(rows[3], "todos-loose:personal");
    assert_eq!(rows[6], "todo:beef01", "what waits on another goes last in its group");
    assert_eq!(rows[7], format!("todos-repo:{}", pid("cm")), "the fullest repo first, open");
    assert_eq!(rows.iter().filter(|r| r.starts_with("todos-repo:")).count(), 9, "every repo has its own heading: {rows:#?}");
    assert!(!rows.iter().any(|r| r == "todo:222000"), "the second repo is folded");
    // ← on a todo folds its repo and leaves the keys on it; → opens it again.
    app.rt.update(|w, _| w.todos_mut().select(RESIZE));
    key(&mut app, Key::Left);
    assert!(!keys(&app).contains(&format!("todo:{RESIZE}")));
    assert!(matches!(app.rt.state.todos().list.cursor(), Some(Stop::Fold(_))));
    key(&mut app, Key::Right);
    assert!(keys(&app).contains(&format!("todo:{RESIZE}")));
    // A search shows whatever it finds, folded or not, by a file's name too.
    letter(&mut app, "/");
    assert_eq!(focused(&app.rt).as_deref(), Some(SEARCH));
    letter(&mut app, "workbench chore 3");
    assert_eq!(keys(&app).len(), 2, "{:?}", keys(&app));
    escape(&mut app.rt);
    app.settle();
    assert!(!has(&app, SEARCH), "the field goes with the search");
    cmd(&mut app.rt, 'f');
    letter(&mut app, "daemon.log");
    assert_eq!(app.rt.state.todos().selected_id(), Some(ATTACHMENTS));
}

#[test]
fn tags_and_days_narrow_the_list() {
    let mut app = start(backlog(), on(manager()));
    letter(&mut app, "f");
    assert_eq!(app.rt.state.todos().menu.as_ref().map(|m| m.kind), Some(MenuKind::TagFilter));
    type_text(&mut app.rt, "client");
    key(&mut app, Key::Enter);
    escape(&mut app.rt);
    app.settle();
    assert_eq!((app.rt.state.todos().selected_id(), app.rt.state.todos().list.rows().len()), (Some(RESIZE), 2));
    assert!(elements(&app.rt).texts_under("todos-tags").contains(&"#client"));
    click(&mut app.rt, "todos-tags-clear");
    app.settle();
    assert!(app.rt.state.todos().tag_filter().is_empty() && !has(&app, "todos-tags"), "with nothing to narrow, its line goes");
    cmd(&mut app.rt, '2');
    app.settle();
    let heads = |app: &crate::support::TestApp| {
        let rows =
            app.rt.state.todos().list.rows().iter().map(|r| r.key()).filter_map(|k| k.strip_prefix("todos-head:").map(str::to_owned));
        rows.collect::<Vec<_>>()
    };
    let all = heads(&app);
    assert_eq!(all[..2], ["Today".to_owned(), "Yesterday".to_owned()]);
    assert!(all.iter().any(|h| h == "November"), "a month before this one is one group: {all:?}");
    app.rt.update(|w, _| w.todos_mut().set_when(When::Week));
    app.settle();
    assert!(!heads(&app).iter().any(|h| h == "November"));
    // A range from the calendar, both ends in.
    click(&mut app.rt, "todos-when");
    app.settle();
    let range = app.rt.state.todos().choices().len() - 1;
    click(&mut app.rt, &ccm_ui::state::menus::item_key(range));
    app.settle();
    assert!(has(&app, "todos-calendar"));
    let today = app.rt.state.todos().today().unwrap();
    let yesterday = today.before().unwrap();
    for day in [today, yesterday] {
        click(&mut app.rt, &format!("cal-day:{}", day.iso()));
        app.settle();
    }
    assert_eq!(app.rt.state.todos().when(), When::Between(yesterday, today));
    assert_eq!(heads(&app), ["Today", "Yesterday"]);
}

/// Under 766 points the list or the todo has the window; Escape goes back to the row it came from.
#[test]
fn a_narrow_window_drills_in_and_back() {
    let mut app = start(backlog(), on(personal()));
    app.rt.set_viewport((765.0, 560.0), SCALE);
    settle(&mut app.rt);
    assert!(has(&app, "todos-list") && !has(&app, "todo-pane"));
    key(&mut app, Key::Down);
    key(&mut app, Key::Enter);
    assert!(!has(&app, "todos-list") && has(&app, "todo-back"));
    assert_eq!((says(&app, "todo-title"), says(&app, "todo-place")), ("Claim chip stays after archive".to_owned(), "2 of 15".to_owned()));
    letter(&mut app, "j");
    assert_eq!(says(&app, "todo-place"), "3 of 15", "over the heading, straight to the next todo");
    click(&mut app.rt, "todo-previous");
    app.settle();
    escape(&mut app.rt);
    app.settle();
    assert!(has(&app, "todos-list") && !has(&app, "todo-back"));
    assert_eq!(app.rt.state.todos().selected_id(), Some(CHIP));
    // Finishing one drilled in shows the next in its place, with Undo beside it.
    key(&mut app, Key::Enter);
    letter(&mut app, "x");
    app.pump_until("the band", |rt| rt.state.todos().band().is_some());
    app.settle();
    assert!(has(&app, "todos-undo") && says(&app, "todo-title").starts_with("Renew"));
    assert!(says(&app, "todos-band").starts_with("Done: Claim chip"));
    // A menu that hangs from the bar needs the list back.
    letter(&mut app, "f");
    assert!(has(&app, "todos-list") && has(&app, "todos-menu"));
    escape(&mut app.rt);
    app.settle();
    key(&mut app, Key::Enter);
    app.rt.set_viewport((766.0, 560.0), SCALE);
    settle(&mut app.rt);
    assert!(has(&app, "todos-list") && has(&app, "todo-pane"), "both fit from 766");
    assert_eq!(rect(&app.rt, "todos-side")[2], 340.0);
}

/// The magnifier brings the field out over the list and takes it, and what it found, away again.
#[test]
fn the_magnifier_opens_and_closes_the_search() {
    let mut app = start(backlog(), on(personal()));
    let rows = app.rt.state.todos().list.rows().len();
    click(&mut app.rt, "todos-find");
    app.settle();
    assert_eq!(focused(&app.rt).as_deref(), Some(SEARCH));
    letter(&mut app, "certificate");
    assert!(app.rt.state.todos().list.rows().len() < rows);
    click(&mut app.rt, "todos-find");
    app.settle();
    assert!(!has(&app, SEARCH) && app.rt.state.todos().list.rows().len() == rows);
    // Left with nothing typed, it goes by itself.
    click(&mut app.rt, "todos-find");
    app.settle();
    click(&mut app.rt, "notes-head");
    app.settle();
    assert!(!has(&app, SEARCH));
}

/// Each pane's controls stand over that pane, and neither has a strip under it.
#[test]
fn what_finishes_a_todo_stands_at_the_top_right() {
    let mut app = start(backlog(), on(personal()));
    app.rt.set_viewport((1280.0, 800.0), SCALE);
    settle(&mut app.rt);
    let [x, _, w, _] = rect(&app.rt, "todos-side");
    let [nx, ny, nw, _] = rect(&app.rt, "todos-new");
    assert!(nx + nw <= x + w && ny < 44.0, "New is over the list");
    let [dx, dy, dw, _] = rect(&app.rt, "todo-done");
    assert!(dx > x + w && dy < 44.0 && dx + dw > 1240.0, "Mark done is over the todo's right edge");
    assert_eq!(elements(&app.rt).texts_under("todo-done"), ["Mark done"]);
    assert_eq!(elements(&app.rt).texts_under("todo-trail"), ["Personal", "claude-manager", ATTACHMENTS]);
    let [_, ly, _, lh] = rect(&app.rt, "todos-list");
    assert_eq!(ly + lh, 800.0, "the list runs to the window's foot");
    assert!(!has(&app, "todos-pill"), "nothing to undo");
}

/// The pill has a strip of its own: no row is drawn or pressed under it, and the list ends above it.
#[test]
fn a_press_on_the_undo_pill_reaches_no_row() {
    let mut app = start(backlog(), on(personal()));
    letter(&mut app, "x");
    app.pump_until("the pill", |rt| elements(rt).has("todos-pill"));
    app.settle();
    let before = (app.rt.state.todos().open_count(), app.rt.state.todos().selected_id().map(str::to_owned));
    let list = rect(&app.rt, "todos-list");
    let first = rect(&app.rt, &format!("todo:{CHIP}"))[1];
    // A step at a time, so whatever row the list has at its foot comes past the pill.
    for step in 0..6 {
        for part in ["done-mark", "todos-band"] {
            let [x, y, w, h] = rect(&app.rt, part);
            let (x, y) = (x + w / 2.0, y + h / 2.0);
            app.rt.pointer_move(x, y);
            app.rt.pointer_down(x, y);
            app.rt.pointer_up(x, y);
            app.settle();
            let now = (app.rt.state.todos().open_count(), app.rt.state.todos().selected_id().map(str::to_owned));
            assert_eq!(now, before, "pressing {part:?} {step} steps down the list");
        }
        app.rt.wheel(list[0] + 40.0, list[1] + 40.0, -17.0);
        app.settle();
        if step == 0 {
            assert!(rect(&app.rt, &format!("todo:{CHIP}"))[1] < first, "the wheel still scrolls the list");
        }
    }
    assert!(!app.rt.state.todos().drilled(), "nor was a row opened");
    let (list, strip) = (rect(&app.rt, "todos-list"), rect(&app.rt, "todos-pill-place"));
    assert!(list[1] + list[3] <= strip[1], "{list:?} runs under {strip:?}");
}

/// A press goes down on Tags and comes up on it, though the empty search beside it had the keyboard.
#[test]
fn tags_opens_from_an_empty_search() {
    for done in [false, true] {
        let mut app = start(backlog(), TodosSeed { done, ..on(manager()) });
        letter(&mut app, "/");
        let (x, y) = app.rt.find("todos-tags").unwrap();
        app.rt.pointer_move(x, y);
        app.rt.pointer_down(x, y);
        app.settle();
        assert!(has(&app, "todos-tags"), "still there to come up on, Done: {done}");
        assert_eq!(focused(&app.rt).as_deref(), Some(SEARCH));
        app.rt.pointer_up(x, y);
        app.settle();
        assert_eq!(app.rt.state.todos().menu.as_ref().map(|m| m.kind), Some(MenuKind::TagFilter), "Done: {done}");
    }
}

#[test]
fn the_list_resizes_within_its_range() {
    let mut app = start(backlog(), on(personal()));
    assert_eq!(rect(&app.rt, "todos-side")[2], 400.0);
    drag(&mut app.rt, "todos-handle", 300.0);
    assert_eq!(rect(&app.rt, "todos-side")[2], 480.0);
    drag(&mut app.rt, "todos-handle", -300.0);
    assert_eq!(rect(&app.rt, "todos-side")[2], 340.0);
    app.rt.set_viewport(NARROW, SCALE);
    settle(&mut app.rt);
    assert!(rect(&app.rt, "todos-main")[2] >= 420.0);
}

#[test]
fn a_restart_brings_each_window_back_as_it_was() {
    let mut app = start(backlog(), on(personal()));
    let seed = TodosSeed {
        scope: manager(),
        done: true,
        tags: vec!["bug".into()],
        when: When::Month,
        selected: Some("d00004".into()),
        list_w: Some(360),
        ..TodosSeed::default()
    };
    let (key, mut other) = app.sibling(WindowSpawn::Todos(seed.clone()));
    settle(&mut other);
    app.rt.update(|w, _| w.todos_mut().search = rune::TextEdit::new("chore"));
    app.settle();
    let saved = relaunch_windows(&relaunch_windows_args(&app.rt.state.shared().relaunch_windows(&key)));
    let seeds: Vec<TodosSeed> = saved
        .iter()
        .filter_map(|w| match WindowSpawn::decode(w.kind, &w.state) {
            Some(WindowSpawn::Todos(seed)) => Some(seed),
            _ => None,
        })
        .collect();
    assert_eq!(seeds[0], seed, "the restarting window first");
    assert_eq!((seeds[1].scope.clone(), seeds[1].search.as_str()), (personal(), "chore"));
}

/// At a cold start the settings and the registry can be in well before the backlog, which decides what is selected.
#[test]
fn a_restored_todo_waits_for_the_first_read_of_the_backlog() {
    for (selected, shown) in [(RESIZE, RESIZE), ("dead00", ATTACHMENTS)] {
        let seed = TodosSeed { selected: Some(selected.into()), drilled: true, ..on(manager()) };
        let held = Arc::new(Mutex::new(None));
        let hold = Arc::clone(&held);
        let mut app = seeded(backlog(), seed)
            .files(move |config, _| *hold.lock().unwrap() = Some(hold_store(config.path())))
            .size((640.0, 420.0))
            .unmounted()
            .start();
        app.poll_until("the registry", |rt| !rt.state.todos().projects().spaces.is_empty());
        app.settle();
        let s = app.rt.state.todos();
        assert_eq!((s.loaded(), s.selected_id(), s.drilled()), (false, Some(selected), true));
        drop(held.lock().unwrap().take());
        ready(&mut app);
        let s = app.rt.state.todos();
        assert_eq!((s.selected_id(), s.drilled()), (Some(shown), true), "restored on {selected}");
        assert!(has(&app, "todo-title"));
    }
}

#[test]
fn what_an_agent_changes_is_marked_where_it_stands() {
    let mut app = start(backlog(), on(manager()));
    let rows = |app: &crate::support::TestApp| app.rt.state.todos().list.rows().iter().map(|r| r.key()).collect::<Vec<_>>();
    let before = rows(&app);
    agent_edits(&mut app, "111003", "audit", |t| t["title"] = "Tidy it all".into());
    app.pump_until("the change", |rt| rt.state.todos().list.is_marked("111003"));
    app.settle();
    assert_eq!(rows(&app), before, "newest first only once it is sorted again");
    assert!(elements(&app.rt).texts_under("todos-list").contains(&"Tidy it all"));
    cmd(&mut app.rt, '2');
    cmd(&mut app.rt, '1');
    app.settle();
    assert!(!app.rt.state.todos().list.is_marked("111003"));
    assert!(rows(&app).iter().position(|r| r == "todo:111003") < before.iter().position(|r| r == "todo:111003"));
}

/// A session's turn redraws no Todos window that names nobody in it.
#[test]
fn a_streaming_session_redraws_no_todos_window() {
    let mut app = popover_session();
    let (_, mut todos) = app.sibling(WindowSpawn::todos(TodoScope::Space("acme".into()), None));
    settle(&mut todos);
    app.quiet();
    settle(&mut todos);
    let before = todos.state.todos().redraws.get();
    let other = app.row("session-3");
    click(&mut app.rt, &other);
    app.pump_with(&mut [&mut todos], "the other transcript", |rt, _| !rt.state.session().transcript_view().turns().is_empty());
    assert_eq!(todos.state.todos().redraws.get(), before);
    assert_eq!(session_id(3).len(), 36);
}

#[test]
fn the_empty_list_says_how_to_add_one() {
    let mut app = start(vec![Todo::new("aa0001", "Elsewhere", 0).space("acme")], on(personal()));
    assert_eq!((says(&app, "empty-title"), says(&app, "empty-hint")), ("Nothing open here".to_owned(), "N to add one".to_owned()));
    cmd(&mut app.rt, '2');
    app.settle();
    assert_eq!(says(&app, "empty-title"), "Nothing finished here yet");
    cmd(&mut app.rt, '/');
    app.settle();
    assert_eq!(says(&app, "keys-title"), "Keys in a Todos window");
    escape(&mut app.rt);
    app.settle();
    assert!(!has(&app, "keys-sheet"));
    ready(&mut app);
}
