//! A todo edited in place, against a real store that agents write too: each field saved on its own, a draft never
//! replaced, and what waits when a window goes with something unsaved.

use ccm_domain::backend::todos::{TodoCommand, TodoOutcome};
use ccm_ui::state::todos::{Field, MenuKind, NEW_BODY, NEW_TITLE};
use ccm_ui::state::{WindowEvent, on_close, quit_request};
use ccm_ui::{WindowSpawn, state::close_request};
use rune::{ClipboardContent, ClipboardImage, CloseResponse, Key, Mods, QuitResponse};
use serde_json::json;

use super::fixture::{ATTACHMENTS, RESIZE, agent_edits, backlog, blob, has, hold_store, manager, on, personal, says, start, stored};
use crate::support::{SHIFT, TestApp, click, cmd, elements, escape, focused, press, settle, type_text};

const CMD: Mods = Mods { cmd: true, logo: false, alt: false, ctrl: false, shift: false };

fn letter(app: &mut TestApp, c: &str) {
    type_text(&mut app.rt, c);
    app.settle();
}

fn key(app: &mut TestApp, k: Key, mods: Mods) {
    press(&mut app.rt, k, mods);
    app.settle();
}

fn open(id: &str) -> TestApp {
    let mut app = start(backlog(), on(manager()));
    app.rt.update(|w, _| w.todos_mut().open(id));
    app.settle();
    app
}

/// Waits until `todos.json` holds what `done` wants of `id` and the window heard its save was taken.
fn until_stored(app: &mut TestApp, id: &str, what: &str, done: impl Fn(&serde_json::Value) -> bool) {
    let path = app.config.path().join("todos.json");
    let id = id.to_owned();
    app.pump_until(what, |_| {
        let doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        doc["items"].as_array().unwrap().iter().any(|t| t["id"] == *id && done(t))
    });
    app.pump_until("the answer", |rt| {
        let s = rt.state.todos();
        Field::ALL.into_iter().all(|f| s.draft(f).is_none_or(|d| !d.saving()))
    });
    app.settle();
}

#[test]
fn a_title_and_its_text_save_on_their_own() {
    let mut app = open(RESIZE);
    letter(&mut app, "e");
    assert_eq!(focused(&app.rt).as_deref(), Some(Field::Title.key()));
    cmd(&mut app.rt, 'a');
    letter(&mut app, "Keep focus on a resize");
    // Tab goes on to the text, and leaving the title saved it.
    key(&mut app, Key::Tab, Mods::default());
    assert_eq!(focused(&app.rt).as_deref(), Some(Field::Body.key()));
    until_stored(&mut app, RESIZE, "the title", |t| t["title"] == "Keep focus on a resize");
    assert_eq!(stored(&app, RESIZE)["body"], serde_json::Value::Null, "the text was not sent with it");
    letter(&mut app, "First");
    key(&mut app, Key::Enter, Mods::default());
    letter(&mut app, "second");
    key(&mut app, Key::Enter, CMD);
    until_stored(&mut app, RESIZE, "the text", |t| t["body"] == "First\nsecond");
    assert!(!has(&app, Field::Body.key()) && says(&app, "todo-title") == "Keep focus on a resize");
    // Escape puts back what is stored.
    letter(&mut app, "e");
    letter(&mut app, " never");
    escape(&mut app.rt);
    app.settle();
    assert_eq!(says(&app, "todo-title"), "Keep focus on a resize");
    assert!(!app.rt.state.todos().has_drafts_on(RESIZE) && stored(&app, RESIZE)["title"] == "Keep focus on a resize");
}

