//! "+ New": the start screen in the folder the project filter names, else the folder popover first, its highlight on
//! Settings' default project (else the newest session's folder), listing recent folders (a picked project's own),
//! every project while none is picked, a typed path (a leading `~` expanded) and the folder dialog; `SessionCreated` opens the new session in the
//! window that asked, carrying the tags the list is filtered by. Each
//! window keeps its own unsent session beside another window's, and an Agy session keeps its pane, box and tags through
//! the rekey its first send brings. A new session's first reply landing while its window has no focus reads unread.

use std::path::PathBuf;

use ccm_domain::{Provider, SessionId};
use ccm_ui::WindowShell;
use ccm_ui::list::ProjectPick;
use rune::{FileDialogKind, Key, Mods, Runtime};

use ccm_ui::state::{Menu, Pick};

use crate::support::{Replay, TALL, TestApp, click, elements, inbox, menu_item, new_session, press, settle, type_text};
use crate::test_app::relocate;

fn app() -> TestApp {
    inbox().size(TALL).start()
}

/// "+ New" under All projects: the folder popover.
fn folders(rt: &mut Runtime<WindowShell>) {
    click(rt, "new-session");
    settle(rt);
    assert_eq!(rt.state.session().open_menu_kind(), Some(Menu::NewSession), "with no folder filtered, the folders first");
}

/// The label of the folder popover's highlighted item.
fn highlighted(rt: &Runtime<WindowShell>) -> Option<String> {
    rt.state.session().menu_items(Menu::NewSession).into_iter().nth(rt.state.session().menu.cursor).map(|i| i.label)
}

/// Frames until a session the list does not hold opens here: the one `SessionCreated` named.
fn created(app: &mut TestApp) -> SessionId {
    let listed = |rt: &Runtime<WindowShell>, id: &SessionId| rt.state.session().rows().iter().any(|r| &r.id == id);
    app.pump_until("the new session", |rt| rt.state.session().active_id().is_some_and(|id| !listed(rt, id)));
    app.rt.state.session().active_id().cloned().unwrap_or_else(|| panic!("no new session"))
}

/// Whether the window shows a session the list does not hold yet.
fn fresh(rt: &Runtime<WindowShell>) -> bool {
    rt.state.session().active_id().is_some_and(|id| !rt.state.session().rows().iter().any(|r| &r.id == id))
}

/// Whether the window draws a new session's pane: its header over its box, never the empty state.
fn new_pane_up(rt: &Runtime<WindowShell>) -> bool {
    let tree = elements(rt);
    tree.has("new-session-header") && tree.has("composer") && !tree.has("empty-state")
}

/// `path` as the app shows it: under the user's home with `~`.
fn shown(rt: &Runtime<WindowShell>, path: &str) -> String {
    let home = rt.state.shared().home().map(str::to_owned);
    ccm_ui::list::paths::abbreviate(path, home.as_deref())
}

/// What the start screen says of the new session: its facts' texts.
fn facts(rt: &Runtime<WindowShell>) -> Vec<String> {
    elements(rt).texts_under("start-facts").into_iter().map(str::to_owned).collect()
}

#[test]
fn a_new_session_answered_after_another_was_opened_leaves_that_one_open() {
    let mut app = app();
    let opened = app.sid("inbox/discovery");
    let cwd = app.listed("inbox/discovery").cwd.unwrap_or_default();
    let open = opened.clone();
    app.rt.update(move |s, _| {
        let s = s.session_mut();
        s.new_session_on(&ccm_domain::MachineId::Local, &cwd);
        s.select(&open);
    });
    app.pump_until("the late answer", |rt| !rt.state.session().data().created.is_empty());
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().active_id(), Some(&opened));
}

