//! The place a start screen's title names, changed in the page: what its menu offers whatever the sidebar is filtered by,
//! and what goes along to the place picked or stays where it was.

use ccm_domain::Provider;
use ccm_domain::backend::composer::{ComposerCommand, Pick as ModelPick, folder_key};
use ccm_ui::State;
use ccm_ui::state::{Menu, MenuItem, Pick};
use rune::{Key, Mods, Runtime};

use crate::projects::{has, in_personal, key, leave, made, new_under, playing, project, says, send_first, went};
use crate::registry::{UNCLONED, folder, hold_repo, publish, registry_seed, start};
use crate::remote::{fleet, past_grace};
use crate::support::{TestApp, click, elements, escape, press, rect, settle, type_text};

fn open_places(app: &mut TestApp) -> Vec<MenuItem> {
    click(&mut app.rt, "start-place");
    settle(&mut app.rt);
    assert_eq!(app.rt.state.open_menu_kind(), Some(Menu::Place));
    app.rt.state.menu_items(Menu::Place)
}

/// Finds `name` in the title's menu by typing it, and picks it.
fn pick(app: &mut TestApp, name: &str) {
    open_places(app);
    type_text(&mut app.rt, name);
    let items = app.rt.state.menu_items(Menu::Place);
    assert_eq!(items.first().map(|i| i.label.as_str()), Some(name), "{items:?}");
    key(app, Key::Enter);
}

fn attach(app: &mut TestApp) {
    let png = rune::ClipboardImage::from_rgba(1, 1, &[255, 0, 0, 255]).unwrap().png().to_vec();
    app.rt.update(move |s, _| s.attach(Some("shot.png".into()), &png));
}

fn draft(rt: &Runtime<State>) -> &str {
    &rt.state.chat.draft.text
}

/// The box's text and how many images it holds.
fn held(app: &TestApp) -> (&str, usize) {
    (draft(&app.rt), app.rt.state.chat.attachments.len())
}

fn stored(app: &TestApp, key: &str) -> String {
    app.rt.state.shared().composer_doc().draft(key).to_owned()
}

fn under(items: &[MenuItem], section: &str) -> Vec<(String, bool)> {
    items.iter().filter(|i| i.section.as_deref() == Some(section)).map(|i| (i.label.clone(), i.checked)).collect()
}

fn opens_in(app: &mut TestApp, name: &str) {
    let there = folder(&app.root, name).display().to_string();
    app.pump_until("its start screen", move |rt| rt.state.fresh_session() == Some(there.as_str()));
    settle(&mut app.rt);
}

#[test]
fn the_title_offers_every_repo_workspace_and_space_whatever_the_list_is_filtered_by() {
    let mut app = start(registry_seed());
    new_under(&mut app, project("wb"));
    let items = open_places(&mut app);
    let repos = under(&items, "Repos · a new workspace");
    let want = [("workbench", true), ("claude-manager", false), ("acme-core", false), ("acme-harness", false), ("switchboard", false)];
    assert_eq!(repos, want.map(|(name, on)| (name.to_owned(), on)), "the one it is on, then the newest used");
    assert_eq!(under(&items, "Recent workspaces")[..2], [("UUID Projects".into(), false), ("API-534".into(), false)]);
    let fresh = under(&items, "No repo");
    assert_eq!(
        fresh.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>(),
        ["Feature in Acme", "Case in Acme", "Feature in Personal", "Spike in Personal"]
    );
    assert_eq!(items.last().map(|i| &i.pick), Some(&Pick::OtherFolder));
    assert!(items.iter().all(|i| i.label != "kb" && i.label != "legacy-tauri"), "no knowledge base or archived repo");
    let (button, menu) = (rect(&app.rt, "start-place"), rect(&app.rt, "menu"));
    assert!((button[0] - menu[0]).abs() < 1.0 && menu[1] >= button[1] + button[3], "it hangs from the title: {button:?} {menu:?}");

    escape(&mut app.rt);
    settle(&mut app.rt);
    assert!(!has(&app, "menu") && says(&app, "start-project") == "workbench");
    type_text(&mut app.rt, "still typing");
    assert_eq!(draft(&app.rt), "still typing", "the box keeps the keys");
}

#[test]
fn another_repo_takes_the_prompt_its_image_and_its_model_along_and_leaves_the_filter() {
    let mut app = start(playing(registry_seed()));
    publish(&app, UNCLONED);
    new_under(&mut app, project("cm"));
    app.rt.update(|s, _| s.show_start_tab(Provider::Claude));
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
    assert_eq!(app.rt.state.filters.project, Some(project("cm")), "the list stays as it was filtered");
    let doc = app.rt.state.shared().composer_doc();
    assert_eq!((doc.picks.get(&left), doc.picks.get(&tab(&app))), (None, Some(&chosen)));
    assert!(!doc.drafts.iter().any(|(key, d)| key.contains(&crate::registry::pid("cm")) && !d.text.is_empty()), "it moved");

    type_text(&mut app.rt, " build");
    key(&mut app, Key::Enter);
    app.pump_until("the prompt", |rt| went(rt, "Fix the build"));
    let [workspace] = made(&app).try_into().unwrap();
    assert!(workspace.join("worktrees/switchboard").is_dir() || workspace.join("switchboard").is_dir(), "{workspace:?}");
}

