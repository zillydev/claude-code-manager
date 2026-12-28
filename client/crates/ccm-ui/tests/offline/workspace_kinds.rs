//! What a workspace's type does in the app: "+ New" of each, the chip that switches it before the first send, Change type
//! from a row's ⋯ or the CLI, and the archive its type refuses.

use ccm_ui::list::ProjectPick;
use ccm_ui::state::Menu;
use rune::{Key, Mods};
use serde_json::json;

use crate::projects::{act, has, key, labels, made, new_under, open_picker, pill, playing, project, row_key, rows, says, unfold, went};
use crate::registry::{
    commit, edit_entry, folder, hold_repo, is_archived, open_todos, pid, put_away, registry_seed, start, stored, three_kinds_seed,
};
use crate::support::{TestApp, click, elements, escape, focused, press, reveal, settle, type_text};

/// Acme's `space.toml`, as `three_kinds_seed` registers its types.
const ACME: &str = "clone = 'local/{name}'\ngithub_account = 'test'\n[kinds.feature]\ntitle = 'Features'\nby_repo = true\n\
[kinds.case]\ntitle = 'Cases'\ndefault = true\n[kinds.bug-hunt]\ntitle = 'Bug hunts'\n";

fn acme() -> ProjectPick {
    ProjectPick::Space("acme".into())
}

fn chip(app: &TestApp) -> String {
    elements(&app.rt).label("start-kind").unwrap().to_owned()
}

/// Picks `kind` from the chip's menu.
fn switch(app: &mut TestApp, kind: &str) {
    click(&mut app.rt, "start-kind");
    settle(&mut app.rt);
    let at = app.rt.state.menu_items(Menu::Kind).iter().position(|i| i.label == kind).unwrap();
    click(&mut app.rt, &ccm_ui::state::menus::item_key(at));
    settle(&mut app.rt);
}

/// The section the row labelled `label` is in.
fn section(app: &TestApp, label: &str) -> Option<String> {
    rows(app).into_iter().find(|r| r.label.name == label).unwrap_or_else(|| panic!("no {label} in {:#?}", labels(app))).section
}

/// The label of the highlighted row.
fn lit(app: &TestApp) -> String {
    labels(app)[app.rt.state.menu.cursor].clone()
}

#[test]
fn each_row_of_new_makes_its_type_where_it_says() {
    for (row, space, kind) in [
        ("Feature in Acme", "Acme", "feature"),
        ("Case in Acme", "Acme", "case"),
        ("Feature in Personal", "Personal", "feature"),
        ("Spike in Personal", "Personal", "spike"),
    ] {
        let mut app = start(playing(registry_seed()));
        click(&mut app.rt, "new-session");
        let at = app.rt.state.menu_items(Menu::NewSession).iter().position(|i| i.label == row).unwrap();
        click(&mut app.rt, &ccm_ui::state::menus::item_key(at));
        settle(&mut app.rt);
        assert_eq!((says(&app, "start-lead"), says(&app, "start-project")), (format!("New {kind} in "), space.to_owned()));
        crate::projects::send_first(&mut app, "Begin");
        app.pump_until("the prompt", |rt| went(rt, "Begin"));
        let known: Vec<_> = crate::registry::all_stored(&app)["workspaces"].as_object().unwrap().values().cloned().collect();
        let new = known
            .iter()
            .find(|w| w["name"] == json!("") && w["repos"] == json!([]) && !w["path"].as_str().unwrap().contains("019b3f2a-7c41"));
        let new = new.unwrap_or_else(|| panic!("{row}: {known:#?}"));
        assert_eq!((&new["kind"], &new["space"]), (&json!(kind), &json!(space.to_lowercase())), "{row}");
        let guide = std::fs::read_to_string(std::path::Path::new(new["path"].as_str().unwrap()).join("AGENTS.md")).unwrap();
        assert!(guide.starts_with(&format!("# {kind}")), "from its type's template: {guide}");
    }
}

