//! "+ Claude ▾": the main part starts a session of the last-picked CLI in the filtered folder (else the newest
//! session's); the ▾ picks the CLI, remembers it in Settings and then starts it in the filtered folder, else lists
//! recent folders, every project while none is picked, a typed path (a leading `~` expanded) and the folder dialog;
//! `SessionCreated` opens the new session in the window that asked, carrying the tags the list is filtered by. Each
//! window keeps its own unsent session beside another window's, and an Agy session keeps its pane, box and tags through
//! the rekey its first send brings. A new session's first reply landing while its window has no focus reads unread.

use std::path::PathBuf;

use ccm_domain::{Provider, SessionId};
use ccm_ui::State;
use ccm_ui::list::ProjectPick;
use rune::{FileDialogKind, Key, Mods, Runtime};

use crate::support::{Replay, TALL, TestApp, click, elements, inbox, menu_item, press, settle, stored_meta, stored_settings, type_text};
use crate::test_app::relocate;

fn app() -> TestApp {
    inbox().size(TALL).start()
}

fn folders_for(rt: &mut Runtime<State>, name: &str) {
    click(rt, "new-session-menu");
    let item = menu_item(rt, &format!("New {name} session…"));
    click(rt, &item);
    settle(rt);
}

/// Frames until a session the list does not hold opens here: the one `SessionCreated` named.
fn created(app: &mut TestApp) -> SessionId {
    let listed = |rt: &Runtime<State>, id: &SessionId| rt.state.rows().iter().any(|r| &r.id == id);
    app.pump_until("the new session", |rt| rt.state.active_id().is_some_and(|id| !listed(rt, id)));
    app.rt.state.active_id().cloned().unwrap_or_else(|| panic!("no new session"))
}

/// Whether the window shows a session the list does not hold yet.
fn fresh(rt: &Runtime<State>) -> bool {
    rt.state.active_id().is_some_and(|id| !rt.state.rows().iter().any(|r| &r.id == id))
}

/// Whether the window draws a new session's pane: its header over its box, never the empty state.
fn new_pane_up(rt: &Runtime<State>) -> bool {
    let tree = elements(rt);
    tree.has("new-session-header") && tree.has("composer") && !tree.has("empty-state")
}

/// `path` as the app shows it: under the user's home with `~`.
fn shown(rt: &Runtime<State>, path: &str) -> String {
    let home = rt.state.shared().home().map(str::to_owned);
    ccm_ui::list::paths::abbreviate(path, home.as_deref())
}

/// What the start screen says of the new session: its facts' texts.
fn facts(rt: &Runtime<State>) -> Vec<String> {
    elements(rt).texts_under("start-facts").into_iter().map(str::to_owned).collect()
}

#[test]
fn the_main_part_starts_in_the_filtered_folder_and_the_new_session_opens_with_the_filters_tags() {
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
    assert_eq!(elements(rt).label_in("filter-controls", "new-session"), Some("New Claude session"), "Claude by default");
    click(rt, "new-session");
    let made = created(&mut app);
    let tree = elements(&app.rt);
    assert_eq!(tree.texts_under("new-session-header"), ["core", "New session"], "the folder's name, then the session's");
    assert_eq!(tree.label_in("new-session-header", "provider"), Some("claude"));
    assert!(facts(&app.rt).contains(&core), "the start screen names the folder: {:?}", facts(&app.rt));
    let config = app.config.clone();
    let tagged = move |_: &Runtime<State>| {
        let doc = ccm_core::persist::MetaStore::new(config.meta_json()).load().map(|s| s.doc).unwrap_or_default();
        doc.sessions.get(made.as_str()).is_some_and(|m| m.tags == ["bug"])
    };
    app.pump_until("the new session's tags", tagged);
}

