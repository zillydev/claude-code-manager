//! The Bookmarks tab (⌘2) on the `inbox` scenario: bookmarks grouped by session with previews asked for once and
//! drawn as they arrive, a failed ask saying so (its notice a gap under the window's top) and asked again on the next
//! list or meta change, a bookmark toggled anywhere showing (or leaving) at once, a click opening the session at the
//! message with the pane staying, and the empty state.

use std::sync::Arc;

use ccm_core::{Command, FakeBackend};
use ccm_domain::SessionId;
use ccm_domain::backend::MetaCommand;
use ccm_ui::State;
use ccm_ui::state::{Preview, Tab};
use rune::Runtime;

use crate::support::{TALL, click, cmd, elements, rect, runtime, runtime_with, sent, sid};

/// Session `ns`'s id and its `n`th line's uuid, as the scenarios number them.
fn session(ns: u32) -> SessionId {
    sid(&format!("{ns:08x}-5e55-4000-8000-{ns:012x}"))
}

fn line(ns: u32, n: u64) -> String {
    format!("{ns:08x}-0000-4000-8000-{n:012x}")
}

fn inbox() -> (Arc<FakeBackend>, Runtime<State>) {
    let backend = Arc::new(FakeBackend::scenario("inbox").unwrap_or_else(|| panic!("inbox")));
    let rt = runtime_with(Arc::clone(&backend), TALL, true);
    (backend, rt)
}

/// Every `MessagePreviews` sent, as (session, messages).
fn asked(backend: &FakeBackend) -> Vec<(SessionId, Vec<String>)> {
    sent(backend, |c| if let Command::MessagePreviews { session, messages } = c { Some((session, messages)) } else { None })
}

/// The groups on screen, top to bottom, by their session ids.
fn groups(rt: &Runtime<State>) -> Vec<String> {
    let mut found: Vec<(f32, String)> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| Some((e.rect[1], e.key?.strip_prefix("bookmarks:")?.to_owned())))
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|(_, id)| id).collect()
}

fn snippet(rt: &Runtime<State>, ns: u32, n: u64) -> Option<String> {
    elements(rt).text_in(&format!("bookmark:{}", line(ns, n)), "snippet").map(str::to_owned)
}

#[test]
fn bookmarks_group_by_session_and_their_previews_arrive_once() {
    let (backend, mut rt) = inbox();
    assert!(asked(&backend).is_empty(), "nothing is asked before the tab shows");
    cmd(&mut rt, '2');
    let tree = elements(&rt);
    assert_eq!(tree.text("bookmarks-summary"), Some("3 bookmarks in 2 sessions"));
    assert_eq!(groups(&rt), [session(0x10a).to_string(), session(0x104).to_string()], "most recently changed first");
    let first = format!("bookmarks:{}", session(0x10a));
    assert_eq!(tree.text_in(&first, "name"), Some("Refactor the store"));
    assert_eq!(tree.text_in(&first, "project"), Some("core"));
    assert_eq!(tree.label_in(&first, "provider"), Some("claude"));
    assert_eq!(snippet(&rt, 0x104, 2).as_deref(), Some("The cache misses on every rename."));
    assert_eq!(snippet(&rt, 0x10a, 1).as_deref(), Some("Split store.rs."));
    let card = format!("bookmark:{}", line(0x104, 2));
    assert_eq!(tree.label(&card), Some("Assistant: The cache misses on every rename."), "the role names the card");
    assert_eq!(tree.label(&format!("bookmark:{}", line(0x10a, 1))), Some("You: Split store.rs."));
    assert_eq!(tree.text_in(&first, "count"), Some("· 2"), "its two bookmarks");
    let time = tree.text_in(&card, "time").map(str::to_owned).unwrap_or_default();
    assert!(time.ends_with("AM") || time.ends_with("PM"), "the message's time, as Oct 20, 07:19 PM: {time}");
    let asks = asked(&backend);
    assert_eq!(asks.len(), 2, "one ask per session: {asks:?}");
    assert!(asks.contains(&(session(0x104), vec![line(0x104, 2)])));
    cmd(&mut rt, '1');
    cmd(&mut rt, '2');
    assert_eq!(asked(&backend).len(), 2, "the previews are kept across tab switches");
    assert_eq!(snippet(&rt, 0x104, 2).as_deref(), Some("The cache misses on every rename."));
}

