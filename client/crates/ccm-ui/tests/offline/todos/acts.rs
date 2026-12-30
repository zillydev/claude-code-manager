//! What the keys do to a todo: done and back with its claim, claims, moves, tags and blockers, each undone in turn.

use ccm_ui::state::todos::{Field, MenuKind, Purpose};
use rune::{Key, Mods};
use serde_json::{Value, json};

use super::fixture::{
    ARCHIVE_TODO, ATTACHMENTS, CHIP, RESIZE, agent_edits, backlog, has, hold_store, manager, on, personal, says, start, stored,
};
use crate::registry::{pid, session_id};
use crate::support::{TestApp, click, cmd, elements, escape, press, type_text};

fn letter(app: &mut TestApp, c: &str) {
    type_text(&mut app.rt, c);
    app.settle();
}

fn enter(app: &mut TestApp) {
    press(&mut app.rt, Key::Enter, Mods::default());
    app.settle();
}

fn on_todo(id: &str) -> TestApp {
    let mut app = start(backlog(), on(manager()));
    app.rt.update(|w, _| w.todos_mut().select(id));
    app.settle();
    app
}

fn until_band(app: &mut TestApp, starts: &str) {
    app.pump_until(starts, |rt| rt.state.todos().band().is_some_and(|b| b.says.starts_with(starts)));
    app.settle();
}

fn undo(app: &mut TestApp) {
    cmd(&mut app.rt, 'z');
    until_band(app, "Undone");
}

#[test]
fn done_leaves_at_once_and_undo_brings_back_the_claim() {
    let mut app = on_todo(ATTACHMENTS);
    let holder = |t: &Value| [t["claimed_by"]["workspace"].clone(), t["claimed_by"]["session"].clone()];
    let held = holder(&stored(&app, ATTACHMENTS));
    type_text(&mut app.rt, "x");
    assert_eq!(app.rt.state.todos().selected_id(), Some(CHIP), "the next row takes its place before the store answers");
    until_band(&mut app, "Done: Attachments vanish");
    let done = stored(&app, ATTACHMENTS);
    assert_eq!(done["done_by"], json!({"workspace": pid("uuid"), "session": session_id(0)}), "the claimant finished it");
    assert_eq!(done["claimed_by"], Value::Null);
    // The line stands until the next act, whatever is read meanwhile.
    press(&mut app.rt, Key::Down, Mods::default());
    app.settle();
    assert!(says(&app, "todos-band").starts_with("Done: "));
    click(&mut app.rt, "todos-undo");
    until_band(&mut app, "Undone");
    let back = stored(&app, ATTACHMENTS);
    assert_eq!((&back["done_at"], holder(&back)), (&Value::Null, held), "open, and claimed as it was");
    assert_eq!(app.rt.state.todos().selected_id(), Some(ATTACHMENTS));
    assert!(!has(&app, "todos-pill"), "with nothing left to undo it goes");
    assert_eq!(back["notes"].as_array().map(Vec::len), Some(3), "Undo leaves no note");
}

/// Pressing Done leaves the title's field, whose save moves the revision Done must name: Done goes out after it.
#[test]
fn done_pressed_from_a_field_follows_its_save() {
    let mut app = on_todo(RESIZE);
    letter(&mut app, "e");
    letter(&mut app, " (seen twice)");
    click(&mut app.rt, "todo-done");
    until_band(&mut app, "Done: ");
    let done = stored(&app, RESIZE);
    assert!(done["title"].as_str().unwrap().ends_with("(seen twice)") && !done["done_at"].is_null(), "{done}");
}

/// A finished todo takes no text: Reopen goes out without it, and what was typed is saved once the todo takes it.
#[test]
fn reopening_saves_the_text_typed_before_an_agent_finished_it() {
    let mut app = on_todo(RESIZE);
    app.rt.update(|w, _| w.todos_mut().edit(Field::Body));
    letter(&mut app, "Typed meanwhile");
    agent_edits(&mut app, RESIZE, "audit", |t| {
        (t["done_at"], t["done_by"]) = (t["updated_at"].clone(), json!({}));
        t["completion"] = json!("019b3f2a-7c41-7000-8000-0000ffffffff");
    });
    app.pump_until("the finish", |rt| elements(rt).has("todo-reopen"));
    app.settle();
    assert_eq!(crate::support::focused(&app.rt).as_deref(), Some(Field::Body.key()), "the finish leaves the keyboard where it was");
    let asked = asks(&app);
    click(&mut app.rt, "todo-reopen");
    app.pump_until("the text", |rt| rt.state.todos().selected().is_some_and(|i| i.body.as_deref() == Some("Typed meanwhile")));
    app.settle();
    assert_eq!(stored(&app, RESIZE)["done_at"], Value::Null);
    assert_eq!(asks(&app) - asked, 2, "one Reopen and one save of the text");
    assert!(!app.rt.state.todos().unsaved());
}

