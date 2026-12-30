//! The session header's Todos button and its popover (⇧⌘T): the workspace's todos, the quick add, and claims made as the
//! session shown.

use ccm_domain::window::WindowKind;
use ccm_ui::state::session_todos::{QUICK_ADD, TODOS_BUTTON, TODOS_POPOVER, TodosAt};
use rune::{Key, Mods};
use serde_json::{Value, json};

use super::fixture::{HOUR, Todo, has, lit, popover_seed, popover_session, says, show_session, store, stored};
use crate::registry::{pid, session_id};
use crate::support::{TestApp, click, cmd, cmd_shift, elements, escape, focused, press, type_text};

const OWN: &str = "aa0001";
const TAKEN: &str = "aa0002";
const ELSEWHERE: &str = "aa0003";

fn opened() -> TestApp {
    let mut app = popover_session();
    cmd_shift(&mut app.rt, 't');
    app.settle();
    app
}

fn key(app: &mut TestApp, k: Key) {
    press(&mut app.rt, k, Mods::default());
    app.settle();
}

fn until(app: &mut TestApp, id: &str, what: &str, done: impl Fn(&Value) -> bool) {
    let path = app.config.path().join("todos.json");
    app.pump_until(what, |_| {
        let doc: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        doc["items"].as_array().unwrap().iter().any(|t| t["id"] == id && done(t))
    });
    app.pump_until("the answer", |rt| rt.state.session().todo_asks_for_test() == 0);
    app.settle();
}

/// What the row `id` says, its button last.
fn row(app: &TestApp, id: &str) -> Vec<String> {
    elements(&app.rt).texts_under(&format!("board:{id}")).into_iter().map(str::to_owned).collect()
}

#[test]
fn the_button_counts_and_the_popover_groups() {
    let mut app = popover_session();
    assert!(elements(&app.rt).texts_under(TODOS_BUTTON).contains(&"Todos 3"));
    cmd_shift(&mut app.rt, 't');
    app.settle();
    assert_eq!(focused(&app.rt).as_deref(), Some(QUICK_ADD));
    assert!(has(&app, "group:Claimed from elsewhere") && !has(&app, "group:In this workspace"), "the title already names the workspace");
    assert_eq!(row(&app, OWN), ["Rerun the probe on a clean profile", "Claim"]);
    assert_eq!(row(&app, TAKEN).last().map(String::as_str), Some("Take over"));
    let elsewhere = row(&app, ELSEWHERE);
    assert!(elsewhere.contains(&"Claimed here".to_owned()) && elsewhere.contains(&"· claude-manager".to_owned()), "{elsewhere:?}");
    assert_eq!(elsewhere.last().map(String::as_str), Some("Release"));
    cmd_shift(&mut app.rt, 't');
    app.settle();
    assert!(!has(&app, TODOS_POPOVER));
    // A press opens it as well, and Escape closes it.
    click(&mut app.rt, TODOS_BUTTON);
    app.settle();
    escape(&mut app.rt);
    app.settle();
    assert!(!has(&app, TODOS_POPOVER));
}

/// A row's button shows only where the pointer or the keys are, takes no room from the title, and the keys line says what
/// they do there.
#[test]
fn a_rows_button_waits_for_the_pointer_or_the_keys() {
    let mut app = opened();
    let shown = |app: &TestApp| {
        let rows = app.rt.elements().into_iter().filter(|e| e.key.as_deref() == Some("row-act") && e.opacity > 0.0);
        rows.map(|e| e.path).collect::<Vec<_>>()
    };
    let hints = |app: &TestApp| elements(&app.rt).texts_under("board-legend").join(" ");
    app.rt.pointer_leave();
    app.settle();
    assert_eq!(shown(&app), [""; 0]);
    assert!(hints(&app).starts_with("↵ add ⇥ scope"), "{}", hints(&app));
    key(&mut app, Key::Down);
    assert!(matches!(&shown(&app)[..], [one] if one.contains(OWN)), "{:?}", shown(&app));
    assert!(hints(&app).starts_with("x done c claim"), "{}", hints(&app));
    let at = app.rt.find(&format!("board:{TAKEN}")).unwrap();
    app.rt.pointer_move(at.0, at.1);
    app.settle();
    assert!(shown(&app).iter().any(|path| path.contains(TAKEN)), "{:?}", shown(&app));
}

