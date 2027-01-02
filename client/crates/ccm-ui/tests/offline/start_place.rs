//! The place a start screen's title names, changed in the page by the sidebar's own work selector: that the two are one, and
//! what goes along to the place picked or stays where it was.

use std::collections::BTreeSet;

use ccm_domain::Provider;
use ccm_domain::backend::composer::{ComposerCommand, Pick as ModelPick, folder_key, start_key};
use ccm_ui::WindowShell;
use ccm_ui::list::ProjectPick;
use ccm_ui::list::registry::{PickerRow, RowKind};
use ccm_ui::state::{Menu, MenuItem, Pick};
use rune::{Key, Mods, Runtime};

use crate::header_zed::opened;
use crate::projects::{act, has, key, leave, made, new_under, playing, project, says, send_first, went};
use crate::registry::{UNCLONED, folder, hold_repo, publish, registry_seed, start};
use crate::remote::{fleet, past_grace};
use crate::support::{TestApp, click, cmd_shift, elements, escape, press, rect, settle, type_text};

fn open_places(app: &mut TestApp) -> Vec<PickerRow> {
    click(&mut app.rt, "start-place");
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().open_menu_kind(), Some(Menu::Place));
    app.rt.state.session().picker_rows()
}

/// Finds `name` in the title's selector by typing it, and picks it.
fn pick(app: &mut TestApp, name: &str) {
    open_places(app);
    type_text(&mut app.rt, name);
    let rows = app.rt.state.session().picker_rows();
    assert_eq!(rows.first().map(|r| r.label.name.as_str()), Some(name), "{rows:?}");
    key(app, Key::Enter);
}

/// Browses `space` in the title's selector and picks all of it, its first row.
fn pick_space(app: &mut TestApp, space: &str) {
    open_places(app);
    click(&mut app.rt, &format!("space-{space}"));
    settle(&mut app.rt);
    key(app, Key::Enter);
}

fn checked(rows: &[PickerRow]) -> Vec<&str> {
    rows.iter().filter(|r| r.checked).map(|r| r.label.name.as_str()).collect()
}

fn attach(app: &mut TestApp) {
    let png = rune::ClipboardImage::from_rgba(1, 1, &[255, 0, 0, 255]).unwrap().png().to_vec();
    app.rt.update(move |s, _| s.session_mut().attach(Some("shot.png".into()), &png));
}

fn draft(rt: &Runtime<WindowShell>) -> &str {
    &rt.state.session().chat.draft.text
}

/// The box's text and how many images it holds.
fn held(app: &TestApp) -> (&str, usize) {
    (draft(&app.rt), app.rt.state.session().chat.attachments.len())
}

/// The folder the shown start screen's session starts in.
fn there(app: &TestApp) -> String {
    app.rt.state.session().fresh_session().unwrap().to_owned()
}

fn stored(app: &TestApp, key: &str) -> String {
    app.rt.state.shared().composer_doc().draft(key).to_owned()
}

fn opens_in(app: &mut TestApp, name: &str) {
    let there = folder(&app.root, name).display().to_string();
    app.pump_until("its start screen", move |rt| rt.state.session().fresh_session() == Some(there.as_str()));
    settle(&mut app.rt);
}

#[test]
fn the_title_opens_the_sidebars_selector_with_its_rows_pills_folds_and_actions() {
    let mut app = start(registry_seed());
    new_under(&mut app, project("cm"));
    let texts = |app: &TestApp| elements(&app.rt).texts_under("menu").into_iter().map(str::to_owned).collect::<Vec<_>>();
    let look = |app: &TestApp| (rect(&app.rt, "menu"), texts(app));
    click(&mut app.rt, "filter-project");
    settle(&mut app.rt);
    let (sidebar, (at, says)) = (app.rt.state.session().picker_rows(), look(&app));
    escape(&mut app.rt);
    click(&mut app.rt, "composer");
    let rows = open_places(&mut app);
    let (here, shown) = look(&app);
    assert_eq!(rows, sidebar, "one selector, on one pick");
    assert_eq!((here[2], shown), (at[2], says));
    let (button, filter) = (rect(&app.rt, "start-place"), rect(&app.rt, "filter-project"));
    assert!((button[3] - filter[3]).abs() < 0.6 && (button[0] - here[0]).abs() < 1.0, "{button:?} {filter:?} {here:?}");
    assert_eq!(checked(&rows), ["claude-manager"]);

    key(&mut app, Key::Tab);
    key(&mut app, Key::Tab);
    assert_eq!(app.rt.state.session().menu.picker.space.as_deref(), Some("acme"), "⇥ walks the pills");
    cmd_shift(&mut app.rt, 'a');
    assert!(app.rt.state.session().menu.picker.archived);
    escape(&mut app.rt);
    settle(&mut app.rt);
    assert!(!has(&app, "menu") && says_place(&app) == "claude-manager");
    type_text(&mut app.rt, "still typing");
    assert_eq!(draft(&app.rt), "still typing", "the box keeps the keys");
}