/// The key the shown lazy screen's model pick is stored under.
fn tab(app: &TestApp) -> String {
    let lazy = app.rt.state.chat.lazy.as_ref().unwrap();
    ccm_domain::backend::composer::tab_key(&lazy.target.key(), app.rt.state.start_tab().unwrap())
}

#[test]
fn a_workspace_that_exists_opens_with_the_prompt_and_its_own_unsent_one_waits() {
    let mut app = start(playing(registry_seed()));
    let there = folder_key(&folder(&app.root, "uuid").display().to_string());
    let parked = there.clone();
    app.rt.update(move |s, _| s.shared().compose_for_test(ComposerCommand::SetDraft { key: parked, text: "Waits here".into() }));
    new_under(&mut app, project("cm"));
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Look again");
    attach(&mut app);
    pick(&mut app, "UUID Projects");
    opens_in(&mut app, "uuid");
    assert_eq!((held(&app), stored(&app, &there).as_str()), (("Look again", 1), "Waits here"));
    assert!(under(&open_places(&mut app), "Recent workspaces").contains(&("UUID Projects".into(), true)));
    escape(&mut app.rt);

    pick(&mut app, "workbench");
    assert_eq!((says(&app, "start-lead").as_str(), says(&app, "start-project").as_str()), ("New feature in ", "workbench"));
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
fn another_type_in_the_same_space_keeps_the_screen() {
    let mut app = start(registry_seed());
    new_under(&mut app, in_personal());
    let key_was = app.rt.state.chat.lazy.as_ref().unwrap().target.key();
    pick(&mut app, "Feature in Personal");
    assert_eq!(says(&app, "start-lead"), "New feature in ");
    assert_eq!(app.rt.state.chat.lazy.as_ref().unwrap().target.key(), key_was);
    assert!(under(&open_places(&mut app), "No repo").contains(&("Feature in Personal".into(), true)));
}

#[test]
fn a_prompt_sent_while_the_picked_place_opens_waits_and_the_last_pick_wins() {
    let mut app = start(playing(registry_seed()));
    new_under(&mut app, project("cm"));
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Where to");
    let path = folder(&app.root, "uuid").display().to_string();
    app.rt.update(move |s, tx| {
        s.pick(Menu::Place, Pick::Folder(ccm_ui::list::projects::Folder::local(path)), tx);
        assert!(s.submit(false).is_none());
        assert!(s.chat.line.as_ref().is_some_and(|l| l.text.contains("still opening")));
        assert!(s.lazy_step().is_none(), "it never goes to the place picked away from");
        let harness = ccm_ui::state::chat::lazy::LazyTarget::space("acme").of_kind("case");
        s.pick(Menu::Place, Pick::Lazy(harness), tx);
    });
    for _ in 0..20 {
        settle(&mut app.rt);
    }
    assert_eq!((says(&app, "start-project").as_str(), draft(&app.rt)), ("Acme", "Where to"));
    assert!(app.rt.state.active_id().is_none());
}

#[test]
fn a_send_under_way_or_an_archived_place_moves_nothing() {
    let mut app = start(playing(registry_seed()));
    new_under(&mut app, project("cm"));
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Stay");
    let away = folder(&app.root, "claims").display().to_string();
    app.rt.update(move |s, tx| s.pick(Menu::Place, Pick::Folder(ccm_ui::list::projects::Folder::local(away)), tx));
    settle(&mut app.rt);
    assert!(has(&app, "start-refused"));
    assert_eq!((says(&app, "start-project").as_str(), draft(&app.rt)), ("claude-manager", "Stay"));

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
fn a_remote_folder_is_browsed_from_the_title_and_takes_the_prompt() {
    let mut app = fleet().start();
    past_grace(&mut app);
    let here = app.root.join("work").join("claude-manager").display().to_string();
    app.rt.update(move |s, _| s.new_session(&here));
    app.pump_until("a start screen", |rt| elements(rt).has("start-place"));
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Over there");
    let items = open_places(&mut app);
    assert!(items.iter().any(|i| i.checked), "the folder it is in: {items:?}");
    let at = items.iter().position(|i| i.label == "Browse omarchy…").unwrap();
    app.rt.update(move |s, _| s.menu.cursor = at);
    press(&mut app.rt, Key::Enter, Mods::default());
    let browse = Menu::Browse { here: true };
    app.pump_until("omarchy's home listed", |rt| rt.state.menu_items(browse).len() > 2);
    let (button, menu) = (rect(&app.rt, "start-place"), rect(&app.rt, "menu"));
    assert!((button[0] - menu[0]).abs() < 1.0, "{button:?} {menu:?}");
    press(&mut app.rt, Key::Escape, Mods::default());
    assert_eq!(app.rt.state.open_menu_kind(), Some(Menu::Place), "Escape goes back to the title's menu");
    app.rt.update(move |s, tx| {
        let there = items[at].pick.clone();
        s.pick(Menu::Place, there, tx);
    });
    app.pump_until("listed again", |rt| rt.state.menu_items(browse).len() > 2);
    press(&mut app.rt, Key::Enter, Mods::default());
    app.pump_until("the remote start screen", |rt| elements(rt).has("start-machine"));
    assert_eq!(draft(&app.rt), "Over there");
}