#[test]
fn the_chevron_picks_the_cli_the_main_part_starts_and_settings_remember_it() {
    let mut app = app();
    let newest = app.rt.state.visible().next().and_then(|r| r.cwd.clone()).unwrap_or_default();
    let newest = shown(&app.rt, &newest);
    folders_for(&mut app.rt, "Agy");
    assert_eq!(app.rt.state.open_menu_kind(), Some(ccm_ui::state::Menu::NewSession(Provider::Agy)), "its folders follow");
    press(&mut app.rt, Key::Escape, Mods::default());
    assert_eq!(app.rt.state.config().ui.default_new_provider, Provider::Agy);
    let config = app.config.clone();
    app.pump_until("the saved pick", move |_| {
        ccm_core::persist::ConfigStore::new(config.config_json()).load().ui.default_new_provider == Provider::Agy
    });
    assert_eq!(elements(&app.rt).text_in("new-session", "value"), Some("+ Agy"));
    click(&mut app.rt, "new-session");
    let made = created(&mut app);
    assert_eq!(elements(&app.rt).label_in("new-session-header", "provider"), Some("agy"));
    assert!(facts(&app.rt).contains(&newest), "with no folder filtered, where the newest ran: {:?}", facts(&app.rt));
    assert!(!stored_meta(&app).sessions.contains_key(made.as_str()), "no tags to carry");
    assert_eq!(stored_settings(&app).ui.default_new_provider, Provider::Agy);
}

#[test]
fn with_a_folder_filtered_the_chevron_starts_the_picked_cli_there_without_the_folder_list() {
    let mut app = app();
    let core = shown(&app.rt, &app.listed("inbox/discovery").cwd.unwrap_or_default());
    let rt = &mut app.rt;
    click(rt, "filter-project");
    let item = menu_item(rt, "core");
    click(rt, &item);
    click(rt, "new-session-menu");
    let agy = menu_item(rt, "New Agy session");
    click(rt, &agy);
    settle(rt);
    assert_eq!(rt.state.open_menu_kind(), None, "the filter already names the folder: no folder list");
    created(&mut app);
    assert_eq!(elements(&app.rt).label_in("new-session-header", "provider"), Some("agy"));
    assert!(facts(&app.rt).contains(&core), "in the filtered folder: {:?}", facts(&app.rt));
    assert_eq!(app.rt.state.config().ui.default_new_provider, Provider::Agy, "and remembered for the main part");
}

#[test]
fn the_menu_lists_recent_folders_and_starts_in_a_typed_tilde_path() {
    let mut app = app();
    let mut recent: Vec<String> = Vec::new();
    for cwd in app.rt.state.visible().filter_map(|r| r.cwd.as_deref().map(|c| shown(&app.rt, c))) {
        if !recent.contains(&cwd) {
            recent.push(cwd);
        }
    }
    folders_for(&mut app.rt, "Claude");
    let Some(menu) = app.rt.state.open_menu_kind() else { panic!("no menu") };
    let items: Vec<String> = app.rt.state.menu_items(menu).into_iter().map(|i| i.label).collect();
    assert_eq!(items[..3], recent[..3], "the folders the newest sessions ran in");
    assert_eq!(items.last().map(String::as_str), Some("Other folder…"));
    type_text(&mut app.rt, "~/scratch/demo");
    let first = app.rt.state.menu_items(menu).into_iter().next().map(|i| i.label);
    assert_eq!(first.as_deref(), Some("Start in ~/scratch/demo"));
    press(&mut app.rt, Key::Enter, Mods::default());
    assert_eq!(app.rt.state.open_menu_kind(), None);
    created(&mut app);
    assert_eq!(elements(&app.rt).texts_under("new-session-header"), ["demo", "New session"]);
}

/// The open menu's items under `section`, by label.
fn in_section(rt: &Runtime<State>, section: &str) -> Vec<String> {
    let Some(menu) = rt.state.open_menu_kind() else { panic!("no menu") };
    rt.state.menu_items(menu).into_iter().filter(|i| i.section.as_deref() == Some(section)).map(|i| i.label).collect()
}

