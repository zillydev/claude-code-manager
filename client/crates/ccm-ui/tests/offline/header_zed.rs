//! The header's Open in Zed through real input: one press opens the open session's workspace or folder whatever the
//! sidebar lists, its ▾ lists the workspace's open worktrees, it is not drawn where nothing can open, and a failed open
//! says so over the main pane until dismissed.

use ccm_core::{Command, Event};
use ccm_domain::backend::projects::ProjectsCommand;
use ccm_domain::{MachineId, SessionId};
use ccm_ui::list::ProjectPick;
use ccm_ui::state::menus::item_key;
use ccm_ui::state::{Menu, ZED_FAILURE};
use ccm_ui::tokens::{ems, palette};
use rune::Key;
use serde_json::{Value, json};

use crate::automations::fixture;
use crate::projects::{has, hover, in_personal, key, new_under, project};
use crate::registry::{all_stored, edit_entry, folder, pid, put_away, registry_seed, start, start_on};
use crate::remote::fleet;
use crate::remote::seams::zed_targets;
use crate::support::{SCALE, TestApp, click, elements, escape, rect, settle};

/// The workspace `uuid`'s worktrees: two repos under their own names, and one of them again as `cm-guard`.
pub const LINKS: [(&str, &str); 3] = [("cm", "claude-manager"), ("cm", "cm-guard"), ("wb", "workbench")];

/// Lists `links` (a repo and its folder) as `name`'s open worktrees and makes their folders.
pub fn link(app: &mut TestApp, name: &str, links: &[(&str, &str)]) {
    for (_, dir) in links {
        std::fs::create_dir_all(folder(&app.root, name).join("worktrees").join(dir)).unwrap();
    }
    let repos: Vec<Value> = links.iter().map(|(repo, dir)| json!({"repo": pid(repo), "dir": dir, "branch": null})).collect();
    edit_entry(app, name, |entry| entry["repos"] = json!(repos));
    app.settle();
}

/// Shows `session-<at>`.
pub fn show(app: &mut TestApp, at: usize) {
    let id = app.sid(&format!("session-{at}"));
    app.rt.update(|s, _| s.session_mut().select(&id));
    app.until_shown(&id);
    settle(&mut app.rt);
}

/// Waits until the last folder Zed was asked for is `there`, the `count`th.
pub fn opened(app: &mut TestApp, there: &std::path::Path, count: usize) {
    // An open that works answers nothing; the registry's load is queued behind it and wakes the window once it ran.
    app.backend.send(Command::Projects(ProjectsCommand::Load));
    let (opener, want) = (app.opener.clone(), ("zed".to_owned(), there.display().to_string()));
    app.pump_until("the folder opened in Zed", |_| opener.effects().len() == count);
    assert_eq!(app.opener.effects().last(), Some(&want));
}

/// Each item of the open menu: its section, label and muted detail.
fn items(app: &TestApp) -> Vec<(Option<String>, String, Option<String>)> {
    app.rt.state.session().menu_items(Menu::Zed).into_iter().map(|i| (i.section, i.label, i.detail)).collect()
}

fn plain(app: &TestApp) -> bool {
    has(app, "open-in-zed") && !has(app, "header-zed-menu")
}

fn border(app: &TestApp, key: &str) -> Option<rune::Color> {
    app.rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).and_then(|e| e.border_color)
}

/// Whether the last frame drew `key`'s own edge in the accent, a hover's included.
fn lit(app: &TestApp, key: &str) -> bool {
    let [x, y, w, h] = rect(&app.rt, key).map(|v| v * SCALE);
    let accent = palette(true).accent;
    let want = if app.rt.srgb_blend() { accent.premul_srgb(1.0) } else { accent.premul(1.0) };
    let near = |a: f32, b: f32| (a - b).abs() < 1.5;
    app.rt.instances().iter().any(|i| {
        let own = near(i.rect[0], x) && near(i.rect[1], y) && near(i.rect[2], w) && near(i.rect[3], h);
        own && i.border.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.002)
    })
}

