//! Sub-todos in a Todos window: folded and unfolded in the list, a finished parent kept by what is open under it, what a
//! search opens, claimed steps, the page's links and its add line, and moving a todo under another and back.

use ccm_ui::list::todos::Row;
use ccm_ui::state::todos::{Action, Field, MenuKind};
use ccm_ui::{TodosSeed, WindowSpawn, relaunch_windows, relaunch_windows_args};
use rune::{Key, Mods};
use serde_json::{Value, json};

use super::fixture::{
    ARCHIVE_TODO, BACKUP, CARD, DEEP, IMPORTER, PAGE, PLAN, REPARENT, RESIZE, TREE, Todo, has, hold_store, manager, nested, on, personal,
    says, start, stored,
};
use crate::registry::pid;
use crate::support::{SCALE, TestApp, click, cmd, elements, escape, focused, press, rect, type_text};

fn key(app: &mut TestApp, k: Key) {
    press(&mut app.rt, k, Mods::default());
    app.settle();
}

fn letter(app: &mut TestApp, c: &str) {
    type_text(&mut app.rt, c);
    app.settle();
}

fn unfolded(ids: &[&str]) -> TestApp {
    start(nested(), TodosSeed { unfolded: ids.iter().map(|id| (*id).to_owned()).collect(), ..on(manager()) })
}

/// The list's rows by key, `todo:` left off.
fn rows(app: &TestApp) -> Vec<String> {
    app.rt.state.todos().list.rows().iter().map(|r| r.key()).map(|k| k.strip_prefix("todo:").map_or(k.clone(), str::to_owned)).collect()
}

fn lists(app: &TestApp, id: &str) -> bool {
    rows(app).iter().any(|r| r == id)
}

fn select(app: &mut TestApp, id: &str) {
    app.rt.update(|w, _| w.todos_mut().select(id));
    app.settle();
}

fn selected(app: &TestApp) -> Option<&str> {
    app.rt.state.todos().selected_id()
}

/// The row of `id` in the list, as texts.
fn row(app: &TestApp, id: &str) -> Vec<String> {
    elements(&app.rt).texts_under(&format!("todo:{id}")).into_iter().map(str::to_owned).collect()
}

fn until_band(app: &mut TestApp, starts: &str) {
    app.pump_until(starts, |rt| rt.state.todos().band().is_some_and(|b| b.says.starts_with(starts)));
    app.settle();
}

/// Presses `child` inside the element keyed `scope`.
fn click_in(app: &mut TestApp, scope: &str, child: &str) {
    let scope = format!("/{scope}/");
    let mut live = app.rt.elements().into_iter().filter(|e| e.key.as_deref() == Some(child) && !e.exiting);
    let at = live.find(|e| e.path.contains(&scope)).unwrap_or_else(|| panic!("no {child:?} in {scope:?}")).rect;
    let (x, y) = (at[0] + at[2] / 2.0, at[1] + at[3] / 2.0);
    app.rt.pointer_move(x, y);
    app.rt.pointer_down(x, y);
    app.rt.pointer_up(x, y);
    app.settle();
}

#[test]
fn parents_start_folded_and_unfold_by_press_and_by_key() {
    let mut app = unfolded(&[]);
    let folded = ["todos-head:Claimed", PAGE, "todos-head:Open", PLAN, RESIZE, CARD, ARCHIVE_TODO, IMPORTER];
    assert_eq!(rows(&app), folded);
    assert!(row(&app, PLAN).contains(&"2/5".to_owned()) && row(&app, CARD).contains(&"2".to_owned()), "{:?}", row(&app, PLAN));
    assert!(!elements(&app.rt).texts_under(&format!("todo:{RESIZE}")).contains(&"0") && !has(&app, "guide-0"));
    // The count's press unfolds it and opens nothing.
    let shown = selected(&app).map(str::to_owned);
    click_in(&mut app, &format!("todo:{PLAN}"), "unfold");
    assert_eq!(rows(&app)[3..7], [PLAN, TREE, &format!("todo-again:{PAGE}"), REPARENT], "oldest first, the done ones left out");
    assert_eq!((selected(&app), app.rt.state.todos().drilled()), (shown.as_deref(), false));
    click_in(&mut app, &format!("todo:{PLAN}"), "unfold");
    assert_eq!(rows(&app), folded);
    // → unfolds, ← folds, and ← on what is nested goes up.
    select(&mut app, PLAN);
    key(&mut app, Key::Right);
    key(&mut app, Key::Down);
    assert_eq!(selected(&app), Some(TREE));
    key(&mut app, Key::Right);
    assert!(lists(&app, DEEP[0]));
    key(&mut app, Key::Down);
    key(&mut app, Key::Left);
    assert_eq!(selected(&app), Some(TREE), "from a folded child up to its parent");
    key(&mut app, Key::Left);
    assert!(!lists(&app, DEEP[0]) && selected(&app) == Some(TREE), "which folds first");
    key(&mut app, Key::Left);
    assert_eq!(selected(&app), Some(PLAN));
    // A parent folded over the row the keys are on takes them.
    select(&mut app, REPARENT);
    click_in(&mut app, &format!("todo:{PLAN}"), "unfold");
    assert_eq!((selected(&app), lists(&app, REPARENT)), (Some(PLAN), false));
}