#[test]
fn the_chip_switches_between_two_types_through_its_menu_and_keeps_the_draft() {
    let mut app = start(playing(registry_seed()));
    new_under(&mut app, ProjectPick::Space("personal".into()));
    assert_eq!((chip(&app).as_str(), says(&app, "start-lead").as_str()), ("Type: spike. Change type", "New spike in "));
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Keep me");
    switch(&mut app, "Feature");
    assert_eq!((chip(&app).as_str(), says(&app, "start-lead").as_str()), ("Type: feature. Change type", "New feature in "));
    assert_eq!((app.rt.state.chat.draft.text.as_str(), app.rt.state.open_menu_kind()), ("Keep me", None));
    type_text(&mut app.rt, " too");
    assert_eq!(app.rt.state.chat.draft.text, "Keep me too", "the box never lost the keys");

    // Left and come back to, the draft is still a feature's.
    app.rt.update(|s, _| s.set_project(None));
    settle(&mut app.rt);
    let row = app.row("session-6");
    reveal(&mut app.rt, &row);
    click(&mut app.rt, &row);
    new_under(&mut app, ProjectPick::Space("personal".into()));
    assert_eq!((says(&app, "start-lead").as_str(), app.rt.state.chat.draft.text.as_str()), ("New feature in ", "Keep me too"));

    let held = hold_repo(&app, "wb");
    click(&mut app.rt, "composer");
    key(&mut app, Key::Enter);
    assert_eq!(chip(&app), "Type: feature", "nothing to switch once it is being made");
    click(&mut app.rt, "start-kind");
    assert_eq!(chip(&app), "Type: feature");
    drop(held);
    app.pump_until("the prompt", |rt| went(rt, "Keep me too"));
    let id = made(&app)[0].file_name().unwrap().to_str().unwrap().to_owned();
    assert_eq!(crate::registry::all_stored(&app)["workspaces"][&id]["kind"], json!("feature"));
}

#[test]
fn a_start_screen_reopens_as_the_type_last_chosen_over_the_one_an_attempt_failed_as() {
    let mut app = start(playing(registry_seed()));
    let (dir, aside) = (app.root.join("Personal/w"), app.root.join("Personal/aside"));
    std::fs::rename(&dir, &aside).unwrap();
    std::fs::write(&dir, "").unwrap();
    let personal = || ProjectPick::Space("personal".into());
    let lead = |app: &TestApp| says(app, "start-lead");
    let away = |app: &mut TestApp| {
        app.rt.update(|s, _| s.set_project(None));
        settle(&mut app.rt);
        let row = app.row("session-6");
        reveal(&mut app.rt, &row);
        click(&mut app.rt, &row);
    };
    new_under(&mut app, personal());
    crate::projects::send_first(&mut app, "Try me");
    app.pump_until("the failure", |rt| elements(rt).has("lazy-again"));
    away(&mut app);
    new_under(&mut app, personal());
    assert_eq!(lead(&app), "New spike in ", "unswitched, it is what failed");
    switch(&mut app, "Feature");
    away(&mut app);
    new_under(&mut app, personal());
    assert!(has(&app, "lazy-failed"));
    assert_eq!(lead(&app), "New feature in ", "the chip's choice came after");

    // In any window, and a later attempt is the latest choice in its turn.
    away(&mut app);
    let (_, mut other) = app.second_window(None);
    let target = ccm_ui::state::chat::lazy::LazyTarget::space("personal");
    other.update(move |s, _| s.open_lazy(target));
    settle(&mut other);
    assert_eq!(elements(&other).text("start-lead"), Some("New feature in "));
    other.update(ccm_ui::state::on_close);
    new_under(&mut app, personal());
    std::fs::remove_file(&dir).unwrap();
    std::fs::rename(&aside, &dir).unwrap();
    click(&mut app.rt, "lazy-again");
    app.pump_until("the prompt", |rt| went(rt, "Try me"));
    let id = made(&app)[0].file_name().unwrap().to_str().unwrap().to_owned();
    assert_eq!(crate::registry::all_stored(&app)["workspaces"][&id]["kind"], json!("feature"));
    app.rt.update(|s, _| s.set_project(None));
    new_under(&mut app, personal());
    assert_eq!(lead(&app), "New spike in ", "with nothing waiting, work starts as the space's default");
}