/// Going into a field moves neither its text nor anything under it.
#[test]
fn editing_moves_nothing_on_the_page() {
    let mut app = open(ATTACHMENTS);
    let at = |app: &TestApp, key: &str| crate::support::rect(&app.rt, key);
    let (title, facts) = (at(&app, "todo-title-edit"), at(&app, "todo-facts"));
    letter(&mut app, "e");
    let field = at(&app, Field::Title.key());
    // The box at rest has an edge of its own, clear, just outside where the field's padding starts.
    for (rest, edited) in [(title[0], field[0]), (title[1], field[1]), (title[3], field[3])] {
        assert!((rest - edited).abs() <= 2.0, "{title:?} became {field:?}");
    }
    assert_eq!(at(&app, "todo-facts"), facts);
    escape(&mut app.rt);
    app.settle();
    let (text, files) = (at(&app, "todo-text-edit"), at(&app, "todo-files"));
    app.rt.update(|w, _| w.todos_mut().edit(Field::Body));
    app.settle();
    let field = at(&app, Field::Body.key());
    assert!((text[0] - field[0]).abs() <= 2.0 && (text[1] - field[1]).abs() <= 2.0, "{text:?} became {field:?}");
    assert_eq!(at(&app, "todo-files"), files, "what is under the text stays put");
}

/// A file named in the text opens where it stands: pressing it edits nothing, pressing the words beside it does.
#[test]
fn pressing_a_file_in_the_text_does_not_edit_it() {
    let mut app = open(ATTACHMENTS);
    let link = app.rt.elements().into_iter().find(|e| e.path.contains("todo-text") && e.path.contains("#link-"));
    let [x, y, w, h] = link.expect("the text names a file").rect;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    app.rt.pointer_move(x, y);
    app.rt.pointer_down(x, y);
    app.rt.pointer_up(x, y);
    app.settle();
    assert!(app.rt.state.todos().draft(Field::Body).is_none());
    click(&mut app.rt, "todo-text-edit");
    app.settle();
    assert!(app.rt.state.todos().draft(Field::Body).is_some());
}

/// The pane that has the keyboard stays as the window narrows past the point where both fit, and back.
#[test]
fn a_field_keeps_the_keyboard_through_a_resize() {
    let mut app = open(RESIZE);
    letter(&mut app, "e");
    letter(&mut app, "!");
    for width in [640.0, 1040.0, 700.0] {
        app.rt.set_viewport((width, 560.0), crate::support::SCALE);
        settle(&mut app.rt);
        assert_eq!(focused(&app.rt).as_deref(), Some(Field::Title.key()), "at {width}");
    }
    letter(&mut app, "?");
    assert!(app.rt.state.todos().draft(Field::Title).is_some_and(|d| d.edit.text.ends_with("!?")));
}

/// Plain letters and ⌘Z belong to a field while one has the keyboard.
#[test]
fn letters_typed_in_a_field_act_on_nothing() {
    let mut app = open(RESIZE);
    letter(&mut app, "a");
    assert_eq!(focused(&app.rt).as_deref(), Some(Field::Note.key()));
    letter(&mut app, "x n / m");
    cmd(&mut app.rt, 'z');
    app.settle();
    assert!(app.rt.state.todos().new.is_none() && app.rt.state.todos().band().is_none());
    letter(&mut app, "One line");
    key(&mut app, Key::Enter, SHIFT);
    letter(&mut app, "and two");
    key(&mut app, Key::Enter, Mods::default());
    until_stored(&mut app, RESIZE, "the note", |t| t["notes"].as_array().is_some_and(|n| n.len() == 3));
    let note = stored(&app, RESIZE)["notes"][2].clone();
    assert_eq!((note["text"].as_str(), &note["author"]), (Some("One line\nand two"), &json!({})), "the user's own");
    assert_eq!(app.rt.state.todos().draft(Field::Note).map(|d| d.edit.text.clone()).as_deref(), Some(""), "ready for another");
    assert_eq!(focused(&app.rt).as_deref(), Some(Field::Note.key()));
}