#[test]
fn the_title_lists_everything_whatever_the_sidebar_shows_but_no_row_for_every_space() {
    let mut app = start(registry_seed());
    new_under(&mut app, project("cm"));
    pick(&mut app, "workbench");
    assert_eq!(app.rt.state.session().filters.project, Some(project("cm")));
    open_places(&mut app);
    click(&mut app.rt, "space-all");
    settle(&mut app.rt);
    app.rt.update(|s, tx| s.session_mut().pick_space(None, tx));
    let rows = app.rt.state.session().picker_rows();
    assert_eq!(checked(&rows), ["workbench"], "the check is on where the session goes, not on the filter");
    assert!(rows.iter().all(|r| r.kind != RowKind::All) && rows.iter().any(|r| r.label.name == "acme-core"));
    let other = rows.iter().find(|r| r.kind == RowKind::Other).cloned().unwrap();
    app.rt.update(move |s, tx| s.session_mut().pick_row(&other, tx));
    let rows = app.rt.state.session().picker_rows();
    let folder = rows.iter().find(|r| r.kind == RowKind::Folder).cloned().expect("Other is several folders, so it opens");
    app.rt.update(move |s, tx| s.session_mut().pick_row(&folder, tx));
    app.pump_until("the folder's start screen", |rt| rt.state.session().fresh_session().is_some());
}

#[test]
fn work_is_renamed_from_the_title_as_from_the_sidebar() {
    let mut app = start(registry_seed());
    new_under(&mut app, project("uuid"));
    opens_in(&mut app, "uuid");
    open_places(&mut app);
    app.rt.update(|s, _| s.session_mut().take_project_edit(&crate::registry::pid("uuid"), ccm_ui::state::projects::ProjectEdit::Rename));
    settle(&mut app.rt);
    assert!(has(&app, "project-name"));
    type_text(&mut app.rt, "Registry ids");
    key(&mut app, Key::Enter);
    app.pump_until("the new name in the title", |rt| elements(rt).text("start-project").is_some_and(|name| name == "Registry ids"));
    assert_eq!(app.rt.state.session().open_menu_kind(), Some(Menu::Place), "the selector stays open");
}

fn says_place(app: &TestApp) -> String {
    says(app, "start-project")
}

#[test]
fn a_repo_opens_in_zed_from_the_title_and_the_start_stays_where_it_was() {
    let mut app = start(registry_seed());
    new_under(&mut app, project("cm"));
    open_places(&mut app);
    act(&mut app, "workbench");
    click(&mut app.rt, "project-zed");
    let there = folder(&app.root, "wb");
    opened(&mut app, &there, 1);
    settle(&mut app.rt);
    assert!(app.rt.state.session().open_menu_kind().is_none() && !has(&app, "menu"));
    assert_eq!(says_place(&app), "claude-manager");
}

#[test]
fn another_repo_takes_the_prompt_its_image_and_its_model_along_and_leaves_the_filter() {
    let mut app = start(playing(registry_seed()));
    publish(&app, UNCLONED);
    new_under(&mut app, project("cm"));
    app.rt.update(|s, _| s.session_mut().show_start_tab(Provider::Claude));
    let chosen = ModelPick { model: Some("opus".into()), ..ModelPick::default() };
    let (from, to) = (tab(&app), chosen.clone());
    app.rt.update(move |s, _| s.shared().compose_for_test(ComposerCommand::SetPick { key: from, pick: Some(to) }));
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Fix the");
    attach(&mut app);
    let left = tab(&app);

    pick(&mut app, "switchboard");
    assert_eq!(says(&app, "start-project"), "switchboard");
    assert_eq!(held(&app), ("Fix the", 1));
    assert_eq!(app.rt.state.session().filters.project, Some(project("cm")), "the list stays as it was filtered");
    let doc = app.rt.state.shared().composer_doc();
    assert_eq!((doc.picks.get(&left), doc.picks.get(&tab(&app))), (None, Some(&chosen)));
    assert!(!doc.drafts.iter().any(|(key, d)| key.contains(&crate::registry::pid("cm")) && !d.text.is_empty()), "it moved");

    type_text(&mut app.rt, " build");
    key(&mut app, Key::Enter);
    app.pump_until("the prompt", |rt| went(rt, "Fix the build"));
    let [workspace] = made(&app).try_into().unwrap();
    assert!(workspace.join("worktrees/switchboard").is_dir() || workspace.join("switchboard").is_dir(), "{workspace:?}");
}