#[test]
fn a_repo_starts_the_type_grouped_by_repo_and_locks_the_chip() {
    let mut app = start(registry_seed());
    new_under(&mut app, project("core"));
    assert_eq!((says(&app, "start-lead").as_str(), says(&app, "start-project").as_str()), ("New feature in ", "acme-core"));
    assert_eq!(chip(&app), "Type: feature");
    assert!(has(&app, "start-repo"));
    assert!(app.rt.state.lazy_kinds().is_empty());

    // Clicking the chip or trying to switch its kind leaves it on feature.
    click(&mut app.rt, "start-kind");
    settle(&mut app.rt);
    assert_eq!(app.rt.state.open_menu_kind(), None);
    app.rt.update(|s, _| s.set_lazy_kind("case"));
    settle(&mut app.rt);
    assert_eq!((says(&app, "start-lead").as_str(), chip(&app).as_str()), ("New feature in ", "Type: feature"));

    // Opening a repo target tagged with another kind still resolves to the type grouped by repo.
    let target = ccm_ui::state::chat::lazy::LazyTarget::repo(app.rt.state.data().projects.repo(&pid("core")).unwrap()).of_kind("case");
    app.rt.update(move |s, _| s.open_lazy(target));
    settle(&mut app.rt);
    assert_eq!((says(&app, "start-lead").as_str(), chip(&app).as_str()), ("New feature in ", "Type: feature"));
}

#[test]
fn the_chip_s_menu_works_from_the_keyboard_and_lists_every_type() {
    let mut app = start(registry_seed());
    new_under(&mut app, acme());
    // It is the box's own neighbour.
    let to_chip = |app: &mut TestApp| {
        press(&mut app.rt, Key::Tab, Mods { shift: true, ..Mods::default() });
        settle(&mut app.rt);
        assert!(focused(&app.rt).is_some_and(|k| k.contains("start-kind")), "{:?}", focused(&app.rt));
    };
    to_chip(&mut app);
    for k in [Key::Enter, Key::Up, Key::Enter] {
        key(&mut app, k);
    }
    assert_eq!(chip(&app), "Type: feature. Change type");

    let mut app = start(three_kinds_seed());
    new_under(&mut app, acme());
    assert_eq!(chip(&app), "Type: case. Change type");
    to_chip(&mut app);
    key(&mut app, Key::Enter);
    assert_eq!(app.rt.state.open_menu_kind(), Some(Menu::Kind));
    let items: Vec<(String, bool)> = app.rt.state.menu_items(Menu::Kind).into_iter().map(|i| (i.label, i.checked)).collect();
    assert_eq!(items, [("Feature".into(), false), ("Case".into(), true), ("Bug hunt".into(), false)]);
    key(&mut app, Key::Down);
    key(&mut app, Key::Enter);
    assert_eq!((says(&app, "start-lead").as_str(), app.rt.state.open_menu_kind()), ("New bug hunt in ", None));
    type_text(&mut app.rt, "Go");
    assert_eq!(app.rt.state.chat.draft.text, "Go", "the box has the keys again");
}

#[test]
fn the_type_a_harness_keeps_for_automations_starts_no_work() {
    let mut app = start(three_kinds_seed());
    let rows = |app: &TestApp| -> Vec<String> {
        app.rt.state.menu_items(Menu::NewSession).into_iter().map(|i| i.label).filter(|l| l.ends_with(" in Acme")).collect()
    };
    click(&mut app.rt, "new-session");
    settle(&mut app.rt);
    assert_eq!(rows(&app), ["Feature in Acme", "Case in Acme", "Bug hunt in Acme"]);
    escape(&mut app.rt);
    // The harness names it in a commit, which leaves the registry as it was.
    commit(&folder(&app.root, "acme-harness"), &[("space.toml", ACME), ("automation-kind", "bug-hunt\n")]);
    app.poll_until("the harness's word", |rt| rt.state.data().projects.space("acme").unwrap().automation_kind.is_some());
    click(&mut app.rt, "new-session");
    settle(&mut app.rt);
    assert_eq!(rows(&app), ["Feature in Acme", "Case in Acme"]);
    escape(&mut app.rt);

    new_under(&mut app, acme());
    assert_eq!(chip(&app), "Type: case. Change type");
    let others: Vec<&str> = app.rt.state.lazy_kinds().into_iter().map(|k| k.key.as_str()).collect();
    assert_eq!(others, ["feature"]);
    click(&mut app.rt, "start-kind");
    settle(&mut app.rt);
    let items: Vec<String> = app.rt.state.menu_items(Menu::Kind).into_iter().map(|i| i.label).collect();
    assert_eq!(items, ["Feature", "Case"]);
}