#[test]
fn an_agents_edit_never_replaces_what_is_being_typed() {
    for mine in [true, false] {
        let mut app = open(ATTACHMENTS);
        letter(&mut app, "e");
        letter(&mut app, " (mine)");
        agent_edits(&mut app, ATTACHMENTS, "audit", |t| {
            t["title"] = json!("Theirs");
            t["tags"] = json!(["bug", "agent"]);
        });
        app.pump_until("the conflict", |rt| elements(rt).has("todo-conflict"));
        app.settle();
        let typed = "Attachments vanish after a todo is moved between spaces (mine)";
        assert_eq!(app.rt.state.todos().draft(Field::Title).map(|d| d.edit.text.clone()).as_deref(), Some(typed));
        assert!(elements(&app.rt).texts_under("todo-tags").contains(&"agent"), "what is not being edited changes at once");
        let why = says(&app, "why");
        assert!(why.starts_with("Last changed by Proj KB Audit at 15:00."), "{why}");
        assert!(says(&app, "conflict-theirs").ends_with("Theirs"));
        // Leaving the field sends nothing while the choice waits.
        escape_field(&mut app);
        assert_eq!(stored(&app, ATTACHMENTS)["title"], "Theirs");
        click(&mut app.rt, if mine { "conflict-keep" } else { "conflict-load" });
        let want = if mine { typed } else { "Theirs" };
        until_stored(&mut app, ATTACHMENTS, "the choice", |t| t["title"] == want);
        app.pump_until("no conflict", |rt| !elements(rt).has("todo-conflict") && elements(rt).text("todo-title") == Some(want));
        assert_eq!(stored(&app, ATTACHMENTS)["tags"], json!(["bug", "agent"]), "only the title was written");
    }
}

/// Leaves a field by pressing something else in the pane, as a reader does.
fn escape_field(app: &mut TestApp) {
    click(&mut app.rt, "notes-head");
    app.settle();
}

/// A change this window has not heard of yet is refused by the store, which hands the newer text back.
#[test]
fn a_save_over_a_newer_text_waits_for_a_choice() {
    let mut app = open(ATTACHMENTS);
    letter(&mut app, "e");
    letter(&mut app, "!");
    // The file changes with no word to the window before its save goes out.
    let path = app.config.path().join("todos.json");
    let text = std::fs::read_to_string(&path).unwrap().replacen(
        "\"title\":\"Attachments vanish after a todo is moved between spaces\"",
        "\"title\":\"Newer\"",
        1,
    );
    std::fs::write(&path, text).unwrap();
    key(&mut app, Key::Enter, Mods::default());
    app.pump_until("the refusal", |rt| elements(rt).has("todo-conflict"));
    assert_eq!(stored(&app, ATTACHMENTS)["title"], "Newer");
    // Keep mine holds only against the text it showed.
    agent_edits(&mut app, ATTACHMENTS, "audit", |t| t["title"] = json!("Newest"));
    app.pump_until("the newest", |rt| elements(rt).text("conflict-theirs").is_some_and(|t| t.ends_with("Newest")));
    click(&mut app.rt, "conflict-keep");
    until_stored(&mut app, ATTACHMENTS, "mine", |t| t["title"] == "Attachments vanish after a todo is moved between spaces!");
}