#[test]
fn with_no_project_picked_the_folder_menu_offers_every_project_and_starts_in_its_folder() {
    let mut app = app();
    let mut projects: Vec<String> = app.rt.state.rows().iter().filter(|r| r.cwd.is_some()).map(|r| r.project.clone()).collect();
    projects.sort_by_key(|p| p.to_lowercase());
    projects.dedup();
    folders_for(&mut app.rt, "Claude");
    assert_eq!(in_section(&app.rt, "Projects"), projects, "every project by name");
    assert_eq!(elements(&app.rt).text_in("menu-section-0", "section-name"), Some("RECENT"), "under the recent folders");
    let at = in_section(&app.rt, "Recent").len();
    assert_eq!(elements(&app.rt).text_in(&format!("menu-section-{at}"), "section-name"), Some("PROJECTS"));
    let docs = app.listed("inbox/links").cwd.unwrap_or_default();
    let item = app.rt.state.menu_items(ccm_ui::state::Menu::NewSession(Provider::Claude)).into_iter().find(|i| i.label == "docs-site");
    assert_eq!(item.and_then(|i| i.help), Some(docs), "its folder the tooltip");
    type_text(&mut app.rt, "docs");
    assert_eq!(in_section(&app.rt, "Projects"), ["docs-site"], "typing narrows the projects by name");
    let item = menu_item(&app.rt, "docs-site");
    click(&mut app.rt, &item);
    created(&mut app);
    assert_eq!(elements(&app.rt).texts_under("new-session-header"), ["docs-site", "New session"]);
}

#[test]
fn a_picked_project_that_names_no_one_folder_leaves_the_folder_menu_without_projects() {
    let mut app = inbox().copy(|root, ids| relocate(root, &ids["inbox/store"], &root.join("srv/core"))).size(TALL).start();
    app.rt.update(|s, _| s.set_project(Some(ProjectPick::Name("core".into()))));
    folders_for(&mut app.rt, "Claude");
    assert!(in_section(&app.rt, "Projects").is_empty());
    let Some(menu) = app.rt.state.open_menu_kind() else { panic!("no menu") };
    assert!(app.rt.state.menu_items(menu).iter().all(|i| i.section.is_none()), "nor a header over the recent folders");
}

#[test]
fn a_path_under_another_users_home_is_never_offered_or_started() {
    let mut app = app();
    folders_for(&mut app.rt, "Claude");
    type_text(&mut app.rt, "~bob/code");
    let Some(menu) = app.rt.state.open_menu_kind() else { panic!("no menu") };
    let labels: Vec<String> = app.rt.state.menu_items(menu).into_iter().map(|i| i.label).collect();
    assert!(!labels.iter().any(|l| l.starts_with("Start in")), "{labels:?}");
    app.rt.update(|s, _| s.new_session(Provider::Claude, "~bob/code"));
    app.rt.update(|s, _| s.new_session(Provider::Claude, "code/web"));
    app.rt.frame(0.0);
    assert_eq!(app.rt.state.active_id(), None, "a folder that is not absolute starts nothing");
}

#[test]
fn a_recent_folder_starts_a_session_there() {
    let mut app = app();
    let docs = shown(&app.rt, &app.listed("inbox/links").cwd.unwrap_or_default());
    folders_for(&mut app.rt, "Agy");
    let item = menu_item(&app.rt, &docs);
    click(&mut app.rt, &item);
    created(&mut app);
    assert_eq!(elements(&app.rt).texts_under("new-session-header"), ["docs-site", "New session"]);
    assert_eq!(elements(&app.rt).label_in("new-session-header", "provider"), Some("agy"));
}

#[test]
fn other_folder_asks_the_folder_dialog_and_starts_in_what_it_answers() {
    let mut app = app();
    let elsewhere = app.root.join("elsewhere");
    folders_for(&mut app.rt, "Claude");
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
    click(&mut app.rt, "new-session");
    let minted = created(&mut app);
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "hi");
    press(&mut app.rt, Key::Enter, Mods::default());
    app.pump_until("agy's own id", |rt| rt.state.active_id().is_some_and(|id| *id != minted));
    assert!(fresh(&app.rt), "no list holds agy's id yet");
    assert!(new_pane_up(&app.rt), "the pane and box stay up through the rekey: {:?}", elements(&app.rt).texts_under("main"));
    assert_eq!(elements(&app.rt).label_in("new-session-header", "provider"), Some("agy"));
}

