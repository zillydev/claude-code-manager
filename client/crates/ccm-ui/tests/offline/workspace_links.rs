//! The repo a workspace is listed under, set from its row's ⋯: which rows offer it, the repos the list finds and its keys,
//! and where the row, its sessions' labels and the repo's filter and count go.

use ccm_ui::state::Menu;
use ccm_ui::state::projects::{Inline, repo_key};
use rune::{Key, Mods};
use serde_json::{Value, json};

use crate::header_zed::link;
use crate::projects::{act, has, key, labels, open_picker, pill, project, row_key, rows, says, scroll_to, unfold};
use crate::registry::{crowded_features_seed, crowded_seed, edit_entry, pid, put_away, registry_seed, start, stored};
use crate::support::{TestApp, click, elements, escape, focused, press, rect, settle, type_text};

const EDITS: [&str; 3] = ["project-link", "project-relink", "project-unlink"];

/// The selector on Personal with archived work shown.
fn personal(app: &mut TestApp) {
    open_picker(app);
    pill(app, "personal");
}

/// The names the open list offers, in order, and which one is highlighted.
fn offered(app: &TestApp) -> (Vec<String>, usize) {
    let Some((id, Inline::Repos { cursor })) = &app.rt.state.session().menu.picker.inline else { panic!("no list of repos is open") };
    (app.rt.state.session().repo_choices(id).iter().map(|c| c.repo.name.clone()).collect(), *cursor)
}

fn lit(app: &TestApp) -> ccm_ui::list::registry::PickerRow {
    rows(app)[app.rt.state.session().menu.cursor].clone()
}

/// Whether the highlighted row lies whole in the list.
fn in_view(app: &TestApp) -> bool {
    let ([_, y, _, h], [_, top, _, all]) =
        (rect(&app.rt, &ccm_ui::state::menus::item_key(app.rt.state.session().menu.cursor)), rect(&app.rt, "menu-items"));
    y >= top - 0.5 && y + h <= top + all + 0.5
}

fn linked(app: &TestApp, name: &str) -> Value {
    stored(app, name)["linked_repo"].clone()
}

#[test]
fn each_row_offers_only_the_links_it_can_change() {
    let mut app = start(registry_seed());
    let offers = |app: &mut TestApp, label: &str| {
        act(app, label);
        let shown = EDITS.map(|edit| has(app, edit));
        escape(&mut app.rt);
        settle(&mut app.rt);
        shown
    };
    put_away(&mut app, "backlog");
    open_picker(&mut app);
    click(&mut app.rt, "projects-archived");
    unfold(&mut app, "claude-manager");
    unfold(&mut app, "acme-core");
    for (label, shown) in [
        ("Selector Redesign", [false, true, true]),
        ("Shared Hooks", [true, false, false]),
        ("Rune Virtualizer", [false; 3]),
        ("Checkout timeout", [false; 3]),
        ("Todo Claims", [false; 3]),
        ("claude-manager", [false; 3]),
    ] {
        assert_eq!(offers(&mut app, label), shown, "{label}");
    }
    // With no other repo to go to, it can only be let go.
    put_away(&mut app, "acme-harness");
    assert_eq!(offers(&mut app, "API-534"), [false, false, true]);
    // Its repo archived, it is put away with it but archived itself no more than before.
    put_away(&mut app, "core");
    assert_eq!(offers(&mut app, "API-534"), [false, false, true]);
}

#[test]
fn the_list_puts_open_repos_first_and_finds_by_name_and_alias() {
    let mut app = start(registry_seed());
    edit_entry(&mut app, "sb", |r| r["aliases"] = json!(["beeper"]));
    link(&mut app, "hooks", &[("cm", "claude-manager"), ("wb", "workbench")]);
    personal(&mut app);
    act(&mut app, "Shared Hooks");
    assert_eq!(elements(&app.rt).label("project-link"), Some("Link to repo"));
    click(&mut app.rt, "project-link");
    settle(&mut app.rt);
    assert_eq!(says(&app, "project-repos"), "Link to repo");
    assert!(focused(&app.rt).is_some_and(|k| k.contains("project-repo")), "{:?}", focused(&app.rt));
    assert_eq!(offered(&app), (vec!["claude-manager".into(), "workbench".into(), "switchboard".into()], 0));
    let open = elements(&app.rt).texts_under("project-repo-items").join(" ");
    assert_eq!(open, "claude-manager open workbench open switchboard", "neither the archived one nor the knowledge base");
    assert_eq!(elements(&app.rt).texts_under("project-repos-legend"), ["↑↓ move", "↵ link", "esc cancel"]);
    assert!(!has(&app, "projects-legend"), "the rows' keys do nothing meanwhile");

    for k in [Key::Up, Key::Down, Key::Down, Key::Down] {
        key(&mut app, k);
    }
    assert_eq!(offered(&app).1, 2, "it stops at either end");
    type_text(&mut app.rt, "BEEP");
    settle(&mut app.rt);
    assert_eq!(offered(&app), (vec!["switchboard".into()], 0), "typing starts from the first again");
    assert_eq!(elements(&app.rt).texts_under("project-repo-items"), ["switchboard", "alias beeper"]);
    type_text(&mut app.rt, "?");
    settle(&mut app.rt);
    assert!(has(&app, "repos-empty"));
    key(&mut app, Key::Enter);
    assert!(has(&app, "project-repos"), "nothing to link to");

    escape(&mut app.rt);
    settle(&mut app.rt);
    assert_eq!((app.rt.state.session().open_menu_kind(), has(&app, "project-repos")), (Some(Menu::Project), false));
    assert!(focused(&app.rt).is_some_and(|k| k.contains("menu-query")), "the query has the keys again");
    assert_eq!((linked(&app, "hooks"), lit(&app).label.name.as_str()), (Value::Null, "Shared Hooks"));
}

