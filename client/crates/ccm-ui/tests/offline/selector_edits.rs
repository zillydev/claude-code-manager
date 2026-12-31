//! What the project selector's keys act on while its rows move, and what becomes of an edit the registry refuses: the text
//! typed for it, and what each refusal says.

use ccm_ui::state::Menu;
use ccm_ui::state::projects::Inline;
use rune::{Key, PhysicalKeyCode};
use serde_json::json;

use crate::projects::{act, has, key, labels, open_picker, pill, row_key, says, unfold};
use crate::registry::{edit_entry, is_archived, newer_session, pid, put_away, registry_seed, start, stored};
use crate::support::{TestApp, click, cmd, elements, escape, key_down, settle, type_text};

/// The label of the highlighted row.
fn lit(app: &TestApp) -> String {
    labels(app)[app.rt.state.session().menu.cursor].clone()
}

fn walk_to(app: &mut TestApp, label: &str) {
    for _ in 0..labels(app).len() {
        if lit(app) == label {
            return;
        }
        key(app, Key::Down);
    }
    panic!("↓ never reached {label:?} in {:#?}", labels(app));
}

#[test]
fn the_highlight_stays_on_its_row_as_sessions_move_the_rows() {
    // A newer session in the repo's third workspace puts that one first, over the highlighted one.
    let mut app = start(registry_seed());
    open_picker(&mut app);
    pill(&mut app, "personal");
    unfold(&mut app, "claude-manager");
    walk_to(&mut app, "Selector Redesign");
    newer_session(&mut app, "todo");
    settle(&mut app.rt);
    assert_eq!(lit(&app), "Selector Redesign");
    cmd(&mut app.rt, 'k');
    assert_eq!(app.rt.state.session().menu.picker.inline.as_ref().map(|(id, _)| id.clone()), Some(pid("selector")), "⌘K opens its actions");

    // One in another repo moves its whole repo down.
    let mut app = start(registry_seed());
    open_picker(&mut app);
    pill(&mut app, "personal");
    unfold(&mut app, "claude-manager");
    walk_to(&mut app, "Selector Redesign");
    newer_session(&mut app, "audit");
    settle(&mut app.rt);
    assert_eq!(lit(&app), "Selector Redesign");
    key(&mut app, Key::Enter);
    assert_eq!(app.rt.state.session().filters.project, Some(ccm_ui::list::ProjectPick::Project(pid("selector"))));

    // A row that is no workspace keeps the highlight too, and below, so does a match in a search.
    let mut app = start(registry_seed());
    open_picker(&mut app);
    walk_to(&mut app, "Other");
    newer_session(&mut app, "audit");
    settle(&mut app.rt);
    assert_eq!(lit(&app), "Other");

    let mut app = start(registry_seed());
    open_picker(&mut app);
    type_text(&mut app.rt, "todo");
    key(&mut app, Key::Down);
    assert_eq!((app.rt.state.session().menu.cursor, lit(&app).as_str()), (1, "workbench · Proj Backlog"));
    newer_session(&mut app, "backlog");
    settle(&mut app.rt);
    assert_eq!((app.rt.state.session().menu.cursor, lit(&app).as_str()), (0, "workbench · Proj Backlog"));
}

#[test]
fn the_highlight_stays_on_its_row_as_others_fold_and_goes_to_the_first_once_it_is_gone() {
    let mut app = start(registry_seed());
    open_picker(&mut app);
    pill(&mut app, "personal");
    unfold(&mut app, "claude-manager");
    let fold = row_key(&app, "claude-manager").replace("menu-item", "project-fold");
    walk_to(&mut app, "Shared Hooks");
    for _ in 0..2 {
        click(&mut app.rt, &fold);
        settle(&mut app.rt);
        assert_eq!(lit(&app), "Shared Hooks");
    }
    app.rt.state.session_mut().menu.cursor = labels(&app).iter().position(|l| l == "Selector Redesign").unwrap();
    click(&mut app.rt, &fold);
    settle(&mut app.rt);
    assert_eq!(lit(&app), "claude-manager", "folded away, it goes to the row it is under");

    walk_to(&mut app, "Rune Virtualizer");
    put_away(&mut app, "rune");
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().menu.cursor, 0, "never on the row that took its place");
}