#[test]
fn under_a_project_new_opens_the_start_screen_there_carrying_the_filters_tags() {
    let mut app = app();
    let core = shown(&app.rt, &app.listed("inbox/discovery").cwd.unwrap_or_default());
    let rt = &mut app.rt;
    click(rt, "filter-project");
    let item = menu_item(rt, "core");
    click(rt, &item);
    click(rt, "filter-tags");
    let bug = menu_item(rt, "bug");
    click(rt, &bug);
    press(rt, Key::Escape, Mods::default());
    assert_eq!(elements(rt).label_in("filter-controls", "new-session"), Some("New session"));
    assert_eq!(elements(rt).text_in("new-session", "value"), Some("+ New"), "one button, no CLI named");
    click(rt, "new-session");
    assert_eq!(rt.state.session().open_menu_kind(), None, "the filter already names the folder: no folder list");
    let made = created(&mut app);
    let tree = elements(&app.rt);
    assert_eq!(tree.texts_under("new-session-header"), ["core", "New session"], "the folder's name, then the session's");
    assert_eq!(tree.label_in("new-session-header", "provider"), Some("claude"));
    assert!(facts(&app.rt).contains(&core), "the start screen names the folder: {:?}", facts(&app.rt));
    let config = app.config.clone();
    let tagged = move |_: &Runtime<WindowShell>| {
        let doc = ccm_core::persist::MetaStore::new(config.meta_json()).load().map(|s| s.doc).unwrap_or_default();
        doc.sessions.get(made.as_str()).is_some_and(|m| m.tags == ["bug"])
    };
    app.pump_until("the new session's tags", tagged);
}

#[test]
fn under_all_projects_new_offers_the_folders_on_the_default_project() {
    let seed = inbox().size(TALL).settings(|c| c.ui.default_project = "name:docs-site".into());
    let mut app = seed.start();
    let docs = app.listed("inbox/links").cwd.unwrap_or_default();
    app.rt.update(|s, _| s.session_mut().set_project(None));
    folders(&mut app.rt);
    let items = app.rt.state.session().menu_items(Menu::NewSession);
    let at = app.rt.state.session().menu.cursor;
    assert!(at > 0, "not merely the first folder: {:?}", items.iter().map(|i| &i.label).collect::<Vec<_>>());
    assert_eq!(
        items.get(at).map(|i| &i.pick),
        Some(&Pick::Folder(ccm_ui::list::projects::Folder::local(docs.clone()))),
        "Settings' default project, highlighted"
    );
    assert_eq!(items.get(at).map(|i| i.label.as_str()), Some("docs-site"), "on its row under Projects, which reads by name");
    assert!(elements(&app.rt).has(&ccm_ui::state::menus::item_key(at)), "drawn");
    press(&mut app.rt, Key::Enter, Mods::default());
    assert_eq!(app.rt.state.session().open_menu_kind(), None);
    created(&mut app);
    assert_eq!(elements(&app.rt).texts_under("new-session-header"), ["docs-site", "New session"], "Enter starts there");
    assert!(facts(&app.rt).contains(&shown(&app.rt, &docs)), "{:?}", facts(&app.rt));
}

#[test]
fn with_no_default_project_the_newest_sessions_folder_is_highlighted() {
    let mut app = app();
    let newest = app.rt.state.session().visible().next().and_then(|r| r.cwd.clone()).unwrap_or_default();
    folders(&mut app.rt);
    assert_eq!(highlighted(&app.rt), Some(shown(&app.rt, &newest)));
    press(&mut app.rt, Key::Enter, Mods::default());
    created(&mut app);
    assert!(facts(&app.rt).contains(&shown(&app.rt, &newest)), "where the newest ran: {:?}", facts(&app.rt));
}