#[test]
fn rows_step_in_three_levels_and_no_further() {
    let mut app = unfolded(&[PLAN, TREE, DEEP[0], DEEP[1]]);
    app.rt.set_viewport((766.0, 800.0), SCALE);
    app.settle();
    let ring = |app: &TestApp, id: &str| rect(&app.rt, &format!("tick:{id}"))[0];
    let line = [PLAN, TREE, DEEP[0], DEEP[1], DEEP[2]].map(|id| ring(&app, id));
    let step = line[1] - line[0];
    assert!(step > 0.0 && (line[3] - line[0] - 3.0 * step).abs() < 0.5, "{line:?}");
    assert_eq!(line[3], line[4], "a fifth level stands with the fourth");
    assert!(row(&app, DEEP[2]).iter().any(|s| s.starts_with("↳ Keep a long title")), "and names its parent");
    assert!(!row(&app, DEEP[1]).iter().any(|s| s.starts_with('↳')));
    // The guides run down the rows without a break.
    let guides: Vec<[f32; 4]> =
        app.rt.elements().into_iter().filter(|e| e.key.as_deref() == Some("guide-0") && !e.exiting).map(|e| e.rect).collect();
    assert_eq!(guides.len(), 6);
    assert!(guides.windows(2).all(|g| (g[0][1] + g[0][3] - g[1][1]).abs() < 0.5 && g[0][0] == g[1][0]), "{guides:?}");
}

#[test]
fn a_finished_parent_stays_until_the_last_step_under_it_is_done() {
    let mut app = unfolded(&[]);
    assert_eq!(app.rt.state.todos().open_count(), 5, "sub-todos count under their parent, a finished one too");
    assert_eq!(row(&app, IMPORTER), ["Retire the old importer", "1"], "ticked, and quiet but for what is open under it");
    // Finished with steps still open, a parent keeps its place and theirs.
    select(&mut app, CARD);
    letter(&mut app, "x");
    until_band(&mut app, "Done: Polish");
    assert!(lists(&app, CARD) && selected(&app) == Some(CARD));
    assert!(!stored(&app, CARD)["done_at"].is_null() && stored(&app, "c3d001")["done_at"].is_null());
    // Its tick opens it again, and that can be undone with the finish it had.
    let done = stored(&app, IMPORTER);
    click(&mut app.rt, &format!("tick:{IMPORTER}"));
    until_band(&mut app, "Reopened: Retire");
    assert!(stored(&app, IMPORTER)["done_at"].is_null() && says(&app, "todos-band").starts_with("Reopened: "));
    cmd(&mut app.rt, 'z');
    until_band(&mut app, "Undone: Retire");
    let back = stored(&app, IMPORTER);
    assert_eq!((&back["done_at"], &back["done_by"], &back["notes"]), (&done["done_at"], &done["done_by"], &Value::Null));
    // With its last step it goes, and comes back with it.
    select(&mut app, IMPORTER);
    key(&mut app, Key::Right);
    let store = hold_store(app.config.path());
    click(&mut app.rt, &format!("tick:{BACKUP}"));
    app.settle();
    assert!(!lists(&app, BACKUP) && !lists(&app, IMPORTER), "at once, before the store answers");
    drop(store);
    until_band(&mut app, "Done: Delete the v1 backup");
    assert!(!lists(&app, IMPORTER));
    cmd(&mut app.rt, 'z');
    until_band(&mut app, "Undone: Delete");
    assert!(lists(&app, IMPORTER) && selected(&app) == Some(BACKUP));
}

