//! The first frame at both window sizes, and pointer and key walks through the real binary on the store fixtures; every
//! script waits out the first listing and is run by some test.

use std::path::{Path, PathBuf};

use ccm_domain::backend::meta::{MetaDoc, SessionMeta};
use serde_json::Value;

use crate::support::{Ids, Job, LISTING_WAIT_S, Seed, TALL, render, render_all, replies, script};

const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

fn walk<'a>(name: &'a str, script: &'a str) -> Job<'a> {
    Job::walk(name, Seed::FIXTURES, script)
}

/// A PNG's width and height in pixels, from its header.
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    let be = |at: usize| Some(u32::from_be_bytes(png.get(at..at + 4)?.try_into().ok()?));
    Some((be(16)?, be(20)?))
}

/// One bookmark, on `inbox/store`'s reply.
fn one_bookmark(root: &Path, ids: &Ids) -> MetaDoc {
    let id = &ids["inbox/store"];
    let mut meta = MetaDoc::default();
    meta.sessions.insert(id.clone(), SessionMeta { bookmarks: replies(root, id)[..1].to_vec(), ..SessionMeta::default() });
    meta
}

/// Bookmarks on three of the long session's replies: near its top, in its middle and a few hundred turns above its
/// bottom, out of the tall window's view.
fn long_marks(root: &Path, ids: &Ids) -> MetaDoc {
    let id = &ids["long"];
    let said = replies(root, id);
    let mut meta = MetaDoc::default();
    let marks = [5, 1_000, said.len() - 300].iter().map(|&at| said[at].clone()).collect();
    meta.sessions.insert(id.clone(), SessionMeta { bookmarks: marks, ..SessionMeta::default() });
    meta
}

#[test]
fn the_store_snaps_its_sidebar_and_empty_state() {
    let run = render(&Job::snap("store-snap", Seed::FIXTURES, None));
    assert!(run.png.starts_with(PNG_MAGIC) && run.png.len() > PNG_MAGIC.len(), "--snap wrote a PNG");
    assert_eq!(png_size(&run.png), Some((2560, 1600)), "the opening 1280×800 window at scale 2");
    assert!(run.tree.session_rows().len() >= 10, "the laid-out sessions list: {:?}", run.tree.session_rows());
    let login = format!("session:{}", run.ids["inbox/login"]);
    let title = run.tree.text_in(&login, "title").unwrap_or_default();
    assert!(title.starts_with("The login test fails"), "the row names its first prompt: {title:?}");
    assert_eq!(run.tree.label_in(&login, "provider"), Some("claude"));
    for tab in ["tab-sessions", "tab-bookmarks", "tab-find", "tab-open", "pane-sessions"] {
        assert!(run.tree.has(tab), "{tab}");
    }
    assert_eq!(run.tree.text("empty-title"), Some("No session open"));
}

#[test]
fn a_walk_selects_a_row_and_opens_a_window_the_open_tab_counts() {
    let [run] = <[_; 1]>::try_from(render_all(&[Job::walk_tall("select-walk", Seed::FIXTURES, "select-walk.json")]))
        .unwrap_or_else(|_| panic!("one job, one run"));
    let name = run.tree.text("session-name").unwrap_or_default();
    assert_eq!(name, "In one sentence, where should that preference be stored?", "the tapped row is open, named by its latest prompt");
    // ⌘N's window opens headless and takes the keys, so the script brings `main` back before ⌘4; whether Rune focuses
    // a window from another window's card is a real-window check.
    assert_eq!(run.tree.label("open-head"), Some("0 open, 2 windows"));
}