/// The number the window's next ask takes: every ask before it took one.
fn asks(app: &TestApp) -> u64 {
    app.rt.state.shared().asks_for_test()
}

/// The store refuses a title it cannot take however often it is sent, so a Done behind it is given up, not tried again.
#[test]
fn a_refused_save_gives_up_the_done_behind_it() {
    let mut app = on_todo(RESIZE);
    // Finished on disk with no word to this window, which still offers Done and saves the title first.
    let path = app.config.path().join("todos.json");
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let item = doc["items"].as_array_mut().unwrap().iter_mut().find(|t| t["id"] == RESIZE).unwrap();
    (item["done_at"], item["done_by"]) = (item["updated_at"].clone(), json!({}));
    item["completion"] = json!("019b3f2a-7c41-7000-8000-0000ffffffff");
    letter(&mut app, "e");
    letter(&mut app, " (mine)");
    let store = hold_store(app.config.path());
    std::fs::write(&path, doc.to_string()).unwrap();
    let asked = asks(&app);
    click(&mut app.rt, "todo-done");
    drop(store);
    until_band(&mut app, "Not done: the title was not saved");
    for _ in 0..20 {
        app.backend.poll_now();
        app.settle();
    }
    assert_eq!(asks(&app) - asked, 1, "the title went out once, and Done never");
    assert_eq!(says(&app, "todos-band"), "Not done: the title was not saved");
    assert!(has(&app, "todo-conflict"), "and what was typed is still there, with why");
    assert_eq!(app.rt.state.todos().selected_id(), Some(RESIZE));
}

#[test]
fn the_ring_finishes_a_todo_without_opening_it() {
    let mut app = on_todo(ATTACHMENTS);
    click(&mut app.rt, &format!("tick:{RESIZE}"));
    until_band(&mut app, "Done: Sidebar resize");
    assert_eq!(app.rt.state.todos().selected_id(), Some(ATTACHMENTS), "the todo shown stays");
    assert_eq!(stored(&app, RESIZE)["done_by"], json!({}), "unclaimed, it is the user's");
    // On the Done tab the mark is no button; X and the header's button reopen.
    cmd(&mut app.rt, '2');
    app.settle();
    assert!(!has(&app, &format!("tick:{RESIZE}")));
    app.rt.update(|w, _| w.todos_mut().select(RESIZE));
    app.settle();
    click(&mut app.rt, "todo-reopen");
    until_band(&mut app, "Reopened");
    let open = stored(&app, RESIZE);
    assert_eq!(open["done_at"], Value::Null);
    assert!(open["notes"][2]["text"].as_str().unwrap().starts_with("Reopened. Was done"));
}

#[test]
fn undo_walks_back_and_steps_over_what_changed_since() {
    let mut app = on_todo(RESIZE);
    letter(&mut app, "t");
    type_text(&mut app.rt, "tray");
    enter(&mut app);
    until_band(&mut app, "Tags changed");
    escape(&mut app.rt);
    app.settle();
    assert_eq!(stored(&app, RESIZE)["tags"], json!(["bug", "client", "tray"]));
    app.rt.update(|w, _| w.todos_mut().select(ARCHIVE_TODO));
    letter(&mut app, "x");
    until_band(&mut app, "Done: Keep archived");
    // An agent reopens it and finishes it again: that finish is not this window's to undo.
    agent_edits(&mut app, ARCHIVE_TODO, "audit", |t| t["completion"] = json!("019b3f2a-7c41-7000-8000-0000ffffffff"));
    app.settle();
    cmd(&mut app.rt, 'z');
    until_band(&mut app, "Can’t undo: Keep archived work");
    assert!(app.rt.state.todos().band().is_some_and(|b| b.undo), "the tag change is still there to undo");
    assert!(has(&app, "todos-undo") && says(&app, "todos-band").starts_with("Can’t undo"), "why shows with the way on");
    undo(&mut app);
    assert_eq!(stored(&app, RESIZE)["tags"], json!(["bug", "client"]));
    assert!(!stored(&app, ARCHIVE_TODO)["done_at"].is_null());
    cmd(&mut app.rt, 'z');
    app.settle();
    assert_eq!(app.rt.state.todos().band().map(|b| b.says.as_str()), Some("Nothing to undo"));
    assert!(!has(&app, "todos-pill"));
}