#[test]
fn the_menu_lists_recent_folders_and_starts_in_a_typed_tilde_path() {
    let mut app = app();
    let mut recent: Vec<String> = Vec::new();
    for cwd in app.rt.state.session().visible().filter_map(|r| r.cwd.as_deref().map(|c| shown(&app.rt, c))) {
        if !recent.contains(&cwd) {
            recent.push(cwd);
        }
    }
    folders(&mut app.rt);
    let Some(menu) = app.rt.state.session().open_menu_kind() else { panic!("no menu") };
    let items: Vec<String> = app.rt.state.session().menu_items(menu).into_iter().map(|i| i.label).collect();
    assert_eq!(items[..3], recent[..3], "the folders the newest sessions ran in");
    assert_eq!(items.last().map(String::as_str), Some("Other folder…"));
    type_text(&mut app.rt, "~/scratch/demo");
    let first = app.rt.state.session().menu_items(menu).into_iter().next().map(|i| i.label);
    assert_eq!(first.as_deref(), Some("Start in ~/scratch/demo"));
    press(&mut app.rt, Key::Enter, Mods::default());
    assert_eq!(app.rt.state.session().open_menu_kind(), None);
    created(&mut app);
    assert_eq!(elements(&app.rt).texts_under("new-session-header"), ["demo", "New session"]);
}

/// The open menu's items under `section`, by label.
fn in_section(rt: &Runtime<WindowShell>, section: &str) -> Vec<String> {
    let Some(menu) = rt.state.session().open_menu_kind() else { panic!("no menu") };
    rt.state.session().menu_items(menu).into_iter().filter(|i| i.section.as_deref() == Some(section)).map(|i| i.label).collect()
}

#[test]
fn with_no_project_picked_the_folder_menu_offers_every_project_and_starts_in_its_folder() {
    let mut app = app();
    let mut projects: Vec<String> = app.rt.state.session().rows().iter().filter(|r| r.cwd.is_some()).map(|r| r.project.clone()).collect();
    projects.sort_by_key(|p| p.to_lowercase());
    projects.dedup();
    folders(&mut app.rt);
    assert_eq!(in_section(&app.rt, "Folders"), projects, "every project by name");
    assert_eq!(elements(&app.rt).text_in("menu-section-0", "section-name"), Some("RECENT"), "under the recent folders");
    let at = in_section(&app.rt, "Recent").len();
    assert_eq!(elements(&app.rt).text_in(&format!("menu-section-{at}"), "section-name"), Some("FOLDERS"));
    let docs = app.listed("inbox/links").cwd.unwrap_or_default();
    let item = app.rt.state.session().menu_items(Menu::NewSession).into_iter().find(|i| i.label == "docs-site");
    assert_eq!(item.and_then(|i| i.help), Some(docs), "its folder the tooltip");
    type_text(&mut app.rt, "docs");
    assert_eq!(in_section(&app.rt, "Folders"), ["docs-site"], "typing narrows the projects by name");
    let item = menu_item(&app.rt, "docs-site");
    click(&mut app.rt, &item);
    created(&mut app);
    assert_eq!(elements(&app.rt).texts_under("new-session-header"), ["docs-site", "New session"]);
}

#[test]
fn a_picked_project_that_names_no_one_folder_lists_only_its_folders_on_its_newest() {
    let seed = inbox().copy(|root, ids| relocate(root, &ids["inbox/store"], &root.join("srv/core")));
    let mut app = seed.size(TALL).settings(|c| c.ui.default_project = "name:docs-site".into()).start();
    let core = ProjectPick::Name("core".into());
    let newest = app
        .rt
        .state
        .session()
        .rows()
        .iter()
        .find(|r| core.admits(r, ccm_domain::backend::projects::Place::Stray, &Default::default()))
        .and_then(|r| r.cwd.clone())
        .unwrap_or_default();
    app.rt.update(|s, _| s.session_mut().set_project(Some(ProjectPick::Name("core".into()))));
    folders(&mut app.rt);
    assert!(in_section(&app.rt, "Folders").is_empty());
    let Some(menu) = app.rt.state.session().open_menu_kind() else { panic!("no menu") };
    let items = app.rt.state.session().menu_items(menu);
    assert!(items.iter().all(|i| i.section.is_none()), "nor a header over the recent folders");
    let core_folders = |f: &String| {
        app.rt
            .state
            .session()
            .rows()
            .iter()
            .any(|r| core.admits(r, ccm_domain::backend::projects::Place::Stray, &Default::default()) && r.cwd.as_ref() == Some(f))
    };
    let folders: Vec<&String> = items.iter().filter_map(|i| if let Pick::Folder(f) = &i.pick { Some(&f.path) } else { None }).collect();
    assert!(folders.len() > 1 && folders.iter().all(|f| core_folders(f)), "core's folders alone: {folders:?}");
    assert_eq!(highlighted(&app.rt), Some(shown(&app.rt, &newest)), "core's newest, never Settings' default project");
}