#[test]
fn a_workspace_with_no_worktrees_opens_with_one_press_whatever_the_sidebar_lists() {
    let mut app = start(registry_seed());
    show(&mut app, 4);
    let there = folder(&app.root, "rune");
    let filters = [None, Some(in_personal()), Some(ProjectPick::Space("acme".into())), Some(project("cm")), Some(project("rune"))];
    for (at, filter) in filters.into_iter().enumerate() {
        app.rt.update(|s, _| s.session_mut().set_project(filter.clone()));
        settle(&mut app.rt);
        assert!(plain(&app), "{filter:?}");
        assert!(elements(&app.rt).label("open-in-zed").unwrap().contains(&pid("rune")), "it names what opens");
        click(&mut app.rt, "open-in-zed");
        opened(&mut app, &there, at + 1);
    }
    let ([_, zy, _, zh], [_, my, _, mh]) = (rect(&app.rt, "open-in-zed"), rect(&app.rt, "header-mode"));
    assert!((zy - my).abs() < 0.5 && (zh - mh).abs() < 0.5, "as tall as its neighbours: {zh} and {mh}");
}

#[test]
fn one_worktree_splits_the_button_and_the_menu_opens_either() {
    let mut app = start(registry_seed());
    let there = folder(&app.root, "checkout");
    link(&mut app, "checkout", &[("core", "acme-core")]);
    show(&mut app, 5);
    assert_eq!(elements(&app.rt).label("open-in-zed"), Some("Open workspace in Zed"));
    assert_eq!(elements(&app.rt).label("header-zed-menu"), Some("Open workspace or worktree in Zed"));
    click(&mut app.rt, "open-in-zed");
    opened(&mut app, &there, 1);

    click(&mut app.rt, "header-zed-menu");
    settle(&mut app.rt);
    let root = (None, "Workspace".to_owned(), Some("root folder".to_owned()));
    assert_eq!(items(&app), [root, (Some("Worktrees".into()), "acme-core".into(), None)]);
    click(&mut app.rt, &item_key(1));
    opened(&mut app, &there.join("worktrees/acme-core"), 2);
    assert!(!has(&app, "menu"), "a pick closes it");
}

#[test]
fn the_menu_lists_every_worktree_and_names_the_repo_of_one_under_another_name() {
    let mut app = start(registry_seed());
    link(&mut app, "uuid", &LINKS);
    show(&mut app, 0);
    let there = folder(&app.root, "uuid");
    assert_eq!(border(&app, "header-zed"), Some(palette(true).border));
    assert!(!lit(&app, "header-zed"));
    hover(&mut app.rt, "open-in-zed");
    settle(&mut app.rt);
    assert!(lit(&app, "header-zed"), "the pointer on one half lights the whole edge");
    click(&mut app.rt, "header-zed-menu");
    settle(&mut app.rt);
    assert_eq!(border(&app, "header-zed"), Some(palette(true).accent), "it reads as on while its menu shows");
    let details: Vec<_> = items(&app).into_iter().map(|(_, label, detail)| (label, detail)).collect();
    let of = |label: &str, detail: Option<&str>| (label.to_owned(), detail.map(str::to_owned));
    let want =
        [of("Workspace", Some("root folder")), of("claude-manager", None), of("cm-guard", Some("claude-manager")), of("workbench", None)];
    assert_eq!(details, want);
    assert!(elements(&app.rt).texts_under("menu-section-1").contains(&"WORKTREES"));
    let ([zx, zy, zw, zh], [mx, my, mw, _]) = (rect(&app.rt, "header-zed"), rect(&app.rt, "menu"));
    assert!(my >= zy + zh && (mx + mw - (zx + zw)).abs() < 1.0, "hangs leftward under the control");

    click(&mut app.rt, &item_key(2));
    opened(&mut app, &there.join("worktrees/cm-guard"), 1);

    click(&mut app.rt, "header-zed-menu");
    for step in [Key::Down, Key::Down, Key::Down, Key::Up, Key::Down, Key::Enter] {
        key(&mut app, step);
    }
    opened(&mut app, &there.join("worktrees/workbench"), 2);
    click(&mut app.rt, "header-zed-menu");
    key(&mut app, Key::Enter);
    opened(&mut app, &there, 3);
    click(&mut app.rt, "header-zed-menu");
    escape(&mut app.rt);
    assert!(!has(&app, "menu") && app.rt.state.session().open_menu_kind().is_none());
}