/// The pill names what the next ⌘Z takes back, through acts that cannot be undone and back past the ones that were.
#[test]
fn the_pill_names_what_undo_takes_back() {
    let mut app = on_todo(RESIZE);
    letter(&mut app, "x");
    until_band(&mut app, "Done: Sidebar resize");
    app.rt.update(|w, _| w.todos_mut().select(CHIP));
    letter(&mut app, "x");
    until_band(&mut app, "Done: Claim chip");
    app.rt.update(|w, tx| w.todos_mut().copy_id(tx));
    app.settle();
    assert_eq!(says(&app, "todos-band"), "Done: Claim chip stays after archive", "copying took nothing back");
    cmd(&mut app.rt, 'z');
    until_band(&mut app, "Undone: Claim chip");
    assert!(says(&app, "todos-band").starts_with("Done: Sidebar resize"));
    cmd(&mut app.rt, 'z');
    until_band(&mut app, "Undone: Sidebar resize");
    assert!(!has(&app, "todos-pill"));
}

/// A tick stored while another waits can be undone like any other, so the pill never names an older act over it.
#[test]
fn the_pill_names_a_tag_change_another_one_followed() {
    let mut app = on_todo(ARCHIVE_TODO);
    letter(&mut app, "x");
    until_band(&mut app, "Done: Keep archived");
    app.rt.update(|w, _| w.todos_mut().select(RESIZE));
    let store = hold_store(app.config.path());
    letter(&mut app, "t");
    for tag in ["one", "two"] {
        type_text(&mut app.rt, tag);
        press(&mut app.rt, Key::Enter, Mods::default());
    }
    escape(&mut app.rt);
    drop(store);
    until_band(&mut app, "Tags changed");
    for (tags, next) in [(json!(["bug", "client", "one"]), "Tags changed"), (json!(["bug", "client"]), "Done: Keep archived")] {
        assert_eq!(says(&app, "todos-band"), "Tags changed");
        cmd(&mut app.rt, 'z');
        app.pump_until("the undo", |rt| rt.state.todos().selected().is_some_and(|i| json!(i.tags) == tags));
        app.settle();
        assert!(says(&app, "todos-band").starts_with(next), "after {tags}: {}", says(&app, "todos-band"));
    }
    cmd(&mut app.rt, 'z');
    until_band(&mut app, "Undone: Keep archived");
    assert_eq!(stored(&app, ARCHIVE_TODO)["done_at"], Value::Null);
    assert!(!has(&app, "todos-pill"));
}

/// An act that can no longer be undone takes its own label with it, and the one before keeps its.
#[test]
fn a_stale_undo_leaves_the_next_ones_label() {
    let mut app = on_todo(ARCHIVE_TODO);
    letter(&mut app, "x");
    until_band(&mut app, "Done: Keep archived");
    app.rt.update(|w, _| w.todos_mut().select(RESIZE));
    letter(&mut app, "t");
    type_text(&mut app.rt, "tray");
    enter(&mut app);
    until_band(&mut app, "Tags changed");
    escape(&mut app.rt);
    agent_edits(&mut app, RESIZE, "audit", |t| t["tags"] = json!(["agent"]));
    app.settle();
    cmd(&mut app.rt, 'z');
    until_band(&mut app, "Can’t undo: Sidebar resize");
    app.rt.update(|w, tx| w.todos_mut().copy_id(tx));
    app.settle();
    assert!(says(&app, "todos-band").starts_with("Done: Keep archived"), "{}", says(&app, "todos-band"));
}

#[test]
fn claims_are_released_undone_and_given_to_a_workspace() {
    let mut app = on_todo(CHIP);
    letter(&mut app, "c");
    until_band(&mut app, "Released from CCM Todo");
    assert_eq!(stored(&app, CHIP)["claimed_by"], Value::Null);
    undo(&mut app);
    assert_eq!(stored(&app, CHIP)["claimed_by"]["workspace"], json!(pid("todo")));
    app.rt.update(|w, _| w.todos_mut().select(RESIZE));
    letter(&mut app, "c");
    let offered: Vec<String> = app.rt.state.todos().choices().into_iter().map(|c| c.label).collect();
    assert!(offered.contains(&"Selector Redesign".to_owned()) && !offered.contains(&"Proj KB Audit".to_owned()), "its repo's: {offered:?}");
    assert!(!offered.contains(&"Todo Claims".to_owned()), "none archived");
    type_text(&mut app.rt, "selector");
    enter(&mut app);
    until_band(&mut app, "Claimed for Selector Redesign");
    assert_eq!(stored(&app, RESIZE)["claimed_by"]["session"], Value::Null);
    // Nothing about a claim leads to a chat.
    let asked = app.rt.state.shared().focus_asked();
    click(&mut app.rt, "claim");
    app.settle();
    assert_eq!((app.rt.state.shared().focus_asked(), app.rt.state.open_window_keys().len()), (asked, 1));
    // A workspace's own todo is claimed from its session.
    app.rt.update(|w, _| w.todos_mut().select("ab12cd"));
    app.settle();
    assert!(!has(&app, "todo-claim-for"));
    letter(&mut app, "c");
    assert!(says(&app, "todos-band").contains("from its session"));
}