#[test]
fn a_new_todo_takes_the_windows_scope_and_the_tags_in_its_title() {
    let mut app = start(backlog(), on(manager()));
    letter(&mut app, "n");
    assert_eq!(focused(&app.rt).as_deref(), Some(NEW_TITLE));
    letter(&mut app, "Fix the #bug in the tray");
    // Its space ended the tag, which stands as a chip and no longer in the title.
    let new = app.rt.state.todos().new.clone().unwrap();
    assert_eq!((new.title.text.as_str(), &new.tags[..]), ("Fix the in the tray", &["bug".to_owned()][..]));
    assert!(elements(&app.rt).has("tag:bug") && elements(&app.rt).texts_under("new-create").contains(&"Create todo"));
    key(&mut app, Key::Enter, Mods { shift: true, ..CMD });
    app.pump_until("the second one", |rt| rt.state.todos().new.as_ref().is_some_and(|n| !n.typed()));
    app.settle();
    let id = app.rt.state.todos().selected_id().unwrap().to_owned();
    let made = stored(&app, &id);
    assert_eq!((made["title"].as_str(), &made["tags"]), (Some("Fix the in the tray"), &json!(["bug"])));
    assert_eq!(made["repo"], json!(crate::registry::pid("cm")));
    // Typed and not filed, Escape asks once.
    letter(&mut app, "Half");
    escape(&mut app.rt);
    app.settle();
    assert!(has(&app, "new-dropping"));
    escape(&mut app.rt);
    app.settle();
    assert!(app.rt.state.todos().new.is_none());
    // From everything it goes where the last one went.
    app.rt.update(|w, _| w.todos_mut().set_scope(Default::default()));
    letter(&mut app, "n");
    assert_eq!(app.rt.state.todos().new.as_ref().map(|n| n.scope.clone()), Some(manager()));
    click(&mut app.rt, "new-scope");
    app.settle();
    type_text(&mut app.rt, "workbench");
    key(&mut app, Key::Enter, Mods::default());
    assert!(elements(&app.rt).texts_under("new-scope").contains(&"workbench"));
}

/// The store can say it made a todo before a snapshot lists it: the window waits for it rather than losing its place.
#[test]
fn a_saved_answer_ahead_of_its_snapshot_is_reconciled() {
    let mut app = start(backlog(), on(manager()));
    letter(&mut app, "n");
    letter(&mut app, "Filed early");
    let key_ = app.rt.state.key().clone();
    app.rt.state.shared().hold_events_for_test(true);
    press(&mut app.rt, Key::Enter, Mods::default());
    // The one ask out is the add's: numbers count up from the window's last.
    let ask = app.rt.state.shared().ask_todo(&key_, Default::default(), TodoCommand::Rm { id: "000000".into() }) - 1;
    let saved = TodoOutcome::Saved { id: "abcdef".into(), receipt: None, skipped_claim: false };
    app.rt.state.shared().deliver(&key_, WindowEvent::TodoResult { ask, outcome: saved });
    app.rt.frame(0.0);
    assert_eq!(app.rt.state.todos().selected_id(), Some("abcdef"), "selected, though nothing lists it");
    app.rt.state.shared().hold_events_for_test(false);
    app.settle();
    assert_eq!(app.rt.state.todos().selected_id(), Some("abcdef"));
    assert!(!has(&app, "todo-title"));
}

/// The note's field stays open while its note is on its way, so what it holds when that lands may be another one.
#[test]
fn a_saved_note_takes_only_itself_out_of_the_field() {
    for (then, left) in [("Two", "Two"), ("One more", "more"), ("One", "")] {
        let mut app = open(RESIZE);
        let store = hold_store(app.config.path());
        letter(&mut app, "a");
        letter(&mut app, "One");
        key(&mut app, Key::Enter, Mods::default());
        cmd(&mut app.rt, 'a');
        letter(&mut app, then);
        drop(store);
        until_stored(&mut app, RESIZE, "the note", |t| t["notes"].as_array().is_some_and(|n| n.len() == 3));
        assert_eq!(app.rt.state.todos().draft(Field::Note).map(|d| d.edit.text.as_str()), Some(left), "after typing {then:?}");
        assert_eq!(stored(&app, RESIZE)["notes"][2]["text"], "One");
    }
}