#[test]
fn a_long_menu_scrolls_and_the_keys_reach_its_last_worktree() {
    let mut app = start(registry_seed());
    let dirs: Vec<String> = (1..=21).map(|n| format!("cm-{n}")).collect();
    let links: Vec<(&str, &str)> = dirs.iter().map(|dir| ("cm", dir.as_str())).collect();
    link(&mut app, "uuid", &links);
    show(&mut app, 0);
    click(&mut app.rt, "header-zed-menu");
    for _ in 0..links.len() {
        key(&mut app, Key::Down);
    }
    let ([_, y, _, h], [_, ry, _, rh]) = (rect(&app.rt, "menu-items"), rect(&app.rt, &item_key(21)));
    assert!(h <= ccm_ui::tokens::theme(app.rt.state.session().config(), true).em(ems::MENU_LIST) + 0.5, "capped: {h}");
    assert!(ry >= y - 0.5 && ry + rh <= y + h + 0.5, "the last one is in view");
    key(&mut app, Key::Enter);
    let last = folder(&app.root, "uuid").join("worktrees/cm-21");
    opened(&mut app, &last, 1);
}

#[test]
fn the_menu_keeps_its_highlight_as_worktrees_go_and_goes_with_the_last_one_or_the_session() {
    let mut app = start(registry_seed());
    link(&mut app, "uuid", &LINKS);
    show(&mut app, 0);
    click(&mut app.rt, "header-zed-menu");
    for _ in 0..3 {
        key(&mut app, Key::Down);
    }
    link(&mut app, "uuid", &LINKS[1..]);
    key(&mut app, Key::Enter);
    let there = folder(&app.root, "uuid");
    opened(&mut app, &there.join("worktrees/workbench"), 1);
    click(&mut app.rt, "header-zed-menu");
    for _ in 0..2 {
        key(&mut app, Key::Down);
    }
    link(&mut app, "uuid", &LINKS[1..2]);
    key(&mut app, Key::Enter);
    opened(&mut app, &there, 2);

    click(&mut app.rt, "header-zed-menu");
    link(&mut app, "uuid", &[]);
    assert!(plain(&app) && app.rt.state.session().open_menu_kind().is_none(), "no menu is left without its trigger");
    link(&mut app, "uuid", &LINKS);
    click(&mut app.rt, "header-zed-menu");
    show(&mut app, 4);
    assert!(app.rt.state.session().open_menu_kind().is_none(), "another session's folders are not under the pointer");
}

/// What Find's `in:` knows `name`'s workspace by.
fn found_by(app: &TestApp, name: &str) -> Vec<String> {
    let doc = &app.rt.state.session().data().projects;
    doc.found_by(doc.workspace(&pid(name)).unwrap()).map(|r| r.name.clone()).collect()
}

#[test]
fn a_landed_repo_leaves_the_menu_and_still_finds_the_workspace() {
    let mut app = start(registry_seed());
    link(&mut app, "hooks", &[("cm", "claude-manager"), ("wb", "workbench")]);
    show(&mut app, 21);
    click(&mut app.rt, "header-zed-menu");
    settle(&mut app.rt);
    assert_eq!(items(&app).len(), 3);
    let worktrees = folder(&app.root, "hooks").join("worktrees");
    let land = |app: &mut TestApp, dir: &str, repo: &str| {
        std::fs::remove_dir(worktrees.join(dir)).unwrap();
        edit_entry(app, "hooks", |w| {
            w["repos"].as_array_mut().unwrap().retain(|l| l["dir"] != json!(dir));
            let landed = w["landed_repos"].as_array().cloned().unwrap_or_default();
            w["landed_repos"] = landed.into_iter().chain([json!(pid(repo))]).collect();
        });
        app.settle();
    };
    land(&mut app, "claude-manager", "cm");
    let labels: Vec<String> = items(&app).into_iter().map(|(_, label, _)| label).collect();
    assert_eq!(labels, ["Workspace", "workbench"]);
    land(&mut app, "workbench", "wb");
    assert!(plain(&app) && app.rt.state.session().open_menu_kind().is_none(), "no worktree is left to pick");
    assert_eq!(found_by(&app, "hooks"), ["claude-manager", "workbench"]);
    let row = app.listed("session-21");
    assert!(app.rt.state.session().data().projects.named(&row, "workbench"), "in:workbench finds its sessions");
}