#[test]
fn two_windows_each_keep_the_unsent_session_they_started() {
    let mut app = app();
    let (_, mut other) = app.second_window(None);
    click(&mut app.rt, "new-session");
    app.pump_until("the first window's new session", fresh);
    let first = app.rt.state.active_id().cloned();
    click(&mut other, "new-session");
    app.pump_with(&mut [&mut other], "the second window's new session", |_, others| fresh(others[0]));
    assert_eq!(app.rt.state.active_id(), first.as_ref(), "the first window still shows its own");
    assert_ne!(other.state.active_id(), first.as_ref());
    for rt in [&app.rt, &other] {
        assert!(new_pane_up(rt), "a session started in another window leaves this one's up");
    }

    // Both ask at once, for the same CLI in the same folder: each opens the session its own ask made.
    click(&mut app.rt, "new-session");
    click(&mut other, "new-session");
    let (was_mine, was_theirs) = (app.rt.state.active_id().cloned(), other.state.active_id().cloned());
    let moved = |rt: &Runtime<State>, was: &Option<SessionId>| fresh(rt) && rt.state.active_id() != was.as_ref();
    app.pump_with(&mut [&mut other], "both new sessions", |rt, others| moved(rt, &was_mine) && moved(others[0], &was_theirs));
    app.quiet();
    other.frame(0.0);
    assert_ne!(app.rt.state.active_id(), other.state.active_id(), "each window opens the session it asked for");
    for rt in [&app.rt, &other] {
        assert!(new_pane_up(rt));
    }
}

/// Picks the filter tag `name`, so a new session takes it.
fn filter_by_tag(rt: &mut Runtime<State>, name: &str) {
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
    click(&mut app.rt, "new-session");
    let minted = created(&mut app);
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "hi");
    press(&mut app.rt, Key::Enter, Mods::default());
    app.pump_until("agy's own id", |rt| rt.state.active_id().is_some_and(|id| *id != minted));
    let agys = app.rt.state.active_id().cloned().unwrap_or_else(|| panic!("no session"));
    let config = app.config.clone();
    let (to, from) = (agys.clone(), minted.clone());
    app.pump_until("the tags stored under agy's id", move |_| {
        let doc = ccm_core::persist::MetaStore::new(config.meta_json()).load().map(|s| s.doc).unwrap_or_default();
        doc.sessions.get(to.as_str()).is_some_and(|m| m.tags == ["bug"]) && !doc.sessions.contains_key(from.as_str())
    });
    let shown = app.rt.state.data().meta.sessions.get(agys.as_str()).map(|m| m.tags.clone());
    assert_eq!(shown, Some(vec!["bug".to_owned()]), "every window's copy follows too, so the filter keeps admitting it");
}

#[test]
fn a_new_sessions_first_reply_landing_while_its_window_has_no_focus_reads_unread() {
    let mut app = inbox().copied().size(TALL).start();
    click(&mut app.rt, "new-session");
    let made = created(&mut app);
    let cwd = app.rt.state.fresh_session().map(|(_, cwd)| cwd.to_owned()).unwrap_or_else(|| panic!("not a new session"));
    app.advance_clock(1_000);
    app.rt.window_focus(false);
    app.land_first_turn(&made, &cwd);
    let unread = |rt: &Runtime<State>| rt.state.data().row(&made).is_some_and(|r| rt.state.data().unread(r));
    assert!(unread(&app.rt), "the first reply landed on another Space, so nobody has read it");
    app.rt.window_focus(true);
    app.rt.frame(0.0);
    assert!(!unread(&app.rt), "read once its window has focus");
}
