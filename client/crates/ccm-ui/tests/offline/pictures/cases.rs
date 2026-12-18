//! The picture matrix's cases, each brought to its state through Rune's real input over the captured sessions: the
//! sessions list with every status dot (a host `ccm-replay` holds mid-turn, one waiting on a question card, one idle, a
//! reply landed unread), long tags, a note, lineage both ways, a Hebrew alias, the long-named worktree on its long
//! branch and a pick of three in the footer; every filter set, the filter and row menus, the tag editor, the Bookmarks,
//! Find and Open tabs, the header's Details popover and mode menu, Settings, the close guard and the sidebar collapsed
//! and at its widest.

use ccm_domain::SessionState;
use ccm_domain::backend::meta::TagDef;
use rune::{Key, Mods};

use super::Case;
use crate::support::{
    BEFORE_RESULT, CMD, Replay, Seed, TestApp, click, click_with, cmd, drag, inbox_meta, press, reveal, right_click, right_click_at,
    type_text,
};

pub const CASES: [Case; 18] = [
    Case {
        name: "sessions",
        seed: rich_live,
        setup: pick_three,
        shows: &["tab-strip", "sort-bar", "sort-arrow", "bulk-bar", "session-header", "session-prompt", "from", "forks"],
        sidebar: true,
    },
    Case {
        name: "filters-set",
        seed: rich,
        setup: filters_set,
        shows: &["session-filter-clear", "open-in-zed", "filters-clear", "list-count"],
        sidebar: true,
    },
    Case { name: "filter-menu", seed: rich, setup: tag_menu, shows: &["menu", "menu-items"], sidebar: true },
    Case { name: "row-menu-bottom", seed: rich, setup: menu_at_bottom, shows: &["row-menu"], sidebar: true },
    Case { name: "tag-editor", seed: rich, setup: tag_editor, shows: &["editor-tags", LONG_CHIP], sidebar: true },
    Case { name: "bookmarks", seed: rich, setup: bookmarks, shows: &["bookmark-list"], sidebar: true },
    Case { name: "find-results", seed: rich, setup: find_results, shows: &["find-pills", "find-results", "hit:0"], sidebar: true },
    Case { name: "find-autocomplete", seed: rich, setup: find_complete, shows: &["find-complete"], sidebar: true },
    Case { name: "find-calendar", seed: rich, setup: find_calendar, shows: &["find-calendar"], sidebar: true },
    Case { name: "find-errors", seed: rich, setup: find_errors, shows: &["find-error-0", "find-error-1"], sidebar: true },
    Case {
        name: "open-hosts",
        seed: rich_live,
        setup: open_hosts,
        shows: &["hosts", "open-head", "close-idle", "open-badge"],
        sidebar: true,
    },
    Case {
        name: "details",
        seed: rich,
        setup: details,
        shows: &["details", "details-cwd", "details-branch", "details-note"],
        sidebar: false,
    },
    Case { name: "mode-menu", seed: rich, setup: mode_menu, shows: &["menu", "header-mode"], sidebar: false },
    Case { name: "settings", seed: rich, setup: settings, shows: &["settings", "settings-body"], sidebar: false },
    Case {
        name: "quit-a1",
        seed: quit_seed,
        setup: quit_a1,
        shows: &["guard", "guard-stop", "guard-confirm", "guard-remotes"],
        sidebar: false,
    },
    Case {
        name: "sidebar-collapsed",
        seed: rich,
        setup: collapsed,
        shows: &["sidebar-rail", "sidebar-expand", "session-header"],
        sidebar: false,
    },
    Case { name: "sidebar-max", seed: rich, setup: widest, shows: &["sidebar", "session-header"], sidebar: false },
    Case { name: "empty", seed: empty, setup: nothing, shows: &["empty-state"], sidebar: false },
];

/// A 120-character tag, on the long-named worktree's session beside its other four.
macro_rules! long_tag {
    () => {
        "an-extremely-long-tag-name-that-goes-on-and-on-to-check-that-chips-truncate-and-keep-their-remove-button-whole-and-seen!"
    };
}
const LONG_TAG: &str = long_tag!();
const LONG_CHIP: &str = concat!("chip:", long_tag!());

