//! "+ Claude ▾": the main part starts a session of the last-picked CLI in the filtered folder (else the newest
//! session's); the ▾ picks the CLI, remembers it in Settings and then lists recent folders, a typed path (a leading `~`
//! expanded) and the folder dialog; `SessionCreated` opens the new session in the window that asked, carrying the tags
//! the list is filtered by.

use std::path::PathBuf;
use std::sync::Arc;

use ccm_core::{Command, FakeBackend};
use ccm_domain::backend::MetaCommand;
use ccm_domain::{Provider, SessionId};
use rune::{FileDialogKind, Key, Mods};

use crate::support::{TALL, click, data, elements, menu_item, press, runtime_with, sent, settle, type_text};

fn inbox() -> (Arc<FakeBackend>, rune::Runtime<ccm_ui::State>) {
    let backend = Arc::new(FakeBackend::from_data(data("inbox")));
    let rt = runtime_with(Arc::clone(&backend), TALL, true);
    (backend, rt)
}

/// The ▾'s CLI `name` ("Claude", "Agy"), which opens its folders once the CLI menu has left.
fn folders_for(rt: &mut rune::Runtime<ccm_ui::State>, name: &str) {
    click(rt, "new-session-menu");
    let item = menu_item(rt, &format!("New {name} session…"));
    click(rt, &item);
    settle(rt);
}

fn news(backend: &FakeBackend) -> Vec<(Provider, String)> {
    sent(backend, |c| match c {
        Command::NewSession { provider, cwd } => Some((provider, cwd)),
        _ => None,
    })
}

#[test]
fn the_main_part_starts_in_the_filtered_folder_and_the_new_session_opens_with_the_filters_tags() {
    let (backend, mut rt) = inbox();
    click(&mut rt, "filter-project");
    let core = menu_item(&rt, "core");
    click(&mut rt, &core);
    click(&mut rt, "filter-tags");
    let bug = menu_item(&rt, "bug");
    click(&mut rt, &bug);
    press(&mut rt, Key::Escape, Mods::default());
    assert_eq!(elements(&rt).label_in("filter-controls", "new-session"), Some("New Claude session"), "Claude by default");
    click(&mut rt, "new-session");
    assert_eq!(news(&backend), [(Provider::Claude, "/fake/code/core".to_owned())]);
    rt.frame(0.0);
    let Some(created) = rt.state.active_id().cloned() else { panic!("the new session did not open") };
    assert!(rt.state.rows().iter().all(|r| r.id != created), "not listed before its first prompt");
    let tree = elements(&rt);
    assert_eq!(tree.texts_under("new-session-header"), ["core", "New session"], "the folder's name, then the session's");
    assert_eq!(tree.label_in("new-session-header", "provider"), Some("claude"));
    assert!(tree.texts_under("start-facts").contains(&"/fake/code/core"), "the start screen names the folder");
    let tagged = sent(&backend, |c| match c {
        Command::Meta(MetaCommand::SetTags { session, tags }) => Some((session, tags)),
        _ => None,
    });
    assert_eq!(tagged, [(created, vec!["bug".to_owned()])]);
}

#[test]
fn the_chevron_picks_the_cli_the_main_part_starts_and_settings_remember_it() {
    let (backend, mut rt) = inbox();
    folders_for(&mut rt, "Agy");
    assert_eq!(rt.state.open_menu_kind(), Some(ccm_ui::state::Menu::NewSession(Provider::Agy)), "its folders follow");
    press(&mut rt, Key::Escape, Mods::default());
    assert_eq!(rt.state.config().ui.default_new_provider, Provider::Agy);
    assert!(sent(&backend, |c| matches!(c, Command::SaveSettings(_)).then_some(())).len() == 1, "saved once");
    let tree = elements(&rt);
    assert_eq!(tree.text_in("new-session", "value"), Some("+ Agy"));
    click(&mut rt, "new-session");
    let newest = rt.state.rows().first().and_then(|r| r.cwd.clone());
    assert_eq!(news(&backend), [(Provider::Agy, newest.unwrap_or_default())], "with no folder filtered, where the newest ran");
    assert!(sent(&backend, |c| matches!(c, Command::Meta(MetaCommand::SetTags { .. })).then_some(())).is_empty());
}

#[test]
fn the_menu_lists_recent_folders_and_starts_in_a_typed_tilde_path() {
    let (backend, mut rt) = inbox();
    folders_for(&mut rt, "Claude");
    let Some(menu) = rt.state.open_menu_kind() else { panic!("no menu") };
    let items: Vec<String> = rt.state.menu_items(menu).into_iter().map(|i| i.label).collect();
    let mut folders = items[..3].to_vec();
    folders.sort();
    assert_eq!(folders, ["/fake/code/core", "/fake/code/docs-site", "/fake/code/web-app"]);
    assert_eq!(items.last().map(String::as_str), Some("Other folder…"));
    type_text(&mut rt, "~/scratch/demo");
    let Some(home) = std::env::home_dir() else { panic!("no home folder") };
    let first = rt.state.menu_items(menu).into_iter().next().map(|i| i.label);
    assert_eq!(first.as_deref(), Some("Start in ~/scratch/demo"));
    press(&mut rt, Key::Enter, Mods::default());
    assert_eq!(news(&backend), [(Provider::Claude, format!("{}/scratch/demo", home.display()))]);
    assert_eq!(rt.state.open_menu_kind(), None);
}

#[test]
fn a_path_under_another_users_home_is_never_offered_or_started() {
    let (backend, mut rt) = inbox();
    folders_for(&mut rt, "Claude");
    type_text(&mut rt, "~bob/code");
    let Some(menu) = rt.state.open_menu_kind() else { panic!("no menu") };
    let labels: Vec<String> = rt.state.menu_items(menu).into_iter().map(|i| i.label).collect();
    assert!(!labels.iter().any(|l| l.starts_with("Start in")), "{labels:?}");
    rt.update(|s, _| s.new_session(Provider::Claude, "~bob/code"));
    rt.update(|s, _| s.new_session(Provider::Claude, "code/web"));
    assert!(news(&backend).is_empty(), "a folder that is not absolute starts nothing");
}

#[test]
fn a_recent_folder_starts_a_session_there() {
    let (backend, mut rt) = inbox();
    folders_for(&mut rt, "Agy");
    let docs = menu_item(&rt, "/fake/code/docs-site");
    click(&mut rt, &docs);
    assert_eq!(news(&backend), [(Provider::Agy, "/fake/code/docs-site".to_owned())]);
}

#[test]
fn other_folder_asks_the_folder_dialog_and_starts_in_what_it_answers() {
    let (backend, mut rt) = inbox();
    folders_for(&mut rt, "Claude");
    let other = menu_item(&rt, "Other folder…");
    click(&mut rt, &other);
    assert_eq!(rt.file_dialog().map(|(kind, _)| kind), Some(FileDialogKind::Folder));
    rt.resolve_file_dialog(Some(PathBuf::from("/fake/code/elsewhere"))).unwrap_or_else(|e| panic!("{e}"));
    rt.frame(0.0);
    rt.frame(0.0);
    assert_eq!(news(&backend), [(Provider::Claude, "/fake/code/elsewhere".to_owned())]);
    let opened: Option<&SessionId> = rt.state.active_id();
    assert!(opened.is_some(), "SessionCreated opened it");
}