#[test]
fn a_path_under_another_users_home_is_never_offered_or_started() {
    let mut app = app();
    folders(&mut app.rt);
    type_text(&mut app.rt, "~bob/code");
    let Some(menu) = app.rt.state.session().open_menu_kind() else { panic!("no menu") };
    let labels: Vec<String> = app.rt.state.session().menu_items(menu).into_iter().map(|i| i.label).collect();
    assert!(!labels.iter().any(|l| l.starts_with("Start in")), "{labels:?}");
    app.rt.update(|s, _| s.session_mut().new_session("~bob/code"));
    app.rt.update(|s, _| s.session_mut().new_session("code/web"));
    app.rt.frame(0.0);
    assert_eq!(app.rt.state.session().active_id(), None, "a folder that is not absolute starts nothing");
}

#[test]
fn a_recent_folder_starts_a_session_there() {
    let mut app = app();
    let docs = shown(&app.rt, &app.listed("inbox/links").cwd.unwrap_or_default());
    folders(&mut app.rt);
    let item = menu_item(&app.rt, &docs);
    click(&mut app.rt, &item);
    created(&mut app);
    assert_eq!(elements(&app.rt).texts_under("new-session-header"), ["docs-site", "New session"]);
}

#[test]
fn other_folder_asks_the_folder_dialog_and_starts_in_what_it_answers() {
    let mut app = app();
    let elsewhere = app.root.join("elsewhere");
    folders(&mut app.rt);
    let other = menu_item(&app.rt, "Other folder…");
    click(&mut app.rt, &other);
    assert_eq!(app.rt.file_dialog().map(|(kind, _)| kind), Some(FileDialogKind::Folder));
    app.rt.resolve_file_dialog(Some(PathBuf::from(&elsewhere))).unwrap_or_else(|e| panic!("{e}"));
    created(&mut app);
    let want = shown(&app.rt, &elsewhere.display().to_string());
    assert!(facts(&app.rt).contains(&want), "{want} in {:?}", facts(&app.rt));
}

#[test]
fn an_agy_first_send_follows_agys_own_id_with_the_pane_and_box_up_before_any_list_holds_it() {
    let seed = inbox().size(TALL).settings(|c| c.ui.default_new_provider = Provider::Agy);
    let mut app = seed.replay_agy(Replay::new("agy-wire/acp-session")).start();
    new_session(&mut app.rt);
    let minted = created(&mut app);
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "hi");
    press(&mut app.rt, Key::Enter, Mods::default());
    app.pump_until("agy's own id", |rt| rt.state.session().active_id().is_some_and(|id| *id != minted));
    assert!(fresh(&app.rt), "no list holds agy's id yet");
    assert!(new_pane_up(&app.rt), "the pane and box stay up through the rekey: {:?}", elements(&app.rt).texts_under("main"));
    assert_eq!(elements(&app.rt).label_in("new-session-header", "provider"), Some("agy"));
}