#[test]
fn the_quick_add_files_here_or_to_the_repo_and_keeps_what_was_typed() {
    let mut app = opened();
    type_text(&mut app.rt, "Check the icon at 1x");
    escape(&mut app.rt);
    app.settle();
    cmd_shift(&mut app.rt, 't');
    app.settle();
    assert_eq!(app.rt.state.session().quick_add().map(|e| e.text.as_str()), Some("Check the icon at 1x"));
    key(&mut app, Key::Enter);
    app.pump_until("the new row", |rt| rt.state.session().board().is_some_and(|b| b.rows.len() == 4));
    app.settle();
    let first = app.rt.state.session().board().unwrap().rows[0].clone();
    assert_eq!((first.title.as_str(), first.own), ("Check the icon at 1x", true), "on top of its group");
    assert_eq!(stored(&app, &first.id)["workspace"], json!(pid("selector")));
    assert_eq!(focused(&app.rt).as_deref(), Some(QUICK_ADD), "ready for another");
    // ⇥ sends the next one to the repo, which this popover does not list.
    key(&mut app, Key::Tab);
    assert!(elements(&app.rt).texts_under("quick-place").contains(&"claude-manager"));
    type_text(&mut app.rt, "For the repo");
    key(&mut app, Key::Enter);
    app.pump_until("the word on it", |rt| elements(rt).text("board-says") == Some("Added to claude-manager"));
    assert_eq!(app.rt.state.session().board().unwrap().rows.len(), 4);
}

#[test]
fn rows_are_claimed_taken_over_and_released_as_this_session() {
    let mut app = opened();
    key(&mut app, Key::Down);
    assert_eq!(focused(&app.rt).as_deref(), Some(TODOS_POPOVER));
    type_text(&mut app.rt, "c");
    let mine = json!(session_id(2));
    until(&mut app, OWN, "the claim", |t| t["claimed_by"]["session"] == mine);
    assert_eq!(row(&app, OWN).last().map(String::as_str), Some("Release"));
    key(&mut app, Key::Down);
    type_text(&mut app.rt, "c");
    until(&mut app, TAKEN, "the takeover", |t| t["claimed_by"]["session"] == mine);
    // One claimed from elsewhere goes back to its list, and stays here with its way back.
    key(&mut app, Key::Down);
    type_text(&mut app.rt, "c");
    until(&mut app, ELSEWHERE, "the release", |t| t["claimed_by"].is_null());
    assert_eq!(row(&app, ELSEWHERE)[1..], ["· released", "Undo"]);
    assert_eq!(app.rt.state.session().todo_count(), 2);
    cmd(&mut app.rt, 'z');
    until(&mut app, ELSEWHERE, "the undo", |t| t["claimed_by"]["session"] == mine);
    assert_eq!(row(&app, ELSEWHERE).last().map(String::as_str), Some("Release"));
}

/// Another session's claim is taken only as it was shown.
#[test]
fn a_takeover_of_a_claim_that_moved_on_is_refused() {
    let mut app = opened();
    let path = app.config.path().join("todos.json");
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    doc["items"][1]["claimed_by"]["session"] = json!("someone-else");
    std::fs::write(&path, doc.to_string()).unwrap();
    app.rt.update(|w, _| w.session_mut().board_act(TAKEN, ccm_ui::state::board::Act::Claim));
    app.pump_until("the refusal", |rt| rt.state.session().board().is_some_and(|b| b.says.as_ref().is_some_and(|s| s.1)));
    assert_eq!(stored(&app, TAKEN)["claimed_by"]["session"], "someone-else");
}