/// A parent that stays on the tab can be pressed again before the store answers: both presses ask for the one end state.
#[test]
fn pressing_a_parents_tick_twice_does_it_once() {
    for (id, did, done) in [(CARD, "Done: Polish", true), (IMPORTER, "Reopened: Retire", false)] {
        let mut app = unfolded(&[]);
        select(&mut app, id);
        let store = hold_store(app.config.path());
        let asked = app.rt.state.shared().asks_for_test();
        letter(&mut app, "x");
        letter(&mut app, "x");
        drop(store);
        until_band(&mut app, did);
        for _ in 0..20 {
            app.backend.poll_now();
            app.settle();
        }
        assert_eq!(app.rt.state.shared().asks_for_test() - asked, 1, "{id} was asked for once");
        assert_eq!(!stored(&app, id)["done_at"].is_null(), done);
        assert!(says(&app, "todos-band").starts_with(did) && lists(&app, id));
    }
}

/// A leaf is hidden as it is ticked. When an agent gave it a step before the store took that, it stays, ticked, over it.
#[test]
fn a_step_added_while_its_parent_is_being_finished_is_listed() {
    let mut app = unfolded(&[]);
    let store = hold_store(app.config.path());
    click(&mut app.rt, &format!("tick:{RESIZE}"));
    app.settle();
    assert!(!lists(&app, RESIZE));
    let path = app.config.path().join("todos.json");
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    doc["items"].as_array_mut().unwrap().push(Todo::new("e5f001", "Try it on two displays", 0).repo("cm").under(RESIZE).0);
    crate::registry::write(&path, &doc.to_string());
    drop(store);
    until_band(&mut app, "Done: Sidebar resize");
    assert!(!stored(&app, RESIZE)["done_at"].is_null() && stored(&app, "e5f001")["done_at"].is_null());
    assert!(lists(&app, RESIZE), "{:?}", rows(&app));
    app.rt.update(|w, _| w.todos_mut().toggle_todo(RESIZE));
    app.settle();
    assert!(lists(&app, "e5f001"), "{:?}", rows(&app));
}

#[test]
fn a_search_or_a_tag_unfolds_to_what_it_finds() {
    let mut app = unfolded(&[]);
    letter(&mut app, "/");
    letter(&mut app, "340 points");
    assert_eq!(rows(&app), ["todos-head:Open", PLAN, TREE, DEEP[0], DEEP[1], DEEP[2]]);
    let leads: Vec<bool> = app.rt.state.todos().list.leaves().map(|leaf| leaf.lead).collect();
    assert_eq!(leads, [true, true, true, true, false]);
    assert_eq!(elements(&app.rt).text_in("todos-list", "count"), Some("1"), "what leads there is not counted");
    app.rt.update(|w, _| w.todos_mut().go_to(DEEP[2]));
    app.settle();
    assert!(!lists(&app, REPARENT), "revealing a match must leave unrelated siblings filtered out");
    // Folded by hand and back, a parent shows all it has; the search's own fold is not kept.
    click_in(&mut app, &format!("todo:{PLAN}"), "unfold");
    assert_eq!(rows(&app), ["todos-head:Open", PLAN]);
    click_in(&mut app, &format!("todo:{PLAN}"), "unfold");
    assert!(lists(&app, REPARENT));
    escape(&mut app.rt);
    app.settle();
    assert!(!lists(&app, TREE), "folded again with the search gone");
    app.rt.update(|w, _| w.todos_mut().toggle_tag("client"));
    app.settle();
    assert_eq!(rows(&app), ["todos-head:Open", PLAN, TREE, RESIZE, CARD]);
    app.rt.update(|w, _| {
        w.todos_mut().clear_tags();
        w.todos_mut().search = rune::TextEdit::new("importer");
        w.todos_mut().search_changed();
    });
    app.settle();
    assert_eq!(rows(&app), ["todos-head:Open", IMPORTER], "a finished parent on this tab is found on it");
}