#[test]
fn a_worktree_deleted_outside_ccm_leaves_the_open_menu_and_comes_back_with_its_folder() {
    let mut app = start(registry_seed());
    link(&mut app, "uuid", &LINKS);
    let worktrees = folder(&app.root, "uuid").join("worktrees");
    show(&mut app, 0);
    click(&mut app.rt, "header-zed-menu");
    settle(&mut app.rt);
    let registry = all_stored(&app);
    let until = |app: &mut TestApp, want: &[&str]| {
        let labels = |rt: &rune::Runtime<ccm_ui::WindowShell>| -> Vec<String> {
            rt.state.session().menu_items(Menu::Zed).into_iter().map(|i| i.label).collect()
        };
        app.poll_until("the worktrees on disk", |rt| labels(rt) == want);
        app.settle();
    };
    until(&mut app, &["Workspace", "claude-manager", "cm-guard", "workbench"]);
    std::fs::remove_dir(worktrees.join("workbench")).unwrap();
    until(&mut app, &["Workspace", "claude-manager", "cm-guard"]);
    assert!(has(&app, "menu"), "it stays open on what is left");
    assert_eq!(found_by(&app, "uuid"), ["claude-manager", "workbench"]);
    std::fs::create_dir(worktrees.join("workbench")).unwrap();
    until(&mut app, &["Workspace", "claude-manager", "cm-guard", "workbench"]);
    std::fs::remove_dir_all(&worktrees).unwrap();
    until(&mut app, &["Workspace"]);
    assert!(plain(&app) && app.rt.state.session().open_menu_kind().is_none(), "the menu goes with the last one");
    assert_eq!(all_stored(&app), registry, "nothing wrote the registry");
}

#[test]
fn an_archived_workspace_offers_its_root_alone() {
    let mut app = start(registry_seed());
    for (count, at, name) in [(1, 15, "claims"), (2, 0, "uuid")] {
        if name == "uuid" {
            put_away(&mut app, name);
        }
        show(&mut app, at);
        let links = &app.rt.state.session().data().projects.workspace(&pid(name)).unwrap().repos;
        assert!(!links.is_empty(), "{name} keeps its links to restore them by");
        assert!(plain(&app), "{name}");
        click(&mut app.rt, "open-in-zed");
        let there = folder(&app.root, name);
        opened(&mut app, &there, count);
    }
}

#[test]
fn a_folder_in_no_workspace_and_a_repos_main_copy_open_themselves() {
    let mut app = start(registry_seed());
    let (stray, main) = (app.root.join("scratch/rune-bench"), folder(&app.root, "cm"));
    for (count, at, there) in [(1, 14, stray), (2, 17, main)] {
        show(&mut app, at);
        assert!(plain(&app), "{}", there.display());
        click(&mut app.rt, "open-in-zed");
        opened(&mut app, &there, count);
    }
}

#[test]
fn a_session_with_no_folder_or_on_a_remote_with_no_ssh_destination_has_no_button() {
    let mut app = fleet().start();
    app.settle();
    let fleet = app.fleet.clone().unwrap();
    let local = app.rt.state.session().rows().iter().find(|r| r.machine == MachineId::Local && r.cwd.is_some()).unwrap().id.clone();
    let show = |app: &mut TestApp, id: &SessionId| {
        app.rt.update(|s, _| s.session_mut().select(id));
        app.settle();
        assert!(has(app, "session-header"));
    };
    show(&mut app, &local);
    assert!(plain(&app));
    let mut rows: Vec<_> = app.rt.state.session().rows().iter().filter(|r| r.machine == MachineId::Local).cloned().collect();
    rows.iter_mut().for_each(|r| r.cwd = None);
    fleet.push_local(Event::Sessions(rows));
    app.pump_until("the rows without folders", |rt| rt.state.session().active().is_some_and(|r| r.cwd.is_none()));
    app.settle();
    assert!(!has(&app, "open-in-zed"), "no folder");

    let remote = fleet.session("omarchy", 0);
    show(&mut app, &remote);
    assert!(plain(&app));
    let mut config = app.rt.state.session().config().clone();
    config.device.machines.clear();
    fleet.push_local(Event::Settings(config));
    app.pump_until("no destination", |rt| rt.state.session().data().ssh_target(&fleet.id_of("omarchy")).is_none());
    app.settle();
    assert!(!has(&app, "open-in-zed"), "no SSH destination");
}