#[test]
fn change_type_moves_the_row_to_its_section_and_keeps_it_highlighted() {
    let mut app = start(registry_seed());
    open_picker(&mut app);
    act(&mut app, "Checkout timeout");
    click(&mut app.rt, "project-kind");
    settle(&mut app.rt);
    assert!(has(&app, "project-kinds") && has(&app, "kind:feature") && !has(&app, "kind:case"), "the others only");
    click(&mut app.rt, "kind:feature");
    app.pump_until("its new section", |rt| {
        rt.state.picker_rows().iter().any(|r| r.label.name == "Checkout timeout" && r.section.as_deref() == Some("Acme · Features"))
    });
    settle(&mut app.rt);
    assert_eq!((stored(&app, "checkout")["kind"].clone(), lit(&app).as_str()), (json!("feature"), "Checkout timeout"));
    assert!(!rows(&app)[app.rt.state.menu.cursor].child, "a repo open in it places it under none");
    assert_eq!(app.rt.state.open_menu_kind(), Some(Menu::Project));

    // Back again, by keys alone.
    edit_entry(&mut app, "checkout", |w| w["kind"] = json!("case"));
    settle(&mut app.rt);
    app.rt.state.menu.cursor = labels(&app).iter().position(|l| l == "Checkout timeout").unwrap();
    press(&mut app.rt, Key::Command('k'), Mods { cmd: true, ..Mods::default() });
    for k in [Key::Down, Key::Down, Key::Enter, Key::Enter] {
        key(&mut app, k);
    }
    app.pump_until("the row back among the features", |rt| {
        rt.state.picker_rows().iter().any(|r| r.label.name == "Checkout timeout" && r.section.as_deref() == Some("Acme · Features"))
    });
    settle(&mut app.rt);
    assert_eq!(lit(&app), "Checkout timeout");
}

#[test]
fn a_type_changed_by_the_cli_moves_the_row_under_an_open_selector() {
    let mut app = start(registry_seed());
    open_picker(&mut app);
    pill(&mut app, "personal");
    assert_eq!(section(&app, "Rune Virtualizer").as_deref(), Some("Spikes"));
    app.rt.state.menu.cursor = labels(&app).iter().position(|l| l == "Rune Virtualizer").unwrap();
    edit_entry(&mut app, "rune", |w| w["kind"] = json!("feature"));
    settle(&mut app.rt);
    assert_eq!((section(&app, "Rune Virtualizer").as_deref(), lit(&app).as_str()), (Some("Features"), "Rune Virtualizer"));

    // An edit open on it goes along, and a type its harness never had still has a place.
    act(&mut app, "Rune Virtualizer");
    click(&mut app.rt, "project-rename");
    type_text(&mut app.rt, "Recycler");
    edit_entry(&mut app, "rune", |w| w["kind"] = json!("probe"));
    settle(&mut app.rt);
    assert_eq!((section(&app, "Rune Virtualizer").as_deref(), lit(&app).as_str()), (Some("probe"), "Rune Virtualizer"));
    assert!(has(&app, "project-name") && app.rt.state.menu.picker.field.text == "Recycler");
    escape(&mut app.rt);
    act(&mut app, "Rune Virtualizer");
    click(&mut app.rt, "project-kind");
    assert!(has(&app, "kind:feature") && has(&app, "kind:spike"), "and can become one it has");
}

