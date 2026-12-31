//! A new workspace from "+ New" under a space or a repo, and where the selector's highlight goes as the CLI moves a row.

use ccm_ui::list::ProjectPick;
use ccm_ui::state::Menu;
use serde_json::json;

use crate::projects::{has, labels, new_under, open_picker, pill, playing, project, row_key, rows, says, went};
use crate::registry::{edit_entry, pid, registry_seed, start};
use crate::support::{TestApp, click, settle};

/// The label of the highlighted row.
fn lit(app: &TestApp) -> String {
    labels(app)[app.rt.state.session().menu.cursor].clone()
}

#[test]
fn each_row_of_new_makes_a_workspace_where_it_says() {
    for (row, space) in [("Workspace in Acme", "Acme"), ("Workspace in Personal", "Personal")] {
        let mut app = start(playing(registry_seed()));
        click(&mut app.rt, "new-session");
        let at = app.rt.state.session().menu_items(Menu::NewSession).iter().position(|i| i.label == row).unwrap();
        click(&mut app.rt, &ccm_ui::state::menus::item_key(at));
        settle(&mut app.rt);
        assert_eq!((says(&app, "start-lead").as_str(), says(&app, "start-project").as_str()), ("New workspace in", space));
        crate::projects::send_first(&mut app, "Begin");
        app.pump_until("the prompt", |rt| went(rt, "Begin"));
        let known: Vec<_> = crate::registry::all_stored(&app)["workspaces"].as_object().unwrap().values().cloned().collect();
        let new = known
            .iter()
            .find(|w| w["name"] == json!("") && w["repos"] == json!([]) && !w["path"].as_str().unwrap().contains("019b3f2a-7c41"));
        let new = new.unwrap_or_else(|| panic!("{row}: {known:#?}"));
        assert_eq!(new["space"], json!(space.to_lowercase()), "{row}");
        let folder = std::path::Path::new(new["path"].as_str().unwrap());
        assert!(folder.join("notes").is_dir() && folder.join("scratch").is_dir() && !folder.join("AGENTS.md").exists());
    }
}

#[test]
fn a_repo_s_start_screen_makes_a_workspace_with_the_repo_open_in_it() {
    let mut app = start(registry_seed());
    new_under(&mut app, project("core"));
    assert_eq!((says(&app, "start-lead").as_str(), says(&app, "start-project").as_str()), ("New workspace in", "acme-core"));
    assert!(has(&app, "start-repo"));
    new_under(&mut app, ProjectPick::Space("acme".into()));
    assert_eq!((says(&app, "start-lead").as_str(), has(&app, "start-repo")), ("New workspace in", false));
}

#[test]
fn a_highlighted_row_the_cli_moves_under_a_folded_repo_is_unfolded_and_one_it_archives_unfolds_nothing() {
    let mut app = start(registry_seed());
    open_picker(&mut app);
    pill(&mut app, "acme");
    let fold = row_key(&app, "acme-core").replace("menu-item", "project-fold");
    let at = |app: &TestApp, label: &str| labels(app).iter().position(|l| l == label);
    click(&mut app.rt, &fold);
    app.rt.state.session_mut().menu.cursor = at(&app, "Checkout timeout").unwrap();
    edit_entry(&mut app, "checkout", |w| {
        w["linked_repo"] = json!(pid("core"));
    });
    settle(&mut app.rt);
    assert_eq!(lit(&app), "Checkout timeout");
    assert!(rows(&app)[app.rt.state.session().menu.cursor].child && at(&app, "API-534").is_some(), "its repo is open around it");

    edit_entry(&mut app, "checkout", |w| w["linked_repo"] = json!(null));
    settle(&mut app.rt);
    click(&mut app.rt, &fold);
    app.rt.state.session_mut().menu.cursor = at(&app, "Checkout timeout").unwrap();
    edit_entry(&mut app, "checkout", |w| {
        w["linked_repo"] = json!(pid("core"));
        w["archived_at"] = w["created_at"].clone();
    });
    settle(&mut app.rt);
    assert_eq!((at(&app, "Checkout timeout"), at(&app, "API-534")), (None, None), "nothing to follow, so the repo stays folded");
}