#[test]
fn a_landed_repo_is_offered_after_the_open_ones_and_before_the_rest() {
    let mut app = start(registry_seed());
    link(&mut app, "hooks", &[("wb", "workbench")]);
    edit_entry(&mut app, "hooks", |w| w["landed_repos"] = json!([pid("sb")]));
    personal(&mut app);
    act(&mut app, "Shared Hooks");
    click(&mut app.rt, "project-link");
    settle(&mut app.rt);
    let items = elements(&app.rt).texts_under("project-repo-items").join(" ");
    assert_eq!(items, "workbench open switchboard claude-manager", "a landed one is not open");
}

#[test]
fn linking_by_keys_moves_the_row_its_labels_and_its_sessions_under_the_repo_and_unlinking_takes_them_back() {
    let mut app = start(registry_seed());
    personal(&mut app);
    let count = |app: &TestApp| rows(app).into_iter().find(|r| r.label.name == "workbench").and_then(|r| r.count);
    assert_eq!(count(&app).as_deref(), Some("2 sessions"));
    let fold = row_key(&app, "workbench");
    assert_eq!(rows(&app).iter().find(|r| r.label.name == "workbench").unwrap().open, Some(false), "folded");
    act(&mut app, "Shared Hooks");
    for k in [Key::Down, Key::Down, Key::Down, Key::Enter] {
        key(&mut app, k);
    }
    type_text(&mut app.rt, "bench");
    key(&mut app, Key::Enter);
    app.pump_until("the row under its repo", |rt| {
        rt.state.session().picker_rows().iter().any(|r| r.child && r.label.name == "Shared Hooks")
    });
    settle(&mut app.rt);
    assert_eq!(linked(&app, "hooks"), json!(pid("wb")));
    assert_eq!(stored(&app, "hooks")["repos"].as_array().unwrap().len(), 2, "its worktrees stay");
    assert_eq!((lit(&app).label.name.as_str(), lit(&app).child, in_view(&app)), ("Shared Hooks", true, true), "{fold} unfolded");
    assert_eq!(count(&app).as_deref(), Some("3 sessions"));

    // What the repo's filter lists is what it counted, each named without the repo the filter says.
    let shown = |app: &TestApp| -> Vec<String> {
        let mut shown: Vec<String> = app.rt.state.session().visible().map(|r| app.rt.state.session().project_label(r).text()).collect();
        shown.sort_unstable();
        shown
    };
    let names =
        |app: &TestApp| app.rt.state.session().data().rows.iter().map(|r| app.rt.state.session().project_name(r)).collect::<Vec<_>>();
    assert!(names(&app).contains(&"workbench · Shared Hooks".to_owned()));
    app.rt.update(|s, _| s.session_mut().set_project(Some(project("wb"))));
    assert_eq!(shown(&app), ["Proj Backlog", "Proj KB Audit", "Shared Hooks"]);
    app.rt.update(|s, _| s.session_mut().set_project(Some(project("cm"))));
    assert!(!shown(&app).contains(&"Shared Hooks".to_owned()), "though it has that one open too");
    app.rt.update(|s, _| s.session_mut().set_project(None));
    settle(&mut app.rt);

    unfold(&mut app, "workbench");
    act(&mut app, "Shared Hooks");
    assert_eq!(elements(&app.rt).label("project-unlink"), Some("Unlink from repo"));
    click(&mut app.rt, "project-unlink");
    app.pump_until("the row on its own", |rt| rt.state.session().picker_rows().iter().any(|r| !r.child && r.label.name == "Shared Hooks"));
    settle(&mut app.rt);
    assert!(linked(&app, "hooks").is_null() && in_view(&app));
    assert_eq!((lit(&app).label.name.as_str(), count(&app).as_deref()), ("Shared Hooks", Some("2 sessions")));
    assert!(names(&app).contains(&"Shared Hooks".to_owned()));
}