#[test]
fn a_claimed_step_stands_under_claimed_with_its_parents_name() {
    let mut app = unfolded(&[]);
    assert_eq!(row(&app, PAGE), ["List the steps on the todo’s page", "↳ Group todos under one another", "·", "CCM Todo"]);
    // Its parent unfolded, it is in its place there as well, and the keys tell the two apart.
    select(&mut app, PLAN);
    key(&mut app, Key::Right);
    key(&mut app, Key::Down);
    key(&mut app, Key::Down);
    let at = |app: &TestApp| app.rt.state.todos().list.index().map(|at| rows(app)[at].clone());
    assert_eq!((selected(&app), at(&app)), (Some(PAGE), Some(format!("todo-again:{PAGE}"))));
    key(&mut app, Key::Down);
    assert_eq!(selected(&app), Some(REPARENT));
    // Released, it is only there.
    key(&mut app, Key::Up);
    letter(&mut app, "c");
    until_band(&mut app, "Released from CCM Todo");
    assert_eq!(rows(&app)[..4], ["todos-head:Open", PLAN, TREE, PAGE]);
    // Released from under Claimed with its parent folded, its row is unfolded to.
    cmd(&mut app.rt, 'z');
    until_band(&mut app, "Undone");
    app.rt.update(|w, _| w.todos_mut().toggle_todo(PLAN));
    select(&mut app, PAGE);
    letter(&mut app, "c");
    app.pump_until("its row", |rt| rt.state.todos().list.unfolds(PLAN) == Some(true));
    app.settle();
    assert_eq!((selected(&app), at(&app).as_deref()), (Some(PAGE), Some(PAGE)));
}

#[test]
fn the_page_leads_up_to_the_parent_and_down_to_each_step() {
    let mut app = unfolded(&[]);
    app.rt.update(|w, _| w.todos_mut().open(PLAN));
    app.settle();
    assert!(!has(&app, "todo-parent"));
    let subs = elements(&app.rt).texts_under("todo-subs").into_iter().map(str::to_owned).collect::<Vec<_>>();
    assert_eq!(subs[..4], ["Sub-todos", "2/5", "Draw the tree in the list", "1"]);
    assert_eq!(subs[4..6], ["List the steps on the todo’s page", "· CCM Todo"], "{subs:?}");
    assert_eq!(subs[7..], ["Agree on how a finished parent shows", "Carry the parent in the store", "Add sub-todo"], "done ones last");
    click(&mut app.rt, &format!("sub:{TREE}"));
    app.settle();
    assert_eq!((selected(&app), says(&app, "todo-title").as_str()), (Some(TREE), "Draw the tree in the list"));
    assert!(lists(&app, TREE), "its row is unfolded to");
    assert_eq!(elements(&app.rt).texts_under("todo-parent"), ["Group todos under one another"]);
    click(&mut app.rt, "todo-parent");
    app.settle();
    assert_eq!(selected(&app), Some(PLAN));
    // A finished step opens where it is; ticking one there leaves the page alone.
    click(&mut app.rt, "sub:c1a001");
    app.settle();
    assert_eq!((selected(&app), app.rt.state.todos().done_tab()), (Some("c1a001"), false));
    assert!(says(&app, "todo-finished").starts_with("Done "));
    click(&mut app.rt, "todo-parent");
    app.settle();
    click_in(&mut app, &format!("sub:{REPARENT}"), &format!("tick:{REPARENT}"));
    until_band(&mut app, "Done: Move a todo");
    assert_eq!((selected(&app), elements(&app.rt).text_in("todo-subs", "count")), (Some(PLAN), Some("3/5")));
    // From the Done tab, whose rows name their parents, an open parent is shown on the Open one.
    cmd(&mut app.rt, '2');
    app.settle();
    assert!(row(&app, "c1a001").contains(&"↳ Group todos under one another".to_owned()), "{:?}", row(&app, "c1a001"));
    assert!(!has(&app, "unfold") && !has(&app, "guide-0"), "a record by day nests nothing");
    app.rt.update(|w, _| w.todos_mut().open("c1a001"));
    app.settle();
    click(&mut app.rt, "todo-parent");
    app.settle();
    assert_eq!((selected(&app), app.rt.state.todos().done_tab()), (Some(PLAN), false));
}

