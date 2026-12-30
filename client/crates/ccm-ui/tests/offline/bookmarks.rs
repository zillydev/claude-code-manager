//! The Bookmarks tab (⌘2) over `inbox`'s bookmarks: grouped by session with previews read from the session files and
//! drawn as they arrive, kept across tab switches, a bookmark toggled anywhere showing (or leaving) at once and one the
//! file lacks saying so, a click opening the session at the message with the pane staying, and the empty state. The
//! window's load-error notice sits a gap under its top.

use ccm_core::Command;
use ccm_domain::backend::MetaCommand;
use ccm_ui::WindowShell;
use ccm_ui::state::{Preview, Tab};
use rune::Runtime;

use rune::{Key, Mods};

use crate::support::{Seed, TALL, TestApp, click, cmd, elements, inbox, press, prompt, rect, reply, right_click, said, type_text};

/// The groups on screen, top to bottom, by their session ids.
fn groups(rt: &Runtime<WindowShell>) -> Vec<String> {
    let mut found: Vec<(f32, String)> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| Some((e.rect[1], e.key?.strip_prefix("bookmarks:")?.to_owned())))
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|(_, id)| id).collect()
}

fn snippet(rt: &Runtime<WindowShell>, message: &str) -> Option<String> {
    elements(rt).text_in(&format!("bookmark:{message}"), "snippet").map(str::to_owned)
}

/// ⌘2, then frames until `message`'s preview is drawn as `ready` says.
fn shown(app: &mut TestApp, message: &str, ready: impl Fn(&str) -> bool) {
    app.pump_until(&format!("{message}'s preview"), |rt| snippet(rt, message).is_some_and(|s| ready(&s)));
}

fn toggle(app: &TestApp, name: &str, message: String) {
    app.rt.state.shared().send(Command::Meta(MetaCommand::ToggleBookmark { session: app.sid(name), message }));
}

#[test]
fn bookmarks_group_by_session_and_their_previews_arrive_and_stay() {
    let mut app = inbox().size(TALL).start();
    cmd(&mut app.rt, '2');
    let (store_prompt, store_reply, cache) = (prompt("inbox/store", 0), reply("inbox/store", 0), reply("inbox/discovery", 0));
    shown(&mut app, &cache, |s| s.starts_with("It caches each session file"));
    shown(&mut app, &store_prompt, |s| s == said("inbox/store", &store_prompt));
    let tree = elements(&app.rt);
    assert_eq!(tree.text("bookmarks-summary"), Some("3 bookmarks in 2 sessions"));
    assert_eq!(groups(&app.rt), [app.id("inbox/store"), app.id("inbox/discovery")], "most recently changed first");
    let first = format!("bookmarks:{}", app.id("inbox/store"));
    assert_eq!(tree.text_in(&first, "name"), Some(said("inbox/store", &store_prompt).as_str()), "named by its prompt");
    assert_eq!(tree.text_in(&first, "project"), Some("core"));
    assert_eq!(tree.label_in(&first, "provider"), Some("claude"));
    let card = format!("bookmark:{cache}");
    let label = tree.label(&card).unwrap_or_default();
    assert_eq!(label, "Assistant: It caches each session file's parsed head, keyed by file pa…", "a reply's card names its writer");
    let prompt_label = tree.label(&format!("bookmark:{store_prompt}")).unwrap_or_default();
    assert!(prompt_label.starts_with("You: "), "a prompt's card names the reader: {prompt_label}");
    assert!(snippet(&app.rt, &store_reply).is_some_and(|s| s.starts_with("Split it by responsibility")));
    assert_eq!(tree.text_in(&first, "count"), Some("· 2"), "its two bookmarks");
    let time = tree.text_in(&card, "time").map(str::to_owned).unwrap_or_default();
    assert!(time.ends_with("AM") || time.ends_with("PM"), "the message's time, as Oct 20, 07:19 PM: {time}");
    cmd(&mut app.rt, '1');
    cmd(&mut app.rt, '2');
    assert!(snippet(&app.rt, &cache).is_some_and(|s| s.starts_with("It caches")), "kept across tab switches, drawn at once");
}