#[test]
fn a_press_on_a_repo_far_down_a_long_list_links_to_it() {
    let mut app = start(crowded_seed());
    personal(&mut app);
    unfold(&mut app, "claude-manager");
    act(&mut app, "Selector Redesign");
    click(&mut app.rt, "project-relink");
    settle(&mut app.rt);
    assert_eq!(says(&app, "project-repos"), "Change repo to");
    let (repos, _) = offered(&app);
    assert_eq!((repos.len(), repos.contains(&"claude-manager".into())), (39, false), "all but the one it has");
    let inside = |app: &TestApp, k: &str| {
        let ([_, y, _, h], [_, top, _, all]) = (rect(&app.rt, k), rect(&app.rt, "project-repo-items"));
        y >= top - 0.5 && y + h <= top + all + 0.5
    };
    let item = |app: &TestApp, at: usize| repo_key(&app.rt.state.session().repo_choices(&pid("selector"))[at].repo.id);
    for _ in 0..30 {
        press(&mut app.rt, Key::Down, Mods::default());
    }
    settle(&mut app.rt);
    let thirtieth = item(&app, 30);
    assert!(inside(&app, &thirtieth), "the list scrolls to the highlighted repo");
    type_text(&mut app.rt, "e");
    settle(&mut app.rt);
    assert!(offered(&app).1 == 0 && inside(&app, &item(&app, 0)), "and back to the first once typed in");
    key(&mut app, Key::Backspace);
    let ([_, y, _, h], [_, wy, _, wh]) = (rect(&app.rt, "project-menu"), rect(&app.rt, "root"));
    assert!(y >= wy && y + h <= wy + wh, "the list stays in the window");

    let first = item(&app, 0);
    let name = offered(&app).0[0].clone();
    click(&mut app.rt, &first);
    app.pump_until("the row under the other repo", |rt| {
        let rows = rt.state.session().picker_rows();
        let at = rows.iter().position(|r| r.label.name == "Selector Redesign");
        at.is_some_and(|at| rows[..at].iter().rev().find(|r| !r.child).is_some_and(|r| r.label.name == name))
    });
    settle(&mut app.rt);
    assert!(lit(&app).label.name == "Selector Redesign" && in_view(&app), "{:#?}", labels(&app));
}

/// Takes `edits` on `label`, whose move to the folded workbench far above reaches the window in one refresh with its
/// answer, as a slow frame gives them.
fn moved_in_one_refresh(label: &str, edits: &[&str]) {
    let mut app = start(crowded_features_seed());
    // Where its type puts it once that is grouped by repo.
    edit_entry(&mut app, "rune", |w| w["linked_repo"] = json!(pid("wb")));
    let (_, mut other) = app.second_window(None);
    personal(&mut app);
    let workbench = |app: &TestApp| rows(app).into_iter().find(|r| r.label.name == "workbench").unwrap();
    assert_eq!(workbench(&app).open, Some(false), "folded");
    act(&mut app, label);
    let shared = std::sync::Arc::clone(app.rt.state.shared());
    shared.hold_events_for_test(true);
    for edit in edits {
        click(&mut app.rt, edit);
    }
    shared.hold_events_for_test(false);
    // Only the other window draws until the answer, which comes after the registry, is in.
    let answered = ccm_core::timing::poll_until(crate::test_app::NEVER, || {
        other.frame(0.0);
        !other.state.session().data().answers.is_empty()
    });
    assert!(answered && app.rt.state.session().data().answers.is_empty(), "this window has yet to see either");
    settle(&mut app.rt);
    let row = lit(&app);
    assert_eq!((row.label.name.as_str(), row.child, workbench(&app).open), (label, true, Some(true)));
    assert!(in_view(&app), "{label} is highlighted out of view");
    other.update(ccm_ui::state::on_close);
}

#[test]
fn a_linked_row_is_scrolled_to_when_its_move_and_the_answer_come_at_once() {
    moved_in_one_refresh("Loose 24", &["project-link", &repo_key(&pid("wb"))]);
}

#[test]
fn a_retyped_row_is_scrolled_to_when_its_move_and_the_answer_come_at_once() {
    moved_in_one_refresh("Rune Virtualizer", &["project-kind", "kind:feature"]);
}

#[test]
fn a_refused_link_is_said_under_the_rows_and_a_workspace_the_cli_links_keeps_the_highlight() {
    let mut app = start(registry_seed());
    personal(&mut app);
    // Listed when it was picked, the repo no longer takes workspaces.
    app.rt.update(|s, _| s.session_mut().set_linked_repo(&pid("hooks"), Some(&pid("tauri"))));
    app.pump_until("the refusal", |rt| elements(rt).has("project-report"));
    assert!(says(&app, "project-report").contains("ccm repo unarchive legacy-tauri"), "{}", says(&app, "project-report"));
    assert!(linked(&app, "hooks").is_null());

    let hooks = row_key(&app, "Shared Hooks");
    scroll_to(&mut app.rt, &hooks);
    app.rt.state.session_mut().menu.cursor = labels(&app).iter().position(|l| l == "Shared Hooks").unwrap();
    edit_entry(&mut app, "hooks", |w| w["linked_repo"] = json!(pid("wb")));
    settle(&mut app.rt);
    assert_eq!((lit(&app).label.name.as_str(), lit(&app).child), ("Shared Hooks", true), "its repo unfolded around it");
}