#[test]
fn an_image_alone_moves_with_the_start_screen_and_its_file_stays() {
    let mut app = start(playing(registry_seed()));
    new_under(&mut app, project("cm"));
    attach(&mut app);
    pick(&mut app, "switchboard");
    assert_eq!(held(&app), ("", 1));
    let doc = app.rt.state.shared().composer_doc();
    let keys: Vec<&String> = doc.drafts.iter().filter(|(_, d)| !d.attachments.is_empty()).map(|(key, _)| key).collect();
    assert!(matches!(keys.as_slice(), [key] if !key.contains(&crate::registry::pid("cm"))), "one draft holds it: {keys:?}");
    pick(&mut app, "UUID Projects");
    opens_in(&mut app, "uuid");
    assert_eq!(held(&app), ("", 1), "into a folder's session");
    leave(&mut app);
    let there = folder_key(&folder(&app.root, "uuid").display().to_string());
    let parked = app.rt.state.shared().composer_doc().draft_attachments(&there).to_vec();
    let [image] = parked.as_slice() else { panic!("parked in its folder once: {parked:?}") };
    let file = app.config.stash_attachments_dir().join(&image.blob);
    assert!(ccm_core::timing::poll_until(crate::test_app::NEVER, || file.is_file()), "no move dropped its file");
}

/// The key the shown lazy screen's model pick is stored under.
fn tab(app: &TestApp) -> String {
    let lazy = app.rt.state.session().chat.lazy.as_ref().unwrap();
    ccm_domain::backend::composer::tab_key(&lazy.target.key(), app.rt.state.session().start_tab().unwrap())
}

#[test]
fn a_workspace_that_exists_opens_with_the_prompt_and_its_own_unsent_one_waits() {
    let mut app = start(playing(registry_seed()));
    let there = folder_key(&folder(&app.root, "uuid").display().to_string());
    let parked = there.clone();
    app.rt.update(move |s, _| {
        s.shared().compose_for_test(ComposerCommand::SetDraft { key: parked, text: "Waits here".into(), attachments: Vec::new() })
    });
    new_under(&mut app, project("cm"));
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Look again");
    attach(&mut app);
    pick(&mut app, "UUID Projects");
    opens_in(&mut app, "uuid");
    assert_eq!((held(&app), stored(&app, &there).as_str()), (("Look again", 1), "Waits here"));
    assert_eq!(checked(&open_places(&mut app)), ["UUID Projects"]);
    escape(&mut app.rt);

    pick(&mut app, "workbench");
    assert_eq!((says(&app, "start-lead").as_str(), says(&app, "start-project").as_str()), ("New workspace in", "workbench"));
    assert_eq!((held(&app), stored(&app, &there).as_str()), (("Look again", 1), "Waits here"), "back out again");

    pick(&mut app, "UUID Projects");
    opens_in(&mut app, "uuid");
    key(&mut app, Key::Enter);
    app.pump_until("the prompt", |rt| went(rt, "Look again"));
    assert!(made(&app).is_empty(), "nothing was made on the way");
}

#[test]
fn a_prompt_waiting_at_the_picked_repo_is_neither_overwritten_nor_joined() {
    let mut app = start(registry_seed());
    new_under(&mut app, project("wb"));
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Workbench work");
    leave(&mut app);
    new_under(&mut app, project("cm"));
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Mine");
    pick(&mut app, "workbench");
    assert_eq!(draft(&app.rt), "Mine");
    leave(&mut app);
    let mut waiting = Vec::new();
    for _ in 0..2 {
        new_under(&mut app, project("wb"));
        waiting.push(draft(&app.rt).to_owned());
    }
    waiting.sort();
    assert_eq!(waiting, ["Mine", "Workbench work"]);

    leave(&mut app);
    new_under(&mut app, project("cm"));
    assert_eq!(draft(&app.rt), "");
    pick(&mut app, "workbench");
    assert_ne!(draft(&app.rt), "", "an empty box shows what waits there");
}

