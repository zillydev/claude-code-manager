//! The first frame at both window sizes, and pointer and key walks through the real binary on the fake backend.

use ccm_core::fake::SESSION_IDS;

use crate::support::{Job, render, render_all};

const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

fn walk<'a>(name: &'a str, script: &'a str) -> Job<'a> {
    Job::walk(name, "idle", script)
}

/// A PNG's width and height in pixels, from its header.
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    let be = |at: usize| Some(u32::from_be_bytes(png.get(at..at + 4)?.try_into().ok()?));
    Some((be(16)?, be(20)?))
}

#[test]
fn the_idle_scenario_snaps_its_sidebar_and_empty_state() {
    let run = render(&Job::snap("idle-snap", "idle", None));
    assert!(run.png.starts_with(PNG_MAGIC) && run.png.len() > PNG_MAGIC.len(), "--snap wrote a PNG");
    assert_eq!(png_size(&run.png), Some((2560, 1600)), "the opening 1280×800 window at scale 2");
    assert_eq!(run.tree.session_rows(), SESSION_IDS);
    let first = format!("session:{}", SESSION_IDS[0]);
    assert_eq!(run.tree.text_in(&first, "title"), Some("Fix the flaky login test"));
    assert_eq!(run.tree.label_in(&first, "provider"), Some("claude"));
    for tab in ["tab-sessions", "tab-bookmarks", "tab-find", "tab-open", "pane-sessions"] {
        assert!(run.tree.has(tab), "{tab}");
    }
    assert_eq!(run.tree.text("empty-title"), Some("No session open"));
}

#[test]
fn a_walk_selects_a_row_and_opens_a_window_the_open_tab_counts() {
    let [run] = <[_; 1]>::try_from(render_all(&[walk("select-walk", "select-walk.json")])).unwrap_or_else(|_| panic!("one job, one run"));
    assert_eq!(run.tree.text("session-name"), Some("Add dark mode to settings"), "the tapped row is open");
    // A headless run opens no window, but ⌘N's handle comes back and the Open tab (⌘4) counts it; whether Rune focuses
    // a window from another window's card is a real-window check.
    assert_eq!(run.tree.label("open-head"), Some("0 open, 2 windows"));
}

#[test]
fn a_key_and_drag_walk_collapses_resizes_and_closes_settings() {
    let [run] = <[_; 1]>::try_from(render_all(&[walk("shell-walk", "shell-walk.json")])).unwrap_or_else(|_| panic!("one job, one run"));
    assert!(run.tree.has("sidebar"), "⌘B twice brings the sidebar back");
    assert_eq!(run.tree.width("sidebar"), Some(400.0), "the drag widened it from 320");
    assert!(!run.tree.has("settings"), "Escape closed Settings");
    assert!(run.tree.has("pane-bookmarks") && !run.tree.has("pane-sessions"), "⌘2 from the window's own key hook");
    assert_eq!(run.tree.text("bookmarks-summary"), Some("1 bookmark in 1 session"));
    let group = format!("bookmarks:{}", SESSION_IDS[0]);
    assert_eq!(run.tree.text_in(&group, "snippet"), Some("It races the session cookie."), "its preview came in");
    let when = run.tree.text_in(&group, "time").unwrap_or_default();
    assert!(when.ends_with("AM") || when.ends_with("PM"), "the card says when: {when:?}");
}

#[test]
fn the_narrow_window_snaps_with_every_control_inside_it() {
    let run = render(&Job::snap("inbox-narrow-snap", "inbox", Some("820x560")));
    assert_eq!(png_size(&run.png), Some((1640, 1120)), "820×560 at scale 2");
    assert_eq!(run.tree.session_rows().len(), 12, "every row is built, the lower ones scrolled away");
    for key in ["tab-strip", "filter-controls", "new-session", "sort-bar", "list-footer", "empty-state"] {
        assert!(run.tree.has(key), "{key}");
    }
    assert_eq!(run.tree.width("main"), Some(494.0), "the main pane keeps what the 320 pt sidebar leaves");
}

#[test]
fn tab_shortcuts_and_cmd_n_reach_the_window_with_nothing_focused() {
    let runs = render_all(&[Job::walk("tabs-find", "inbox", "tabs-find.json"), Job::walk("tabs-open", "inbox", "tabs-open.json")]);
    let [find, open] = <[_; 2]>::try_from(runs).unwrap_or_else(|_| panic!("two jobs, two runs"));
    // ⌘3 focuses the field, so the text typed next lands in it and Return runs it.
    assert!(find.tree.has("pane-find") && !find.tree.has("pane-bookmarks"), "⌘2 then ⌘3");
    assert_eq!(find.tree.text("find-count"), Some("1 result"));
    assert_eq!(find.tree.text_in("hit:0", "snippet"), Some("It races the session cookie."));
    assert!(open.tree.has("pane-open"), "⌘3, ⌘2, then ⌘4");
    assert_eq!(open.tree.label("open-head"), Some("4 open, 2 windows"), "⌘N opened a second window");
}
