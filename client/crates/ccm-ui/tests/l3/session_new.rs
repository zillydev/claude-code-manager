//! "+ Claude ▾": the main part starts a session of the last-picked CLI in the filtered folder (else the newest
//! session's); the ▾ picks the CLI, remembers it in Settings and then lists recent folders, a typed path (a leading `~`
//! expanded) and the folder dialog; `SessionCreated` opens the new session in the window that asked, carrying the tags
//! the list is filtered by.

use std::path::PathBuf;

use ccm_domain::{Provider, SessionId};
use ccm_ui::State;
use rune::{FileDialogKind, Key, Mods, Runtime};

use crate::support::{TALL, TestApp, click, elements, inbox, menu_item, press, settle, stored_meta, stored_settings, type_text};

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