#[test]
fn a_move_goes_through_the_picker_and_comes_back() {
    let mut app = on_todo(RESIZE);
    letter(&mut app, "m");
    assert_eq!(app.rt.state.todos().picker.as_ref().map(|p| p.purpose.clone()), Some(Purpose::Move(RESIZE.into())));
    assert!(!app.rt.state.todos().picker_rows().iter().any(|r| r.pick.is_none() && r.label.name == "All todos"));
    type_text(&mut app.rt, "workbench");
    enter(&mut app);
    until_band(&mut app, "Moved to workbench");
    assert_eq!(stored(&app, RESIZE)["repo"], json!(pid("wb")));
    assert!(!has(&app, &format!("todo:{RESIZE}")), "it left this repo's list");
    assert_eq!(app.rt.state.todos().selected_id(), Some(RESIZE), "and is still shown");
    undo(&mut app);
    assert_eq!(stored(&app, RESIZE)["repo"], json!(pid("cm")));
}

#[test]
fn blockers_are_added_by_title_and_let_go() {
    let mut app = on_todo(RESIZE);
    letter(&mut app, "b");
    let [_, _, w, h] = crate::support::rect(&app.rt, "todos-menu");
    assert!(w > 0.0 && h > 0.0, "with no blocker yet the picker still has a row to hang from: {w}×{h}");
    assert_eq!(app.rt.state.todos().menu.as_ref().map(|m| m.kind), Some(MenuKind::Blocker));
    type_text(&mut app.rt, "keep archived");
    enter(&mut app);
    until_band(&mut app, "Waits for 9be576");
    assert_eq!(stored(&app, RESIZE)["blocked_by"], json!([ARCHIVE_TODO]));
    assert!(elements(&app.rt).has(&format!("blocker:{ARCHIVE_TODO}")));
    click(&mut app.rt, "unblock");
    until_band(&mut app, "No longer waits");
    assert!(!has(&app, "todo-blocked"));
    // A cycle is the store's to refuse, and it says so.
    app.rt.update(|w, _| w.todos_mut().select(ARCHIVE_TODO));
    letter(&mut app, "b");
    type_text(&mut app.rt, "3fa9c1");
    enter(&mut app);
    app.pump_until("the refusal", |rt| rt.state.todos().band().is_some_and(|b| b.failed));
    app.settle();
    assert!(says(&app, "todos-band").contains("cycle"), "{}", says(&app, "todos-band"));
}

/// Two ticks before the first is answered are two changes to one set, not a conflict with itself.
#[test]
fn quick_ticks_and_an_agents_tag_all_land() {
    let mut app = on_todo(RESIZE);
    letter(&mut app, "t");
    for tag in ["one", "two", "three"] {
        type_text(&mut app.rt, tag);
        press(&mut app.rt, Key::Enter, Mods::default());
    }
    assert!(elements(&app.rt).texts_under("todo-tags").contains(&"three"), "drawn as ticked");
    app.pump_until("every tag", |rt| rt.state.todos().selected().is_some_and(|i| i.tags.len() == 5));
    app.settle();
    assert_eq!(stored(&app, RESIZE)["tags"], json!(["bug", "client", "one", "two", "three"]));
}

#[test]
fn the_action_menu_lists_each_act_with_its_key() {
    let mut app = start(backlog(), on(personal()));
    cmd(&mut app.rt, 'k');
    app.settle();
    let acts: Vec<(String, String)> = app.rt.state.todos().choices().into_iter().map(|c| (c.label, c.detail.unwrap_or_default())).collect();
    for want in [("Mark done", "X"), ("Release", "C"), ("Move to…", "M"), ("Copy as Markdown", "")] {
        assert!(acts.contains(&(want.0.to_owned(), want.1.to_owned())), "{want:?} in {acts:?}");
    }
    type_text(&mut app.rt, "add a note");
    enter(&mut app);
    assert_eq!(crate::support::focused(&app.rt).as_deref(), Some("todo-note-field"));
}