/// The session in the long-named worktree on its long branch.
const LONG_NAMES: &str = "inbox/long-names";

fn empty() -> Seed {
    Seed::new().empty()
}

fn nothing(_: &mut TestApp, _: (f32, f32)) {}

/// Scrolls fixture `name`'s row into view and presses it.
fn open(app: &mut TestApp, name: &str) {
    let row = app.row(name);
    reveal(&mut app.rt, &row);
    click(&mut app.rt, &row);
}

/// `inbox`'s marks, the 120-character tag and a note on the long-named worktree's session, and an alias on a fork (so
/// its header says its latest prompt), on the shared read-only fixtures.
pub(super) fn rich() -> Seed {
    Seed::new().meta(|m, ids| {
        inbox_meta(m, ids);
        m.tags.push(TagDef { name: LONG_TAG.into(), color: "#db61a2".into(), archived: false });
        let long = m.sessions.entry(ids[LONG_NAMES].clone()).or_default();
        long.tags.push(LONG_TAG.into());
        long.note = Some("Flaky on CI only.".into());
        m.sessions.entry(ids["lineage-family/fork-a"].clone()).or_default().alias = Some("Lantern, asked again".into());
    })
}

/// `rich` on a writable copy whose hosts `ccm-replay` plays: `inbox/login` holds mid-turn, `inbox/dark` asks a
/// question, `inbox/links` ends its turn with a background task still running, and `inbox/store` replies and idles.
pub(super) fn rich_live() -> Seed {
    let turn = Replay::new("claude-wire/turn-reply");
    let bg = Replay::new("claude-wire/background").hold("bg-task", "\"subtype\":\"task_updated\"");
    rich()
        .copied()
        .replay("inbox/login", turn.clone().hold("end", BEFORE_RESULT))
        .replay("inbox/dark", Replay::new("claude-wire/question"))
        .replay("inbox/links", bg)
        .replay("inbox/store", turn)
}

/// Every status a row's dot draws: running, background, waiting for an answer, unread and idle hosts.
pub(super) fn statuses(app: &mut TestApp) {
    app.send("inbox/login", "Fix it without a retry.");
    app.hold("end");
    app.send("inbox/dark", "Which one?");
    app.send("inbox/links", "Start the dev server in the background.");
    app.hold("bg-task");
    app.send("inbox/store", "Split it.");
    app.until_host("inbox/login", SessionState::Running);
    app.until_host("inbox/dark", SessionState::AwaitingInput);
    app.until_host("inbox/links", SessionState::Background);
    app.until_host("inbox/store", SessionState::Idle);
    app.land_turn("inbox/notes");
}

/// Every dot, then the aliased fork opened, then the sessions waiting for an answer and running ⌘-clicked: a pick of
/// three, the fork family in view.
fn pick_three(app: &mut TestApp, _: (f32, f32)) {
    statuses(app);
    open(app, "lineage-family/fork-a");
    for name in ["inbox/dark", "inbox/login"] {
        let row = app.row(name);
        reveal(&mut app.rt, &row);
        click_with(&mut app.rt, &row, CMD);
    }
    let root = app.row("lineage-family/root");
    reveal(&mut app.rt, &root);
}

/// Every filter the controls' line holds, set: the provider, a project naming one folder (so Open in Zed shows), a time
/// window and a tag, so each trigger draws in the accent and the ✕ shows.
fn filters_set(app: &mut TestApp, _: (f32, f32)) {
    let rt = &mut app.rt;
    click(rt, "session-filter");
    type_text(rt, "e");
    crate::session_filters::pick_provider(rt, "Claude Code");
    for (menu, item) in [("filter-project", "core"), ("filter-time", "Last 7 days")] {
        click(rt, menu);
        let at = crate::support::menu_item(rt, item);
        click(rt, &at);
    }
    click(rt, "filter-tags");
    let bug = crate::support::menu_item(rt, "bug");
    click(rt, &bug);
    press(rt, Key::Escape, Mods::default());
}

fn tag_menu(app: &mut TestApp, _: (f32, f32)) {
    open(app, LONG_NAMES);
    click(&mut app.rt, "filter-tags");
}