#[test]
fn a_key_and_drag_walk_collapses_resizes_and_closes_settings() {
    let job = Job::walk("shell-walk", Seed::FIXTURES.meta(one_bookmark), "shell-walk.json");
    let [run] = <[_; 1]>::try_from(render_all(&[job])).unwrap_or_else(|_| panic!("one job, one run"));
    assert!(run.tree.has("sidebar"), "⌘B twice brings the sidebar back");
    assert_eq!(run.tree.width("sidebar"), Some(400.0), "the drag widened it from 320");
    assert!(!run.tree.has("settings"), "Escape closed Settings");
    assert!(run.tree.has("pane-bookmarks") && !run.tree.has("pane-sessions"), "⌘2 from the window's own key hook");
    assert_eq!(run.tree.text("bookmarks-summary"), Some("1 bookmark in 1 session"));
    let group = format!("bookmarks:{}", run.ids["inbox/store"]);
    assert!(run.tree.text_in(&group, "snippet").is_some_and(|s| !s.is_empty()), "its preview came in");
    let when = run.tree.text_in(&group, "time").unwrap_or_default();
    assert!(when.ends_with("AM") || when.ends_with("PM"), "the card says when: {when:?}");
}

#[test]
fn the_narrow_window_snaps_with_every_control_inside_it() {
    let run = render(&Job::snap("store-narrow-snap", Seed::FIXTURES, Some("820x560")));
    assert_eq!(png_size(&run.png), Some((1640, 1120)), "820×560 at scale 2");
    let rows = run.tree.session_rows();
    let last = rows.last().and_then(|id| run.tree.element(&format!("session:{id}"))).map(|e| e.top);
    assert!(
        last.is_some_and(|top| top > 560.0),
        "the rows run past the window, the lower ones scrolled away: {} built, the last at {last:?}",
        rows.len()
    );
    for key in ["tab-strip", "filter-controls", "new-session", "sort-bar", "list-footer", "empty-state"] {
        assert!(run.tree.has(key), "{key}");
    }
    assert_eq!(run.tree.width("main"), Some(494.0), "the main pane keeps what the 320 pt sidebar leaves");
}

#[test]
fn tab_shortcuts_and_cmd_n_reach_the_window_with_nothing_focused() {
    let runs = render_all(&[walk("tabs-find", "tabs-find.json"), walk("tabs-open", "tabs-open.json")]);
    let [find, open] = <[_; 2]>::try_from(runs).unwrap_or_else(|_| panic!("two jobs, two runs"));
    // ⌘3 focuses the field, so the text typed next lands in it and Return runs it.
    assert!(find.tree.has("pane-find") && !find.tree.has("pane-bookmarks"), "⌘2 then ⌘3");
    assert_eq!(find.tree.text("find-count"), Some("1 result"), "only inbox/login says cookie");
    assert!(find.tree.text_in("hit:0", "snippet").is_some_and(|s| s.to_lowercase().contains("cookie")), "its hit");
    assert!(open.tree.has("pane-open"), "⌘3, ⌘2, then ⌘4");
    assert_eq!(open.tree.label("open-head"), Some("0 open, 2 windows"), "⌘N opened a second window");
}

/// File › New Window fired as the native menu fires it with no window key (a Dock click on a Space without one), before
/// any window took focus: the item opens a window as ⌘N does.
#[test]
fn the_native_new_window_item_opens_a_window_with_no_window_key() {
    let [run] =
        <[_; 1]>::try_from(render_all(&[walk("menu-new-window", "menu-new-window.json")])).unwrap_or_else(|_| panic!("one job, one run"));
    assert_eq!(run.tree.label("open-head"), Some("0 open, 2 windows"), "the menu item opened a second window");
}

/// File ▸ New Todos Window opens a window of the other kind, on every todo where no session is shown, with no picker up.
#[test]
fn the_todos_menu_item_opens_its_window_on_its_list() {
    let job = Job { window: Some("todos#2"), ..Job::shot("menu-new-todos", Seed::FIXTURES, "menu-new-todos-window.json", None) };
    let opened = render(&job);
    assert!(opened.tree.has("todos-list-pane") && !opened.tree.has("scope-picker"));
    assert!(png_size(&opened.png).is_some());
    assert_eq!(opened.tree.text_in("todos-scope", "value"), Some("All todos"));
}