#[test]
fn a_space_picked_again_keeps_its_start_screen_and_the_prompt() {
    let mut app = start(registry_seed());
    new_under(&mut app, project("cm"));
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "No repo yet");
    pick_space(&mut app, "personal");
    assert_eq!((says(&app, "start-lead").as_str(), says_place(&app).as_str()), ("New workspace in", "Personal"));
    assert_eq!(checked(&open_places(&mut app)), ["All of Personal"]);
    key(&mut app, Key::Enter);
    assert_eq!((says(&app, "start-lead").as_str(), draft(&app.rt)), ("New workspace in", "No repo yet"));
}

#[test]
fn a_prompt_sent_while_the_picked_place_opens_waits_and_the_last_pick_wins() {
    let mut app = start(playing(registry_seed()));
    new_under(&mut app, project("cm"));
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Where to");
    app.rt.update(move |s, tx| {
        let s = s.session_mut();
        s.pick(Menu::Place, Pick::Project(Some(project("uuid"))), tx);
        assert!(s.submit(false).is_none());
        assert!(s.chat.line.as_ref().is_some_and(|l| l.text.contains("still opening")));
        assert!(s.lazy_step().is_none(), "it never goes to the place picked away from");
        s.pick(Menu::Place, Pick::Project(Some(ProjectPick::Space("acme".into()))), tx);
    });
    for _ in 0..20 {
        settle(&mut app.rt);
    }
    assert_eq!((says(&app, "start-project").as_str(), draft(&app.rt)), ("Acme", "Where to"));
    assert!(app.rt.state.session().active_id().is_none());
}

#[test]
fn a_send_under_way_or_an_archived_place_moves_nothing() {
    let mut app = start(playing(registry_seed()));
    new_under(&mut app, project("cm"));
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Stay");
    for away in ["claims", "tauri"] {
        app.rt.update(move |s, tx| s.session_mut().pick(Menu::Place, Pick::Project(Some(project(away))), tx));
        settle(&mut app.rt);
        assert!(has(&app, "start-refused"));
        assert_eq!((says(&app, "start-project").as_str(), draft(&app.rt)), ("claude-manager", "Stay"));
        app.rt.update(|s, _| s.session_mut().dismiss_refused_start());
    }

    // Its main copy is no checkout, so the send fails as soon as the lock drops.
    let held = hold_repo(&app, "cm");
    send_first(&mut app, "");
    settle(&mut app.rt);
    assert!(has(&app, "lazy-waiting") && !has(&app, "start-place"));
    assert_eq!(says(&app, "start-project"), "claude-manager", "the title still says where");
    drop(held);
    app.pump_until("the failure", |rt| elements(rt).has("lazy-failed"));
    pick(&mut app, "workbench");
    assert_eq!((draft(&app.rt), has(&app, "lazy-failed")), ("Stay", false), "a prompt that failed can go elsewhere");
}

#[test]
fn without_a_registry_the_title_lists_the_sidebars_folders_and_a_remote_one_takes_the_prompt() {
    let mut app = fleet().start();
    past_grace(&mut app);
    let here = app.root.join("work").join("claude-manager").display().to_string();
    app.rt.update(move |s, _| s.session_mut().new_session(&here));
    app.pump_until("a start screen", |rt| elements(rt).has("start-place"));
    app.rt.update(|s, _| s.session_mut().show_start_tab(Provider::OpenCode));
    let chosen = ModelPick { model: Some("anthropic/claude-opus-5-5".into()), ..ModelPick::default() };
    let key = start_key(&there(&app), Provider::OpenCode);
    app.rt.update(move |s, _| s.shared().compose_for_test(ComposerCommand::SetPick { key, pick: Some(chosen) }));
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Over there");
    click(&mut app.rt, "start-place");
    settle(&mut app.rt);
    let items = app.rt.state.session().menu_items(Menu::Place);
    let labels = |items: &[MenuItem]| -> BTreeSet<String> { items.iter().map(|i| i.label.clone()).collect() };
    let mut sidebar = labels(&app.rt.state.session().menu_items(Menu::Project));
    assert!(sidebar.remove("All folders"));
    assert_eq!(labels(&items), sidebar);
    assert_eq!(items.iter().filter(|i| i.checked).map(|i| i.label.as_str()).collect::<Vec<_>>(), ["claude-manager"]);
    type_text(&mut app.rt, "beeper");
    press(&mut app.rt, Key::Enter, Mods::default());
    app.pump_until("the remote start screen", |rt| elements(rt).has("start-machine"));
    assert_eq!(draft(&app.rt), "Over there");
    assert_eq!(app.rt.state.session().start_tab(), Some(Provider::Claude), "its ccm predates OpenCode");
    let key = start_key(&there(&app), Provider::Claude);
    assert_eq!(app.rt.state.shared().composer_doc().picks.get(&key), None, "and Claude runs no model of OpenCode's");
}