#[test]
fn an_edit_refused_after_a_press_outside_closed_the_popover_is_said_in_a_notice() {
    for (action, says_what) in [
        ("project-rename", "Selector Redesign was not renamed to “proj-todo”."),
        ("project-aliases", "Selector Redesign did not get the alias “proj-todo”."),
    ] {
        let mut app = start(registry_seed());
        open_picker(&mut app);
        pill(&mut app, "personal");
        unfold(&mut app, "claude-manager");
        act(&mut app, "Selector Redesign");
        click(&mut app.rt, action);
        type_text(&mut app.rt, "proj-todo");
        // Neither frame lets an answer in between the two.
        app.rt.update(|s, _| {
            let s = s.session_mut();
            if s.menu.picker.inline.as_ref().is_some_and(|(_, inline)| matches!(inline, Inline::Rename { .. })) {
                s.save_project_name();
            } else {
                s.add_project_alias();
            }
            s.close_menu();
        });
        app.pump_until("the notice", |rt| elements(rt).has("project-report"));
        let said = elements(&app.rt).texts_under("project-report").join(" ");
        assert_eq!(said, format!("{says_what}\n“proj-todo” already names Proj Backlog"));
    }
}

#[test]
fn a_plain_word_offers_no_new_workspace_in_a_repo_only_its_folder_holds() {
    let mut app = start(registry_seed());
    let offered = |app: &mut TestApp, query: &str| -> Vec<String> {
        click(&mut app.rt, "new-session");
        type_text(&mut app.rt, query);
        settle(&mut app.rt);
        let items = app.rt.state.session().menu_items(Menu::NewSession).into_iter().map(|i| i.label).collect();
        escape(&mut app.rt);
        items
    };
    assert_eq!(offered(&mut app, "repos"), ["Other folder…"], "every repo is in a folder of that name");
    assert_eq!(offered(&mut app, "acme-c")[0], "Workspace in acme-core");
}

#[test]
fn a_held_backspace_clears_the_alias_field_and_stops_there() {
    let mut app = start(registry_seed());
    open_picker(&mut app);
    pill(&mut app, "personal");
    unfold(&mut app, "claude-manager");
    act(&mut app, "Selector Redesign");
    click(&mut app.rt, "project-aliases");
    type_text(&mut app.rt, "ab");
    let backspace = |app: &mut TestApp, repeat| key_down(&mut app.rt, PhysicalKeyCode::Backspace, Key::Backspace, repeat);
    backspace(&mut app, false);
    for _ in 0..4 {
        backspace(&mut app, true);
    }
    app.backend.poll_now();
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().menu.picker.field.text, "");
    assert_eq!(stored(&app, "selector")["aliases"], json!(["picker", "2e41"]), "the repeats took none");
    backspace(&mut app, false);
    app.pump_until("the last chip gone", |rt| !elements(rt).has("alias:2e41"));
    assert_eq!(stored(&app, "selector")["aliases"], json!(["picker"]), "a press of its own does");
}

#[test]
fn a_refused_rename_keeps_its_field_and_what_was_typed() {
    let mut app = start(registry_seed());
    open_picker(&mut app);
    pill(&mut app, "personal");
    unfold(&mut app, "claude-manager");
    act(&mut app, "Selector Redesign");
    click(&mut app.rt, "project-rename");
    type_text(&mut app.rt, "proj-todo");
    key(&mut app, Key::Enter);
    app.pump_until("the refusal", |rt| elements(rt).has("rename-refused"));
    assert_eq!(says(&app, "rename-refused"), "“proj-todo” already names Proj Backlog");
    assert_eq!(app.rt.state.session().menu.picker.field.text, "proj-todo");
    type_text(&mut app.rt, "s");
    assert!(!has(&app, "rename-refused"), "typing on takes it away");
    key(&mut app, Key::Enter);
    app.pump_until("the field closed", |rt| rt.state.session().menu.picker.inline.is_none());
    assert_eq!(stored(&app, "selector")["name"], json!("proj-todos"));

    // With the field gone, the refusal says what was typed.
    act(&mut app, "proj-todos");
    click(&mut app.rt, "project-rename");
    type_text(&mut app.rt, "proj-todo");
    // No frame lets the answer in before the field is left.
    app.rt.update(|s, _| {
        let s = s.session_mut();
        s.save_project_name();
        s.leave_inline();
    });
    app.pump_until("the refusal under the rows", |rt| elements(rt).has("project-report"));
    assert_eq!(says(&app, "project-report"), "proj-todos was not renamed to “proj-todo”.\n“proj-todo” already names Proj Backlog");
}