#[test]
fn steps_are_added_one_after_another_in_the_parents_scope() {
    let mut app = unfolded(&[]);
    app.rt.update(|w, _| w.todos_mut().open("222000"));
    app.settle();
    assert!(!has(&app, "subs-head"));
    click(&mut app.rt, "todo-sub-add");
    app.settle();
    assert_eq!(focused(&app.rt).as_deref(), Some(Field::Sub.key()));
    letter(&mut app, "First step #chore");
    let store = hold_store(app.config.path());
    key(&mut app, Key::Enter);
    assert!(has(&app, "sub-adding"));
    letter(&mut app, " and more");
    let typed = |app: &TestApp| app.rt.state.todos().draft(Field::Sub).map(|d| d.edit.text.clone());
    assert_eq!(typed(&app).as_deref(), Some("First step #chore"), "frozen while it is on its way");
    drop(store);
    let count = |n: usize| move |rt: &rune::Runtime<ccm_ui::WindowShell>| rt.state.todos().tree().children("222000").len() == n;
    app.pump_until("the first", count(1));
    app.pump_until("the field", |rt| rt.state.todos().draft(Field::Sub).is_some_and(|d| !d.saving()));
    app.settle();
    assert_eq!((typed(&app).as_deref(), focused(&app.rt).as_deref()), (Some(""), Some(Field::Sub.key())), "ready for the next");
    letter(&mut app, "Second step");
    key(&mut app, Key::Enter);
    app.pump_until("the second", count(2));
    app.settle();
    let first = app.rt.state.todos().tree().children("222000")[0].clone();
    let first = stored(&app, &first);
    assert_eq!(
        (&first["title"], &first["tags"], &first["repo"], &first["parent"]),
        (&json!("First step"), &json!(["chore"]), &json!(pid("wb")), &json!("222000"))
    );
    // Escape gives up what is typed, and leaving the field empty takes it away.
    letter(&mut app, "Never");
    escape(&mut app.rt);
    app.settle();
    assert!(!has(&app, Field::Sub.key()) && !app.rt.state.todos().unsaved());
    letter(&mut app, "s");
    assert_eq!(focused(&app.rt).as_deref(), Some(Field::Sub.key()));
    app.rt.update(|_, tx| tx.blur());
    app.settle();
    assert!(!has(&app, Field::Sub.key()) && has(&app, "todo-sub-add"));
    // Half typed, it waits for its parent to be shown again, and holds the window open.
    letter(&mut app, "s");
    letter(&mut app, "Half");
    select(&mut app, PLAN);
    assert!(!has(&app, Field::Sub.key()));
    assert_eq!(app.rt.state.todos().unsaved_says(), ["A sub-todo of “Workbench chore”"]);
    select(&mut app, "222000");
    assert_eq!(typed(&app).as_deref(), Some("Half"));
}

#[test]
fn a_todo_moves_under_another_and_back_to_the_top() {
    let mut app = unfolded(&[]);
    select(&mut app, TREE);
    cmd(&mut app.rt, 'k');
    app.settle();
    let acts: Vec<String> = app.rt.state.todos().choices().into_iter().map(|c| c.label).collect();
    assert!(acts.contains(&"Move under todo…".to_owned()) && acts.contains(&"Make top-level".to_owned()), "{acts:?}");
    letter(&mut app, "move under");
    key(&mut app, Key::Enter);
    assert_eq!(app.rt.state.todos().menu.as_ref().map(|m| m.kind), Some(MenuKind::Parent));
    let offered: Vec<String> = app.rt.state.todos().choices().into_iter().map(|c| c.detail.unwrap_or_default()).collect();
    for never in [TREE, DEEP[0], DEEP[1], DEEP[2], PLAN, "c1a001"] {
        assert!(!offered.iter().any(|d| d.ends_with(never)), "{never} in {offered:?}");
    }
    assert!(offered.contains(&IMPORTER.to_owned()), "a finished parent on this tab can take more: {offered:?}");
    assert_eq!(offered.last().map(String::as_str), Some("workbench · 222000"), "those beside it first");
    letter(&mut app, "archive card");
    key(&mut app, Key::Enter);
    until_band(&mut app, "Moved under: Polish the archive card");
    assert_eq!(stored(&app, TREE)["parent"], json!(CARD));
    assert!(lists(&app, TREE) && selected(&app) == Some(TREE), "its new parent is unfolded to it");
    assert!(!app.rt.state.todos().list.is_marked(TREE));
    cmd(&mut app.rt, 'z');
    until_band(&mut app, "Undone: Draw the tree");
    assert_eq!(stored(&app, TREE)["parent"], json!(PLAN));
    app.rt.update(|w, tx| w.todos_mut().run(Action::TopLevel, tx));
    until_band(&mut app, "Made top-level: Draw the tree");
    assert_eq!(stored(&app, TREE)["parent"], Value::Null);
    let menu = |app: &mut TestApp| {
        cmd(&mut app.rt, 'k');
        app.settle();
        let acts = app.rt.state.todos().choices().into_iter().map(|c| c.label).collect::<Vec<_>>();
        escape(&mut app.rt);
        app.settle();
        acts
    };
    assert!(!menu(&mut app).contains(&"Make top-level".to_owned()));
    // Under a todo of another repo it goes there with all that is nested under it.
    app.rt.update(|w, tx| w.todos_mut().run(Action::Under, tx));
    app.settle();
    letter(&mut app, "workbench chore");
    key(&mut app, Key::Enter);
    until_band(&mut app, "Moved under: Workbench chore");
    assert_eq!([TREE, DEEP[2]].map(|id| stored(&app, id)["repo"].clone()), [json!(pid("wb")), json!(pid("wb"))]);
    assert!(!lists(&app, TREE) && selected(&app) == Some(TREE), "gone from this repo's list, and still shown");
    cmd(&mut app.rt, 'z');
    until_band(&mut app, "Undone: Draw the tree");
    assert_eq!(stored(&app, DEEP[2])["repo"], json!(pid("cm")));
    assert!(lists(&app, TREE));
}