#[test]
fn a_walk_finds_in_the_open_transcript_and_steps_the_mode() {
    let [run] = <[_; 1]>::try_from(render_all(&[Job::walk_tall("transcript-walk", Seed::FIXTURES, "transcript-walk.json")]))
        .unwrap_or_else(|_| panic!("one job, one run"));
    assert!(run.tree.has("find-bar"), "⌘F opened the find bar");
    assert_eq!(run.tree.text("find-bar-field"), Some("the"), "the text typed after ⌘F landed in its field");
    let total = run.tree.text("find-bar-total").unwrap_or_default().to_owned();
    assert!(total.starts_with('/') && total != "/0", "it found matches: {total:?}");
    assert_eq!(run.tree.text_in("header-mode", "value"), Some("Conversation"), "⇧⌘D stepped the mode");
}

#[test]
fn a_walk_steps_back_from_the_bottom_to_the_previous_bookmark() {
    let job = Job::walk_tall("lane-walk", Seed::LONG.meta(long_marks), "lane-walk.json");
    let [run] = <[_; 1]>::try_from(render_all(&[job])).unwrap_or_else(|_| panic!("one job, one run"));
    assert!(run.tree.has("mark-lane"), "the marks' ticks beside the scroll");
    // The session opens at its bottom, where no ↓ shows; ⌘[ lands on a bookmark above it, centred.
    assert!(run.tree.has("jump-latest"), "⌘[ scrolled away from the bottom");
    let top = |key: &str| run.tree.element(key).map(|e| e.top).unwrap_or_else(|| panic!("no {key}"));
    let at = top("bookmark-flag");
    assert!(at > top("mark-lane") && at < top("jump-latest"), "the bookmarked turn it landed on shows: {at}");
}

#[test]
fn a_walk_steps_to_a_mark_then_finds_and_steps_the_mode_in_the_open_transcript() {
    let seed = Seed::LONG.meta(long_marks);
    let at = |name, mark| Job { size: Some(TALL), ..Job::walk_at(name, seed, "marks-find-walk.json", mark) };
    let jobs = [at("marks-find-stepped", "stepped"), at("marks-find-found", "found"), at("marks-find-end", "end")];
    let [stepped, found, end] = <[_; 3]>::try_from(render_all(&jobs)).unwrap_or_else(|_| panic!("three jobs, three runs"));
    // From the bottom, ⌘] goes to the last bookmark already in view, and again wraps to the first, near the top.
    assert!(stepped.tree.has("jump-latest") && stepped.tree.has("jump-top"), "⌘] twice left the bottom for the first mark");
    let top = |key: &str| stepped.tree.element(key).map(|e| e.top).unwrap_or_else(|| panic!("no {key}"));
    let at = top("bookmark-flag");
    assert!(at > top("mark-lane") && at < top("jump-latest"), "the bookmarked turn it landed on shows: {at}");
    assert_eq!(end.tree.text("find-bar-field"), Some("Step 12"), "the text typed after ⌘F landed in its field");
    assert_eq!(end.tree.text("find-bar-total"), found.tree.text("find-bar-total"), "⌘G kept the matches");
    let total = end.tree.text("find-bar-total").unwrap_or_default();
    assert!(total.starts_with('/') && total.len() > 2, "it found several matches: {total:?}");
    let row = |run: &crate::support::Run| {
        let Some(mark) = run.tree.element("find-active") else { panic!("no active match drawn") };
        mark.path.split('/').find(|s| s.starts_with("turn:")).map(str::to_owned).unwrap_or_else(|| panic!("{} is in no row", mark.path))
    };
    assert_ne!(row(&found), row(&end), "⌘G stepped the active match to the next turn holding one");
    assert_eq!(end.tree.text_in("header-mode", "value"), Some("Conversation"), "⇧⌘D stepped the mode");
}