#[test]
fn a_rename_says_whether_the_old_name_stays_an_alias() {
    let mut app = start(registry_seed());
    edit_entry(&mut app, "rune", |w| w["name"] = json!("selector redesign"));
    open_picker(&mut app);
    pill(&mut app, "personal");
    unfold(&mut app, "claude-manager");
    act(&mut app, "Selector Redesign");
    click(&mut app.rt, "project-rename");
    assert_eq!(says(&app, "project-name-note"), "Drops Selector Redesign, as another workspace goes by it");
    type_text(&mut app.rt, "SELECTOR Redesign");
    assert_eq!(says(&app, "project-name-note"), "Changes only the capitals, so no alias is kept");
    cmd(&mut app.rt, 'a');
    type_text(&mut app.rt, "Project Selector");
    key(&mut app, Key::Enter);
    app.pump_until("the new name", |rt| rt.state.session().picker_rows().iter().any(|r| r.label.name == "Project Selector"));
    assert_eq!(stored(&app, "selector")["aliases"], json!(["picker", "2e41"]));
}

#[test]
fn each_refusal_that_lands_once_the_popover_closed_is_said_until_it_is_dismissed_or_asked_again() {
    let mut app = start(registry_seed());
    crate::registry::mixed_todos(&app, "selector");
    let checkout = crate::registry::open_in(&app, "wb", "audit");
    std::fs::write(checkout.join("draft.txt"), "unsaved").unwrap();
    let notice = |app: &TestApp| elements(&app.rt).texts_under("project-report").join(" ");
    let both = |app: &TestApp| {
        let said = notice(app);
        said.contains("CLAIMED FROM ELSEWHERE")
            && said.contains("IN THIS WORKSPACE")
            && said.contains("Selector Redesign was not archived.")
            && said.contains("Proj KB Audit was not archived.")
    };
    app.rt.update(|s, _| {
        let s = s.session_mut();
        s.archive_project(&pid("selector"), false);
        s.archive_project(&pid("audit"), false);
    });
    app.pump_until("both answers", |rt| rt.state.session().data().answers.len() == 2);
    settle(&mut app.rt);
    assert!(both(&app), "{}", notice(&app));

    open_picker(&mut app);
    pill(&mut app, "personal");
    act(&mut app, "Rune Virtualizer");
    click(&mut app.rt, "project-rename");
    type_text(&mut app.rt, "Recycler");
    key(&mut app, Key::Enter);
    app.pump_until("the new name", |rt| rt.state.session().picker_rows().iter().any(|r| r.label.name == "Recycler"));
    escape(&mut app.rt);
    settle(&mut app.rt);
    assert!(both(&app), "another workspace's edit leaves them: {}", notice(&app));

    app.rt.update(|s, _| s.session_mut().archive_project(&pid("selector"), true));
    app.pump_until("the forced archive", |rt| rt.state.session().data().answers.len() == 4);
    settle(&mut app.rt);
    assert!(is_archived(&app, "selector"));
    assert!(!notice(&app).contains("Selector Redesign") && notice(&app).contains("Proj KB Audit"), "{}", notice(&app));
    click(&mut app.rt, "project-report-dismiss");
    settle(&mut app.rt);
    assert!(!has(&app, "project-report"));
}

#[test]
fn an_archive_names_a_workspace_nothing_else_goes_by() {
    let mut app = start(registry_seed());
    open_picker(&mut app);
    type_text(&mut app.rt, "new workspace");
    settle(&mut app.rt);
    assert_eq!(labels(&app), ["Personal · New workspace", "Acme · New workspace"]);
    let row = row_key(&app, "Personal · New workspace");
    let shown = elements(&app.rt).texts_under(&row).join(" ");
    assert!(shown.contains("Personal · New workspace"), "{shown}");
    act(&mut app, "Personal · New workspace");
    click(&mut app.rt, "project-archive");
    app.pump_until("the undo", |rt| elements(rt).has("archive-undo"));
    assert_eq!(says(&app, "archived-says"), "Archived Personal · New workspace");
}