#[test]
fn a_ticked_row_stays_until_it_closes_and_a_row_opens_in_place() {
    let mut app = opened();
    click(&mut app.rt, &format!("tick:{OWN}"));
    until(&mut app, OWN, "the finish", |t| !t["done_at"].is_null());
    assert_eq!(row(&app, OWN)[1..], ["· done", "Undo"]);
    let windows = app.rt.state.open_window_keys().len();
    click(&mut app.rt, "undo");
    until(&mut app, OWN, "the undo", |t| t["done_at"].is_null());
    assert_eq!(row(&app, OWN).last().map(String::as_str), Some("Claim"));
    key(&mut app, Key::Down);
    key(&mut app, Key::Enter);
    assert_eq!(says(&app, "board-place"), "Personal › claude-manager › Selector Redesign");
    // M sends it to the repo, out of the workspace's way.
    type_text(&mut app.rt, "m");
    until(&mut app, OWN, "the move", |t| t["repo"] == json!(pid("cm")));
    assert_eq!(row(&app, OWN)[1..], ["· moved to claude-manager", "Undo"]);
    click(&mut app.rt, "board-window");
    app.settle();
    assert!(!has(&app, TODOS_POPOVER));
    let keys = app.rt.state.open_window_keys();
    assert_eq!((keys.len(), app.rt.state.shared().kind(&keys[windows])), (windows + 1, Some(WindowKind::Todos)));
}

/// A sub-todo names its parent, which is finished here with it still open.
#[test]
fn a_parent_is_ticked_with_its_sub_todo_still_open() {
    let mut app = popover_seed()
        .files(|config, _| {
            let own = |id: &str, title: &str, ago| Todo::new(id, title, ago).workspace("selector");
            store(config, &[own(OWN, "Ship the probe", HOUR), own(TAKEN, "Run it on a clean profile", 2 * HOUR).under(OWN)]);
        })
        .start();
    show_session(&mut app);
    app.poll_until("its todos", |rt| rt.state.session().todo_count() == 2);
    cmd_shift(&mut app.rt, 't');
    app.settle();
    assert_eq!(row(&app, TAKEN), ["Run it on a clean profile", "↳ Ship the probe", "Claim"]);
    click(&mut app.rt, &format!("tick:{OWN}"));
    until(&mut app, OWN, "the finish", |t| !t["done_at"].is_null());
    assert_eq!(row(&app, OWN)[1..], ["· done", "Undo"]);
    assert_eq!((row(&app, TAKEN)[1].as_str(), app.rt.state.session().todo_count()), ("↳ Ship the probe", 1));
}

/// The row under the keys stays lit once it is dealt with, and the keys go on from it.
#[test]
fn a_row_dealt_with_keeps_the_keys() {
    let mut app = opened();
    key(&mut app, Key::Down);
    let at_rest = lit(&app, TAKEN);
    assert!(lit(&app, OWN) && !at_rest);
    type_text(&mut app.rt, "x");
    until(&mut app, OWN, "the finish", |t| !t["done_at"].is_null());
    assert!(lit(&app, OWN), "settled, and still where the keys are");
    key(&mut app, Key::Down);
    assert!(lit(&app, TAKEN) && !lit(&app, OWN));
    key(&mut app, Key::Up);
    assert!(lit(&app, OWN));
}

#[test]
fn a_session_outside_a_workspace_opens_a_window() {
    let mut app = popover_session();
    let stray = app.row("session-14");
    crate::support::reveal(&mut app.rt, &stray);
    click(&mut app.rt, &stray);
    app.settle();
    assert!(matches!(app.rt.state.session().todos_at(), Some(TodosAt::Window(_))));
    assert!(elements(&app.rt).texts_under(TODOS_BUTTON).contains(&"Todos"), "no count");
    cmd_shift(&mut app.rt, 't');
    app.settle();
    assert!(!has(&app, TODOS_POPOVER));
    assert_eq!(app.rt.state.open_window_keys().len(), 2);
}