/// A tag taken out of the title is part of the keystroke that ended it, so ⌘Z goes on past it instead of bringing it back.
#[test]
fn undo_in_a_new_title_gets_past_a_tag() {
    let mut app = start(backlog(), on(manager()));
    letter(&mut app, "n");
    for c in "Fix tray #bug now".chars() {
        letter(&mut app, &c.to_string());
    }
    let title = |app: &TestApp| app.rt.state.todos().new.as_ref().map(|n| n.title.text.clone()).unwrap();
    assert_eq!(title(&app), "Fix tray now");
    let mut seen = vec![title(&app)];
    while !title(&app).is_empty() && seen.len() < 12 {
        cmd(&mut app.rt, 'z');
        app.settle();
        seen.push(title(&app));
    }
    assert_eq!(title(&app), "", "⌘Z walked {seen:?}");
    assert_eq!(app.rt.state.todos().new.as_ref().map(|n| n.tags.clone()), Some(vec!["bug".to_owned()]), "its chip has its own ×");
    letter(&mut app, "x");
    assert_eq!(title(&app), "x");
}

/// ⌘Return creates one from the details, whose Return is a line of theirs, and the filled button does the same.
#[test]
fn a_new_todo_is_created_from_either_field_or_the_button() {
    for pressed in [false, true] {
        let mut app = start(backlog(), on(manager()));
        letter(&mut app, "n");
        letter(&mut app, "Keep the tray icon crisp #bug #ui ");
        // A chip's × takes its tag back off.
        app.rt.update(|w, _| w.todos_mut().untag_new("ui"));
        click(&mut app.rt, NEW_BODY);
        letter(&mut app, "One");
        key(&mut app, Key::Enter, Mods::default());
        letter(&mut app, "two");
        if pressed {
            click(&mut app.rt, "new-create")
        } else {
            key(&mut app, Key::Enter, CMD)
        }
        app.pump_until("the new todo", |rt| rt.state.todos().selected().is_some_and(|i| i.title == "Keep the tray icon crisp"));
        let id = app.rt.state.todos().selected_id().unwrap().to_owned();
        assert!(app.rt.state.todos().new.is_none(), "one, and the sheet is done");
        assert_eq!((&stored(&app, &id)["body"], &stored(&app, &id)["tags"]), (&json!("One\ntwo"), &json!(["bug"])));
    }
}

/// While a new todo is on its way its dialog shows what was sent, and neither changes nor goes.
#[test]
fn a_new_todo_on_its_way_is_frozen() {
    let mut app = start(backlog(), on(manager()));
    letter(&mut app, "n");
    let image = ClipboardImage::from_rgba(2, 2, &[255; 16]).unwrap();
    app.rt.paste_content(ClipboardContent::default().with_image(image.clone()));
    letter(&mut app, "Sent as it was");
    let store = hold_store(app.config.path());
    key(&mut app, Key::Enter, Mods::default());
    assert!(has(&app, "new-adding") && !has(&app, "new-create"));
    letter(&mut app, " and changed");
    app.rt.paste_content(ClipboardContent::default().with_image(image));
    app.rt.update(|w, _| w.todos_mut().leave_out(0));
    click(&mut app.rt, "new-scope");
    click(&mut app.rt, "new-tags-add");
    escape(&mut app.rt);
    escape(&mut app.rt);
    app.settle();
    let s = app.rt.state.todos();
    let new = s.new.as_ref().expect("the dialog is still up");
    assert_eq!((new.title.text.as_str(), new.files.len(), new.dropping), ("Sent as it was", 1, false));
    assert!(s.picker.is_none() && s.menu.is_none());
    drop(store);
    app.pump_until("the new todo", |rt| rt.state.todos().selected().is_some_and(|i| i.title == "Sent as it was"));
    let id = app.rt.state.todos().selected_id().unwrap().to_owned();
    until_stored(&mut app, &id, "its file", |t| t["attachments"].as_array().is_some_and(|a| a.len() == 1));
    assert!(app.rt.state.todos().new.is_none());
}