#[test]
fn two_windows_each_keep_the_unsent_session_they_started() {
    let mut app = app();
    let (_, mut other) = app.second_window(None);
    new_session(&mut app.rt);
    app.pump_until("the first window's new session", fresh);
    let first = app.rt.state.session().active_id().cloned();
    new_session(&mut other);
    app.pump_with(&mut [&mut other], "the second window's new session", |_, others| fresh(others[0]));
    assert_eq!(app.rt.state.session().active_id(), first.as_ref(), "the first window still shows its own");
    assert_ne!(other.state.session().active_id(), first.as_ref());
    for rt in [&app.rt, &other] {
        assert!(new_pane_up(rt), "a session started in another window leaves this one's up");
    }

    // Input frames can deliver a reply. Hold both until the two requests are outstanding together.
    let ask = |rt: &Runtime<WindowShell>| {
        rt.state.session().active_id().and_then(|id| rt.state.session().data().created.get(id)).map(|made| made.ask)
    };
    let before = ask(&app.rt).unwrap().max(ask(&other).unwrap());
    app.rt.state.shared().hold_events_for_test(true);
    new_session(&mut app.rt);
    new_session(&mut other);
    app.rt.state.shared().hold_events_for_test(false);
    let moved = |rt: &Runtime<WindowShell>| ask(rt).is_some_and(|n| n > before);
    app.pump_with(&mut [&mut other], "both new sessions", |rt, others| moved(rt) && moved(others[0]));
    app.quiet();
    other.frame(0.0);
    // Ask numbers increase across windows, even when the replies arrive out of order.
    let (mine, theirs) = (ask(&app.rt).unwrap(), ask(&other).unwrap());
    assert!(before < mine && mine < theirs, "each window opens its own new session: {before} < {mine} < {theirs}");
    for rt in [&app.rt, &other] {
        assert!(new_pane_up(rt));
    }
}

/// Picks the filter tag `name`, so a new session takes it.
fn filter_by_tag(rt: &mut Runtime<WindowShell>, name: &str) {
    click(rt, "filter-tags");
    let item = menu_item(rt, name);
    click(rt, &item);
    press(rt, Key::Escape, Mods::default());
}

#[test]
fn an_agy_session_keeps_the_filters_tags_through_the_rekey_its_first_send_brings() {
    let seed = inbox().size(TALL).settings(|c| c.ui.default_new_provider = Provider::Agy);
    let mut app = seed.replay_agy(Replay::new("agy-wire/acp-session")).start();
    filter_by_tag(&mut app.rt, "bug");
    new_session(&mut app.rt);
    let minted = created(&mut app);
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "hi");
    press(&mut app.rt, Key::Enter, Mods::default());
    app.pump_until("agy's own id", |rt| rt.state.session().active_id().is_some_and(|id| *id != minted));
    let agys = app.rt.state.session().active_id().cloned().unwrap_or_else(|| panic!("no session"));
    let config = app.config.clone();
    let (to, from) = (agys.clone(), minted.clone());
    app.pump_until("the tags stored under agy's id", move |_| {
        let doc = ccm_core::persist::MetaStore::new(config.meta_json()).load().map(|s| s.doc).unwrap_or_default();
        doc.sessions.get(to.as_str()).is_some_and(|m| m.tags == ["bug"]) && !doc.sessions.contains_key(from.as_str())
    });
    let shown = app.rt.state.session().data().meta.sessions.get(agys.as_str()).map(|m| m.tags.clone());
    assert_eq!(shown, Some(vec!["bug".to_owned()]), "every window's copy follows too, so the filter keeps admitting it");
}

#[test]
fn a_new_sessions_first_reply_landing_while_its_window_has_no_focus_reads_unread() {
    let mut app = inbox().copied().size(TALL).start();
    new_session(&mut app.rt);
    let made = created(&mut app);
    let cwd = app.rt.state.session().fresh_session().map(str::to_owned).unwrap_or_else(|| panic!("not a new session"));
    app.advance_clock(1_000);
    app.rt.window_focus(false);
    app.land_first_turn(&made, &cwd);
    let unread = |rt: &Runtime<WindowShell>| rt.state.session().data().row(&made).is_some_and(|r| rt.state.session().data().unread(r));
    assert!(unread(&app.rt), "the first reply landed on another Space, so nobody has read it");
    app.rt.window_focus(true);
    app.rt.frame(0.0);
    assert!(!unread(&app.rt), "read once its window has focus");
}