#[test]
fn the_tool_cards_session_snaps_open_at_both_window_widths() {
    let jobs = [
        Job::shot("cards-snap", Seed::FIXTURES, "cards-open.json", Some(TALL)),
        Job::shot("cards-narrow-snap", Seed::FIXTURES, "cards-open.json", Some("820x2000")),
    ];
    let [wide, narrow] = <[_; 2]>::try_from(render_all(&jobs)).unwrap_or_else(|_| panic!("two jobs, two runs"));
    for (run, px) in [(&wide, (2560, 4000)), (&narrow, (1640, 4000))] {
        assert_eq!(png_size(&run.png), Some(px), "the window at scale 2");
        let name = run.tree.text("session-name").unwrap_or_default();
        assert!(name.starts_with("Do these in order"), "the tapped session is open: {name:?}");
        assert!(run.tree.has("reading-column") && run.tree.has("transcript-scroll"), "its transcript shows");
        // Rows Rune measures off screen stay in the tree, so the last reply is the body text drawn lowest, not the last
        // listed; its context footer draws under it.
        let drawn = run
            .tree
            .0
            .iter()
            .filter(|e| !e.exiting && e.text.is_some() && e.path.contains("/reading-column/") && e.path.contains("/blocks/"));
        let lowest = drawn.max_by(|a, b| a.top.total_cmp(&b.top)).and_then(|e| e.text.as_deref());
        assert!(lowest.is_some_and(|t| t.starts_with("TodoWrite: not done.")), "it opened at its last reply: {lowest:?}");
    }
}

#[test]
fn every_script_waits_out_the_first_listing_before_its_first_row() {
    let dir = script("");
    for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let path = entry.unwrap_or_else(|e| panic!("{}: {e}", dir.display())).path();
        let raw = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let parsed: Value = serde_json::from_str(&raw).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let events = parsed.get("events").unwrap_or(&parsed).as_array().cloned().unwrap_or_default();
        let first = events.iter().find(|e| e["key"].as_str().is_some_and(|k| k.starts_with("session:")));
        let Some(first) = first else { continue };
        let waits = first["wait_s"].as_f64().unwrap_or_default();
        assert!(
            waits >= LISTING_WAIT_S,
            "{}: its first session row ({}) waits {waits} s; the store lists on the backend's worker, so give it \"wait_s\": {LISTING_WAIT_S}",
            path.display(),
            first["key"]
        );
    }
}

/// Every `.rs` file under `dir`, recursively.
fn sources(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let path = entry.unwrap_or_else(|e| panic!("{}: {e}", dir.display())).path();
        if path.is_dir() {
            found.extend(sources(&path));
        } else if path.extension().is_some_and(|x| x == "rs") {
            found.push(path);
        }
    }
    found
}

/// A script only `every_script_waits_out_the_first_listing_before_its_first_row` reads is a walk nothing checks: each
/// one is named, quoted, by the test (or support code) that runs it.
#[test]
fn every_script_is_run_by_a_test() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let code: String =
        sources(&tests).iter().map(|p| std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))).collect();
    let dir = script("");
    let mut unrun: Vec<String> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|e| e.unwrap_or_else(|e| panic!("{}: {e}", dir.display())).file_name().to_string_lossy().into_owned())
        .filter(|name| !code.contains(&format!("\"{name}\"")))
        .collect();
    unrun.sort();
    assert!(
        unrun.is_empty(),
        "{unrun:?} in tests/scripts: no test runs them, so run each from a Job (Job::walk, walk_tall, shot) that asserts on its result, or delete it"
    );
}

#[cfg(debug_assertions)]
#[test]
fn mixed_window_menu_opens_a_real_session_sibling() {
    let job = |name, window| Job {
        window: Some(window),
        relaunch: Some(r#"[{"kind":"inspector","state":{"query":"probe"}}]"#),
        ..Job::shot(name, Seed::FIXTURES, "mixed-windows.json", None)
    };
    let probe = render(&job("mixed-main", "main"));
    assert!(probe.tree.has("query"));
    assert!(png_size(&probe.png).is_some());
    let session = render(&job("mixed-session", "window#2"));
    assert_eq!(session.tree.label("open-head"), Some("0 open, 1 window"));
    assert!(png_size(&session.png).is_some());
}