#[test]
fn a_new_session_has_the_button_once_it_has_a_folder() {
    let mut app = start(registry_seed());
    let there = folder(&app.root, "rune");
    start_on(&mut app, project("rune"));
    click(&mut app.rt, "new-session");
    let path = there.display().to_string();
    app.pump_until("the start screen", move |rt| rt.state.session().fresh_session() == Some(path.as_str()));
    settle(&mut app.rt);
    assert!(has(&app, "new-session-header") && plain(&app));
    click(&mut app.rt, "open-in-zed");
    opened(&mut app, &there, 1);

    link(&mut app, "rune", &LINKS);
    assert!(has(&app, "header-zed-menu"), "its worktrees too");
    click(&mut app.rt, "header-zed-menu");
    click(&mut app.rt, &item_key(3));
    opened(&mut app, &there.join("worktrees/workbench"), 2);

    new_under(&mut app, in_personal());
    assert!(has(&app, "new-session-header") && has(&app, "start-later"));
    assert!(!has(&app, "open-in-zed"), "its workspace is not made yet");
}

#[test]
fn a_failed_open_says_so_over_the_pane_until_dismissed_or_opened_again() {
    let mut app = start(registry_seed());
    let there = app.root.join("scratch/rune-bench");
    show(&mut app, 14);
    let (_, mut other) = app.second_window(None);
    let fail = |app: &mut TestApp| {
        std::fs::remove_dir_all(&there).unwrap();
        click(&mut app.rt, "open-in-zed");
        app.pump_until("the refusal", |rt| elements(rt).has("zed-error"));
        settle(&mut app.rt);
    };
    fail(&mut app);
    let gone = format!("{} no longer exists", there.display());
    assert_eq!(elements(&app.rt).texts_under("zed-error"), [gone.as_str()]);
    assert!(elements(&app.rt).texts_under("notices").contains(&gone.as_str()) && !has(&app, "load-error"));
    settle(&mut other);
    assert!(elements(&other).has("zed-error"), "said in every window");
    click(&mut app.rt, "zed-error-dismiss");
    settle(&mut app.rt);
    assert!(!has(&app, "zed-error"));
    settle(&mut other);
    assert!(!elements(&other).has("zed-error"), "dismissed in every window");
    put_away(&mut app, "hooks");
    app.settle();
    assert!(!has(&app, "zed-error"), "what the backend says next does not bring it back");

    std::fs::create_dir_all(&there).unwrap();
    fail(&mut app);
    std::fs::create_dir_all(&there).unwrap();
    click(&mut app.rt, "open-in-zed");
    opened(&mut app, &there, 1);
    settle(&mut app.rt);
    assert!(!has(&app, "zed-error"), "an open that works takes the last one's failure away");
}