/// A right-click on the list's last visible row, a few points above the footer under it.
fn menu_at_bottom(app: &mut TestApp, _: (f32, f32)) {
    let rt = &mut app.rt;
    let Some((x, _)) = rt.find("session-list") else { panic!("no session list") };
    let [_, footer, _, _] = crate::support::rect(rt, "list-footer");
    right_click_at(rt, x, footer - BOTTOM_INSET);
}

const BOTTOM_INSET: f32 = 12.0;

fn tag_editor(app: &mut TestApp, _: (f32, f32)) {
    let row = app.row(LONG_NAMES);
    right_click(&mut app.rt, &row);
    click(&mut app.rt, "action-tags");
}

fn bookmarks(app: &mut TestApp, _: (f32, f32)) {
    open(app, "inbox/store");
    cmd(&mut app.rt, '2');
    // Asked previews are entries too, so wait for answers, not asks.
    app.pump_until("the bookmarks' previews", |rt| {
        let previews = &rt.state.data().previews;
        previews.len() >= 2 && previews.values().flat_map(|p| p.values()).all(|p| !matches!(p, ccm_ui::state::Preview::Asked))
    });
}

fn search(app: &mut TestApp, query: &str) {
    cmd(&mut app.rt, '3');
    type_text(&mut app.rt, query);
}

/// Hits for a word, the second one opened so its card draws in the accent.
fn find_results(app: &mut TestApp, _: (f32, f32)) {
    search(app, "the");
    press(&mut app.rt, Key::Enter, Mods::default());
    app.pump_until("the hits", |rt| rt.state.find.hits().len() > 1);
    click(&mut app.rt, "hit:1");
    app.pump_until("the opened hit's transcript", |rt| !rt.state.transcript_view().turns().is_empty());
    crate::support::settle(&mut app.rt);
}

fn find_complete(app: &mut TestApp, _: (f32, f32)) {
    search(app, "login tag:");
}

fn find_calendar(app: &mut TestApp, _: (f32, f32)) {
    search(app, "lychee before:2026-");
}

fn find_errors(app: &mut TestApp, _: (f32, f32)) {
    search(app, "login before:2026-13-01 after:yesterday from:bot");
    press(&mut app.rt, Key::Enter, Mods::default());
}

fn open_hosts(app: &mut TestApp, _: (f32, f32)) {
    statuses(app);
    open(app, "inbox/store");
    cmd(&mut app.rt, '4');
}

/// The header's Details popover on the long-named worktree's session, with its note.
fn details(app: &mut TestApp, _: (f32, f32)) {
    open(app, LONG_NAMES);
    click(&mut app.rt, "header-details");
}

fn mode_menu(app: &mut TestApp, _: (f32, f32)) {
    open(app, LONG_NAMES);
    click(&mut app.rt, "header-mode");
}

fn settings(app: &mut TestApp, _: (f32, f32)) {
    open(app, LONG_NAMES);
    cmd(&mut app.rt, ',');
}

/// The window's close button while a host runs and one waits for an answer.
pub(super) fn quit_seed() -> Seed {
    rich_live()
        .copy(|root, ids| {
            for (key, project) in [("inbox/login", "claude-manager"), ("inbox/dark", "kb")] {
                crate::test_app::relocate(root, &ids[key], &root.join("work").join(project));
            }
        })
        .meta(|m, ids| {
            for (key, title) in [("inbox/login", "Extract HostEngine from RealBackend"), ("inbox/dark", "Review schema migration diff")] {
                m.sessions.entry(ids[key].clone()).or_default().alias = Some(title.into());
            }
        })
}

fn quit_a1(app: &mut TestApp, _: (f32, f32)) {
    statuses(app);
    app.rt.update(|s, _| {
        assert!(!s.may_quit(&["omarchy".into(), "build-box".into()]));
    });
    app.rt.frame(0.0);
}

fn collapsed(app: &mut TestApp, _: (f32, f32)) {
    open(app, "inbox/links");
    cmd(&mut app.rt, 'b');
}

fn widest(app: &mut TestApp, _: (f32, f32)) {
    open(app, "inbox/links");
    drag(&mut app.rt, "sidebar-handle", WIDER);
}

/// Past the sidebar's widest, so the drag stops at what the window allows.
const WIDER: f32 = 900.0;