#[test]
fn a_highlighted_row_the_cli_moves_under_a_folded_repo_is_unfolded_and_one_it_archives_unfolds_nothing() {
    let mut app = start(registry_seed());
    open_picker(&mut app);
    pill(&mut app, "acme");
    let fold = row_key(&app, "acme-core").replace("menu-item", "project-fold");
    let at = |app: &TestApp, label: &str| labels(app).iter().position(|l| l == label);
    click(&mut app.rt, &fold);
    app.rt.state.menu.cursor = at(&app, "Checkout timeout").unwrap();
    edit_entry(&mut app, "checkout", |w| {
        w["kind"] = json!("feature");
        w["linked_repo"] = json!(pid("core"));
    });
    settle(&mut app.rt);
    assert_eq!(lit(&app), "Checkout timeout");
    assert!(rows(&app)[app.rt.state.menu.cursor].child && at(&app, "API-534").is_some(), "its repo is open around it");

    edit_entry(&mut app, "checkout", |w| w["kind"] = json!("case"));
    settle(&mut app.rt);
    click(&mut app.rt, &fold);
    app.rt.state.menu.cursor = at(&app, "Checkout timeout").unwrap();
    edit_entry(&mut app, "checkout", |w| {
        w["kind"] = json!("feature");
        w["archived_at"] = w["created_at"].clone();
    });
    settle(&mut app.rt);
    assert_eq!((at(&app, "Checkout timeout"), at(&app, "API-534")), (None, None), "nothing to follow, so the repo stays folded");
}

#[test]
fn only_an_active_workspace_changes_type() {
    let mut app = start(registry_seed());
    put_away(&mut app, "rune");
    open_picker(&mut app);
    click(&mut app.rt, "projects-archived");
    unfold(&mut app, "claude-manager");
    for (label, offered) in [("Rune Virtualizer", false), ("claude-manager", false), ("Selector Redesign", true)] {
        act(&mut app, label);
        assert_eq!(has(&app, "project-kind"), offered, "{label}");
        escape(&mut app.rt);
    }
}

/// Asks to archive Checkout timeout, whose type needs a verdict.
fn refused(app: &mut TestApp) {
    act(app, "Checkout timeout");
    click(&mut app.rt, "project-archive");
    app.pump_until("the refusal", |rt| elements(rt).has("project-blocked"));
    settle(&mut app.rt);
}

#[test]
fn an_empty_section_refuses_an_archive_until_it_is_written_or_forced() {
    let mut app = start(registry_seed());
    let guide = folder(&app.root, "checkout").join("AGENTS.md");
    std::fs::write(&guide, "## Verdict\n<!-- the answer -->\n").unwrap();
    app.rt.state.shared().set_home_for_test(app.root.to_str().unwrap());
    settle(&mut app.rt);
    open_picker(&mut app);
    refused(&mut app);
    assert_eq!(says(&app, "blocked-title"), "Not archived — Verdict is empty");
    assert_eq!(says(&app, "empty-path"), format!("~/Acme/w/{}/AGENTS.md", pid("checkout")));
    assert_eq!(says(&app, "blocked-ways"), "Fill in ## Verdict, then archive again.");
    assert_eq!(says(&app, "blocked-force"), "Archive anyway skips this check and the open-todo check.");
    assert_eq!(elements(&app.rt).texts_under("projects-legend"), ["↵ choose", "⇥ switch", "esc back"]);
    key(&mut app, Key::Enter);
    assert!(!has(&app, "project-blocked") && !is_archived(&app, "checkout"), "↵ keeps the workspace");

    // With todos open as well, the one press of Archive anyway is for both, as the card said.
    open_todos(&app, "checkout", &[("2e41aa", "Tell the customer")]);
    refused(&mut app);
    key(&mut app, Key::Tab);
    key(&mut app, Key::Enter);
    app.pump_until("the forced archive", |rt| elements(rt).has("archive-undo"));
    assert!(is_archived(&app, "checkout"));

    let mut app = start(registry_seed());
    std::fs::write(folder(&app.root, "checkout").join("AGENTS.md"), "## Verdict\nA slow index.\n").unwrap();
    open_picker(&mut app);
    act(&mut app, "Checkout timeout");
    click(&mut app.rt, "project-archive");
    app.pump_until("the archive", |rt| elements(rt).has("archive-undo"));
}

#[test]
fn an_empty_section_is_said_in_a_notice_once_the_popover_closed() {
    let mut app = start(registry_seed());
    let held = hold_repo(&app, "core");
    open_picker(&mut app);
    act(&mut app, "Checkout timeout");
    click(&mut app.rt, "project-archive");
    escape(&mut app.rt);
    drop(held);
    app.pump_until("the refusal", |rt| elements(rt).has("project-report"));
    let said = elements(&app.rt).texts_under("project-report").join(" ");
    assert!(said.contains("Checkout timeout was not archived.") && said.contains("Verdict is empty in "), "{said}");
}