#[test]
fn unfolded_parents_come_back_after_a_restart() {
    let mut app = unfolded(&[PLAN, "dead00"]);
    app.rt.update(|w, _| w.todos_mut().toggle_todo(TREE));
    app.settle();
    let key = app.rt.state.open_window_keys().pop().unwrap();
    let saved = relaunch_windows(&relaunch_windows_args(&app.rt.state.shared().relaunch_windows(&key)));
    let Some(WindowSpawn::Todos(seed)) = WindowSpawn::decode(saved[0].kind, &saved[0].state) else { panic!("{saved:?}") };
    assert_eq!(seed.unfolded, [PLAN, TREE], "one that is gone is dropped");
    let again = start(nested(), seed);
    assert!(lists(&again, TREE) && lists(&again, DEEP[0]) && !lists(&again, DEEP[1]) && !lists(&again, BACKUP));
    // A window saved without any opens folded.
    let old = json!({"scope": "all", "done": false});
    let Some(WindowSpawn::Todos(seed)) = WindowSpawn::decode(saved[0].kind, &old) else { panic!("{old}") };
    assert!(seed.unfolded.is_empty());
}

/// A sub-todo counts under its parent wherever the window says how many there are; only a claimed one has a row of its own.
#[test]
fn headings_the_tab_and_the_picker_count_parents() {
    let mut app = start(nested(), on(personal()));
    let headings = |app: &TestApp| {
        let rows = app.rt.state.todos().list.rows().iter();
        rows.filter_map(|r| match r {
            Row::Head { says, count } | Row::Fold { says, count, .. } => Some((says.clone(), *count)),
            _ => None,
        })
        .collect::<Vec<_>>()
    };
    let want = [("Claimed", 1), ("claude-manager", 5), ("workbench", 1)].map(|(says, n)| (says.to_owned(), n));
    assert_eq!((headings(&app), app.rt.state.todos().open_count()), (want.to_vec(), 6));
    app.rt.update(|w, _| w.todos_mut().toggle_todo(PLAN));
    app.settle();
    assert_eq!(headings(&app), want, "unfolding a parent changes no count");
    cmd(&mut app.rt, 'p');
    app.settle();
    let picker = app.rt.state.todos().picker_rows();
    let of = |name: &str| picker.iter().find(|r| r.label.text() == name).and_then(|r| r.count.clone());
    assert_eq!([of("claude-manager"), of("workbench")].map(Option::unwrap), ["5 todos", "1 todo"]);
}

/// Over every repo the fold of one and of a todo in it are two steps of ←.
#[test]
fn folding_goes_from_the_step_to_the_repo() {
    let mut app = start(nested(), on(personal()));
    select(&mut app, CARD);
    key(&mut app, Key::Right);
    assert!(lists(&app, "c3d001"));
    key(&mut app, Key::Left);
    assert!(!lists(&app, "c3d001") && lists(&app, CARD));
    key(&mut app, Key::Left);
    assert!(!lists(&app, CARD), "the repo's todos");
}