/// A tab, a filter or the way back moves the selection or the pane, and the field left behind is saved first.
#[test]
fn a_field_is_saved_before_the_selection_moves() {
    for (width, tab, drills) in [(1040.0, '2', false), (640.0, '1', true)] {
        let mut app = open(RESIZE);
        app.rt.set_viewport((width, 560.0), crate::support::SCALE);
        settle(&mut app.rt);
        letter(&mut app, "e");
        letter(&mut app, " again");
        cmd(&mut app.rt, tab);
        until_stored(&mut app, RESIZE, "the title", |t| t["title"].as_str().is_some_and(|t| t.ends_with(" again")));
        app.pump_until("the answer to the todo left behind", |rt| !rt.state.todos().unsaved());
        let s = app.rt.state.todos();
        assert!(!s.drilled(), "at {width}");
        assert_eq!(s.selected_id() == Some(RESIZE), drills, "only the other tab takes the selection");
    }
}

#[test]
fn files_attach_and_a_picture_opens_over_the_window() {
    let mut app = open(ATTACHMENTS);
    app.pump_until("its pictures", |rt| {
        rt.state.todos().files.images.wait();
        rt.state.todos().files.thumb(&blob("before.png")).is_some_and(|t| t.size.is_some())
    });
    app.settle();
    click(&mut app.rt, "file:before.png");
    app.settle();
    assert!(has(&app, "lightbox-image") && has(&app, "lightbox-fit"));
    letter(&mut app, "1");
    assert!(app.rt.state.todos().files.open_image().is_some(), "1 zooms the picture, not the window");
    let percent = || elements(&app.rt).texts_under("lightbox-zoom-pct").join("");
    assert_eq!(percent(), "100%");
    escape(&mut app.rt);
    app.settle();
    assert!(!has(&app, "lightbox-image") && app.rt.state.todos().selected_id() == Some(ATTACHMENTS));

    // Dropped on the pane, and pasted with no field focused.
    let dir = tempfile::tempdir().unwrap();
    let dropped = dir.path().join("trace.txt");
    std::fs::write(&dropped, "one line").unwrap();
    let at = app.rt.find("todo-facts").unwrap();
    app.rt.drop_files(vec![dropped], Some(at));
    until_stored(&mut app, ATTACHMENTS, "the dropped file", |t| t["attachments"].as_array().is_some_and(|a| a.len() == 4));
    let image = ClipboardImage::from_rgba(2, 2, &[255; 16]).unwrap();
    app.rt.paste_content(ClipboardContent::default().with_image(image));
    app.settle();
    until_stored(&mut app, ATTACHMENTS, "the pasted picture", |t| t["attachments"].as_array().is_some_and(|a| a.len() == 5));
    let names: Vec<_> = stored(&app, ATTACHMENTS)["attachments"].as_array().unwrap().iter().map(|a| a["display_name"].clone()).collect();
    assert_eq!(names[3..], [json!("trace.txt"), json!("Pasted image.png")]);
}

/// Text in a field saves as the window goes; a note not added yet is asked about.
#[test]
fn a_close_saves_a_field_and_asks_about_a_note() {
    let mut app = open(RESIZE);
    letter(&mut app, "e");
    letter(&mut app, " again");
    app.rt.update(|w, tx| assert_eq!(close_request(w, tx), CloseResponse::Defer));
    app.pump_until("the close", |rt| rt.shell_request == Some(rune::Shell::Close));
    assert!(stored(&app, RESIZE)["title"].as_str().unwrap().ends_with(" again"));
    assert!(!has(&app, "exit-prompt"), "nothing needed asking");

    let mut app = open(RESIZE);
    letter(&mut app, "a");
    letter(&mut app, "Half a note");
    app.rt.update(|w, tx| assert_eq!(close_request(w, tx), CloseResponse::Defer));
    app.settle();
    assert_eq!(focused(&app.rt).as_deref(), Some("exit-save"));
    assert!(says(&app, "unsaved-0").starts_with("A note on “Sidebar resize"));
    escape(&mut app.rt);
    app.settle();
    assert!(!has(&app, "exit-prompt") && app.rt.shell_request.is_none());
    app.rt.update(|w, tx| assert_eq!(close_request(w, tx), CloseResponse::Defer));
    app.settle();
    click(&mut app.rt, "exit-save");
    app.pump_until("the close", |rt| rt.shell_request == Some(rune::Shell::Close));
    assert_eq!(stored(&app, RESIZE)["notes"][2]["text"], "Half a note");
}