#[test]
fn a_bookmark_toggled_anywhere_shows_and_leaves_at_once() {
    let mut app = inbox().size(TALL).start();
    cmd(&mut app.rt, '2');
    let login = reply("inbox/login", 0);
    toggle(&app, "inbox/login", login.clone());
    shown(&mut app, &login, |s| s.starts_with("Usually because the test depends on timing"));
    assert_eq!(groups(&app.rt), [app.id("inbox/store"), app.id("inbox/discovery"), app.id("inbox/login")], "by the session's last turn");
    assert_eq!(elements(&app.rt).text("bookmarks-summary"), Some("4 bookmarks in 3 sessions"));

    let cache = reply("inbox/discovery", 0);
    toggle(&app, "inbox/discovery", cache.clone());
    let discovery = app.id("inbox/discovery").to_owned();
    app.pump_until("the discovery group to go", |rt| !groups(rt).contains(&discovery));
    assert_eq!(app.rt.state.session().data().preview(&app.sid("inbox/discovery"), &cache), None, "its preview went with it");
    assert!(matches!(app.rt.state.session().data().preview(&app.sid("inbox/login"), &login), Some(Preview::Ready(_))));

    toggle(&app, "inbox/login", "00000000-0000-4000-8000-000000000099".into());
    shown(&mut app, "00000000-0000-4000-8000-000000000099", |s| s == "This message is no longer in the session.");
}

/// A rename the Manager cannot save (its folder read-only) fails, and the window says so.
#[test]
fn a_failed_load_notice_sits_a_gap_under_the_windows_top_and_none_leaves_no_band() {
    use std::os::unix::fs::PermissionsExt;
    let mut app = inbox().size(TALL).start();
    assert!(!elements(&app.rt).has("notices"), "no notice mounts no column");
    let folder = app.config.path().to_path_buf();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o500)).unwrap();
    let row = app.row("inbox/login");
    right_click(&mut app.rt, &row);
    click(&mut app.rt, "action-rename");
    type_text(&mut app.rt, "Unsaved");
    press(&mut app.rt, Key::Enter, Mods::default());
    app.pump_until("the load error", |rt| elements(rt).has("load-error"));
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
    let t = ccm_ui::tokens::theme(app.rt.state.session().config(), true);
    let (notice, main) = (rect(&app.rt, "load-error"), rect(&app.rt, "main"));
    assert!((notice[1] - main[1] - t.space.sm).abs() < 0.5, "its border clears the top edge: {notice:?} in {main:?}");
    assert!((notice[0] - main[0] - t.space.lg).abs() < 0.5, "and stands in from the side: {notice:?} in {main:?}");
}

#[test]
fn a_click_opens_the_session_at_the_message_and_the_pane_stays() {
    let mut app = inbox().size(TALL).start();
    cmd(&mut app.rt, '2');
    let message = prompt("inbox/store", 0);
    click(&mut app.rt, &format!("bookmark:{message}"));
    let store = app.sid("inbox/store");
    assert_eq!(app.rt.state.session().active_id(), Some(&store));
    assert_eq!(app.rt.state.session().scroll_target(), Some((&store, message.as_str())), "the transcript scrolls there once drawn");
    assert_eq!(app.rt.state.session().sidebar.tab, Tab::Bookmarks);
    let tree = elements(&app.rt);
    assert!(tree.has("pane-bookmarks"));
    assert_eq!(tree.text("session-name"), Some(said("inbox/store", &message).as_str()));
    click(&mut app.rt, "tab-sessions");
    let login = app.row("inbox/login");
    click(&mut app.rt, &login);
    assert_eq!(app.rt.state.session().scroll_target(), None, "another session drops the target");
}

#[test]
fn no_bookmarks_shows_the_empty_state() {
    let mut app = Seed::new().empty().start();
    cmd(&mut app.rt, '2');
    let tree = elements(&app.rt);
    assert_eq!(tree.text("bookmarks-summary"), Some("No bookmarks yet"));
    assert!(tree.has("bookmarks-empty") && !tree.has("bookmark-list"));
}