#[test]
fn a_bookmark_toggled_anywhere_shows_and_leaves_at_once() {
    let (backend, mut rt) = inbox();
    cmd(&mut rt, '2');
    rt.frame(0.0);
    let before = asked(&backend).len();
    let toggle = |session: SessionId, message: String| Command::Meta(MetaCommand::ToggleBookmark { session, message });
    rt.state.shared().send(toggle(session(0x101), line(0x101, 2)));
    rt.frame(0.0);
    rt.frame(0.0);
    assert_eq!(groups(&rt)[0], session(0x101).to_string(), "the newest session's group leads");
    assert_eq!(snippet(&rt, 0x101, 2).as_deref(), Some("It races the session cookie."));
    assert_eq!(asked(&backend)[before..], [(session(0x101), vec![line(0x101, 2)])], "only the new bookmark is asked for");
    assert_eq!(elements(&rt).text("bookmarks-summary"), Some("4 bookmarks in 3 sessions"));

    rt.state.shared().send(toggle(session(0x104), line(0x104, 2)));
    rt.frame(0.0);
    assert!(!groups(&rt).contains(&session(0x104).to_string()), "its only bookmark went, so its group did");
    assert_eq!(rt.state.data().preview(&session(0x104), &line(0x104, 2)), None, "and its preview with it");
    assert!(matches!(rt.state.data().preview(&session(0x101), &line(0x101, 2)), Some(Preview::Ready(_))));

    rt.state.shared().send(toggle(session(0x101), line(0x101, 99)));
    rt.frame(0.0);
    rt.frame(0.0);
    assert_eq!(snippet(&rt, 0x101, 99).as_deref(), Some("This message is no longer in the session."), "the file lacks it");
}

#[test]
fn a_failed_preview_says_so_and_is_asked_again_when_the_list_or_meta_changes() {
    let (backend, mut rt) = inbox();
    backend.fail_previews(Some("unreadable".into()));
    cmd(&mut rt, '2');
    rt.frame(0.0);
    assert_eq!(snippet(&rt, 0x104, 2).as_deref(), Some("Could not load this message."), "not called missing from its session");
    let failed = asked(&backend).len();
    rt.frame(0.0);
    assert_eq!(asked(&backend).len(), failed, "a failure alone never loops into another ask");
    backend.fail_previews(None);
    let toggle = Command::Meta(MetaCommand::ToggleBookmark { session: session(0x101), message: line(0x101, 2) });
    rt.state.shared().send(toggle);
    rt.frame(0.0);
    rt.frame(0.0);
    assert_eq!(snippet(&rt, 0x104, 2).as_deref(), Some("The cache misses on every rename."), "the meta change asked again");
}

#[test]
fn a_failed_load_notice_sits_a_gap_under_the_windows_top_and_none_leaves_no_band() {
    let (backend, mut rt) = inbox();
    assert!(!elements(&rt).has("notices"), "no notice mounts no column");
    backend.fail_previews(Some("unreadable".into()));
    cmd(&mut rt, '2');
    rt.frame(0.0);
    let t = ccm_ui::tokens::theme(rt.state.config(), true);
    let (notice, main) = (rect(&rt, "load-error"), rect(&rt, "main"));
    assert!((notice[1] - main[1] - t.space.sm).abs() < 0.5, "its border clears the top edge: {notice:?} in {main:?}");
    assert!((notice[0] - main[0] - t.space.lg).abs() < 0.5, "and stands in from the side: {notice:?} in {main:?}");
}

#[test]
fn a_click_opens_the_session_at_the_message_and_the_pane_stays() {
    let (_backend, mut rt) = inbox();
    cmd(&mut rt, '2');
    rt.frame(0.0);
    let message = line(0x10a, 1);
    click(&mut rt, &format!("bookmark:{message}"));
    assert_eq!(rt.state.active_id(), Some(&session(0x10a)));
    assert_eq!(rt.state.scroll_target(), Some((&session(0x10a), message.as_str())), "the transcript scrolls there once drawn");
    assert_eq!(rt.state.sidebar.tab, Tab::Bookmarks);
    let tree = elements(&rt);
    assert!(tree.has("pane-bookmarks"));
    assert_eq!(tree.text("session-name"), Some("Refactor the store"));
    click(&mut rt, "tab-sessions");
    click(&mut rt, &format!("session:{}", session(0x101)));
    assert_eq!(rt.state.scroll_target(), None, "another session drops the target");
}

#[test]
fn no_bookmarks_shows_the_empty_state() {
    let mut rt = runtime("empty");
    cmd(&mut rt, '2');
    let tree = elements(&rt);
    assert_eq!(tree.text("bookmarks-summary"), Some("No bookmarks yet"));
    assert!(tree.has("bookmarks-empty") && !tree.has("bookmark-list"));
}