/// ⌘Q in any window is held by a draft in another, which is asked about there; once settled the quit goes on.
#[test]
fn a_quit_waits_for_another_windows_draft() {
    let mut app = open(RESIZE);
    let (_, mut session) = app.second_window(None);
    let (other, mut second) = app.sibling(WindowSpawn::todos(personal(), None));
    settle(&mut second);
    letter(&mut app, "n");
    letter(&mut app, "Not filed yet");
    type_text(&mut second, "a");
    settle(&mut second);
    type_text(&mut second, "Nor this");
    settle(&mut second);
    session.update(|w, tx| assert_eq!(quit_request(w, tx), QuitResponse::Defer));
    assert_eq!(app.rt.state.shared().focus_asked().as_ref(), Some(app.rt.state.key()), "the oldest window with a draft comes forward");
    app.settle();
    assert!(has(&app, "exit-prompt") && !elements(&second).has("exit-prompt"), "one window asks at a time");
    click(&mut app.rt, "exit-discard");
    app.settle();
    assert!(app.rt.state.todos().new.is_none() && app.rt.shell_request.is_none());
    settle(&mut second);
    assert_eq!(app.rt.state.shared().focus_asked(), Some(other));
    assert!(elements(&second).has("exit-prompt"), "then the next");
    click(&mut second, "exit-discard");
    settle(&mut second);
    assert_eq!(second.shell_request, Some(rune::Shell::Quit));
    second.update(on_close);
    session.update(|w, tx| assert_eq!(quit_request(w, tx), QuitResponse::Quit));
}

#[test]
fn a_blocked_save_keeps_the_window_and_shows_why() {
    let mut app = open(ATTACHMENTS);
    letter(&mut app, "e");
    letter(&mut app, " (mine)");
    agent_edits(&mut app, ATTACHMENTS, "audit", |t| t["title"] = json!("Theirs"));
    app.pump_until("the conflict", |rt| elements(rt).has("todo-conflict"));
    app.rt.update(|w, tx| assert_eq!(close_request(w, tx), CloseResponse::Defer));
    app.settle();
    assert!(says(&app, "unsaved-0").contains("which changed meanwhile"));
    click(&mut app.rt, "exit-save");
    app.settle();
    assert!(has(&app, "exit-prompt") && app.rt.shell_request.is_none(), "a conflict is not saved over");
    click(&mut app.rt, "exit-stay");
    app.settle();
    assert!(has(&app, "todo-conflict"));
    assert_eq!(app.rt.state.todos().menu.as_ref().map(|m| m.kind), None::<MenuKind>);
}

/// The sheet stands on the headers' lower edge at every size, whole.
#[test]
fn the_new_todo_sheet_stands_under_the_headers() {
    let mut app = start(backlog(), on(personal()));
    letter(&mut app, "n");
    for (width, height) in [(1280.0, 800.0), (820.0, 560.0), (640.0, 420.0)] {
        app.rt.set_viewport((width, height), crate::support::SCALE);
        settle(&mut app.rt);
        let header = crate::support::rect(&app.rt, "todos-bar");
        let [x, y, w, h] = crate::support::rect(&app.rt, "new-todo");
        assert!((y - (header[1] + header[3])).abs() <= 1.0, "at {width}×{height} it starts at {y}, under {header:?}");
        assert!((x - (width - x - w)).abs() <= 1.0 && y + h <= height, "centred and whole");
    }
}