#[test]
fn a_remote_file_zed_cannot_open_is_copied_and_says_so_once() {
    let mut app = fleet().start();
    app.settle();
    let board = rune::clipboard::memory();
    app.rt.use_clipboard(&board);
    let fleet = app.fleet.clone().unwrap();
    let fail = |error: &str| fleet.push_local(Event::Failed { what: ZED_FAILURE.into(), error: error.into() });
    let id = fleet.session("omarchy", 0);
    app.rt.update(|s, _| s.session_mut().select(&id));
    app.pump_until("the remote transcript", |rt| !rt.state.session().transcript_view().turns().is_empty());
    fail("An earlier one.");
    app.pump_until("the earlier failure", |rt| elements(rt).has("zed-error"));

    app.rt.update(|s, tx| s.session_mut().open_link("src/store.rs:42", tx));
    app.settle();
    assert_eq!(zed_targets(&fleet).len(), 1);
    assert!(!has(&app, "zed-error") && !has(&app, "deep-link"), "the earlier failure is not this open's answer");
    assert_eq!(board.text(), None);

    fail("Zed isn't installed.");
    app.pump_until("the fallback", |rt| rt.state.session().link_refused().is_some());
    app.settle();
    let copied = board.text().map(|t| t.to_string()).unwrap();
    assert!(copied.starts_with("omarchy:/") && copied.ends_with("/src/store.rs"), "{copied}");
    assert_eq!(app.rt.state.session().link_refused(), Some(format!("Zed isn't installed. Copied {copied} instead.").as_str()));
    assert!(!has(&app, "zed-error"), "one notice says it");
}

#[test]
fn a_session_refresh_or_another_failure_leaves_the_failed_open_up() {
    let mut app = fleet().start();
    app.settle();
    let fleet = app.fleet.clone().unwrap();
    let fail = |what: &str, error: &str| fleet.push_local(Event::Failed { what: what.into(), error: error.into() });
    fail(ZED_FAILURE, "Zed isn't installed.");
    fail("delete", "gone");
    app.pump_until("both failures", |rt| elements(rt).has("zed-error") && elements(rt).has("load-error"));
    let rows = app.rt.state.session().rows().iter().filter(|r| r.machine == MachineId::Local).cloned().collect();
    fleet.push_local(Event::Sessions(rows));
    app.pump_until("the fresh list", |rt| !elements(rt).has("load-error"));
    app.settle();
    assert_eq!(elements(&app.rt).texts_under("zed-error"), ["Zed isn't installed."]);
}

#[test]
fn a_remote_files_fallback_leaves_another_windows_failed_open_alone() {
    let mut app = fleet().start();
    app.settle();
    let board = rune::clipboard::memory();
    app.rt.use_clipboard(&board);
    let fleet = app.fleet.clone().unwrap();
    let (remote, local) = (fleet.session("omarchy", 0), app.sid("inbox/login"));
    let gone = app.listed("inbox/login").cwd.unwrap();
    std::fs::remove_dir_all(&gone).ok();
    app.rt.update(|s, _| s.session_mut().select(&remote));
    app.pump_until("the remote transcript", |rt| !rt.state.session().transcript_view().turns().is_empty());
    app.rt.update(|s, tx| s.session_mut().open_link("src/store.rs:42", tx));
    app.settle();
    assert_eq!(zed_targets(&fleet).len(), 1);

    let (_, mut other) = app.second_window(Some(local));
    settle(&mut other);
    click(&mut other, "open-in-zed");
    app.pump_with(&mut [&mut other], "the refusal", |_, others| elements(others[0]).has("zed-error"));
    for _ in 0..2 {
        app.settle();
        settle(&mut other);
    }
    assert_eq!(elements(&other).texts_under("zed-error"), [format!("{gone} no longer exists").as_str()]);
    assert_eq!((app.rt.state.session().link_refused(), board.text()), (None, None), "the file's own open never failed");
}

#[test]
fn an_automations_failed_open_says_so_over_its_page() {
    let mut app = fixture::pinned().start();
    fixture::overview(&mut app, 1);
    let there = fixture::folder(&app.root, 1);
    std::fs::remove_dir_all(&there).unwrap();
    click(&mut app.rt, "automation-zed");
    app.pump_until("the refusal", |rt| elements(rt).has("zed-error"));
    app.settle();
    assert_eq!(elements(&app.rt).texts_under("zed-error"), [format!("{} no longer exists", there.display()).as_str()]);
    let ([_, y, _, h], [_, page, ..]) = (rect(&app.rt, "zed-error"), rect(&app.rt, "automation-overview"));
    assert!(y + h <= page, "over the page: {} and {page}", y + h);
    click(&mut app.rt, "zed-error-dismiss");
    app.settle();
    assert!(!has(&app, "zed-error") && has(&app, "automation-overview"));
}
