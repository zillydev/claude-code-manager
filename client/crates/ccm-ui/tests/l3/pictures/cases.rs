//! The picture matrix's cases, each brought to its state through Rune's real input: the sessions list on the rich
//! `inbox` (every status dot, long tags, a note, lineage both ways, a Hebrew name, worktree-long project, branch and
//! folder names, a pick of three in the footer), every filter set, the filter and row menus, the tag editor, the
//! Bookmarks, Find and Open tabs, the header's Details popover and mode menu, Settings, the close guard and the sidebar
//! collapsed and at its widest.

use ccm_core::fake::ScenarioData;
use ccm_domain::LineageRefs;
use ccm_domain::backend::meta::TagDef;
use ccm_ui::State;
use ccm_ui::state::close_request;
use rune::{Key, Mods, Runtime};

use super::Case;
use crate::session_rows::ns;
use crate::support::{CMD, click, click_with, cmd, drag, press, reveal, right_click, right_click_at, sid, type_text};

pub const CASES: [Case; 18] = [
    Case {
        name: "sessions",
        scenario: "inbox",
        data: rich,
        setup: pick_three,
        shows: &["tab-strip", "sort-bar", "sort-arrow", "bulk-bar", "session-header", "session-prompt", "from", "forks"],
        sidebar: true,
    },
    Case {
        name: "filters-set",
        scenario: "inbox",
        data: rich,
        setup: filters_set,
        shows: &["open-in-zed", "filters-clear", "list-count"],
        sidebar: true,
    },
    Case { name: "filter-menu", scenario: "inbox", data: rich, setup: tag_menu, shows: &["menu", "menu-items"], sidebar: true },
    Case { name: "row-menu-bottom", scenario: "inbox", data: rich, setup: menu_at_bottom, shows: &["row-menu"], sidebar: true },
    Case { name: "tag-editor", scenario: "inbox", data: rich, setup: tag_editor, shows: &["editor-tags", LONG_CHIP], sidebar: true },
    Case { name: "bookmarks", scenario: "inbox", data: rich, setup: bookmarks, shows: &["bookmark-list"], sidebar: true },
    Case {
        name: "find-results",
        scenario: "inbox",
        data: rich,
        setup: find_results,
        shows: &["find-pills", "find-results", "hit:0"],
        sidebar: true,
    },
    Case { name: "find-autocomplete", scenario: "inbox", data: rich, setup: find_complete, shows: &["find-complete"], sidebar: true },
    Case { name: "find-calendar", scenario: "inbox", data: rich, setup: find_calendar, shows: &["find-calendar"], sidebar: true },
    Case {
        name: "find-errors",
        scenario: "inbox",
        data: rich,
        setup: find_errors,
        shows: &["find-error-0", "find-error-1"],
        sidebar: true,
    },
    Case {
        name: "open-hosts",
        scenario: "inbox",
        data: rich,
        setup: open_hosts,
        shows: &["hosts", "open-head", "close-idle", "open-badge"],
        sidebar: true,
    },
    Case {
        name: "details",
        scenario: "inbox",
        data: rich,
        setup: details,
        shows: &["details", "details-cwd", "details-branch", "details-note"],
        sidebar: false,
    },
    Case { name: "mode-menu", scenario: "inbox", data: rich, setup: mode_menu, shows: &["menu", "header-mode"], sidebar: false },
    Case { name: "settings", scenario: "inbox", data: rich, setup: settings, shows: &["settings", "settings-body"], sidebar: false },
    Case { name: "close-guard", scenario: "inbox", data: rich, setup: close_guard, shows: &["guard", "guard-confirm"], sidebar: false },
    Case {
        name: "sidebar-collapsed",
        scenario: "inbox",
        data: rich,
        setup: collapsed,
        shows: &["sidebar-rail", "sidebar-expand", "session-header"],
        sidebar: false,
    },
    Case { name: "sidebar-max", scenario: "inbox", data: rich, setup: widest, shows: &["sidebar", "session-header"], sidebar: false },
    Case { name: "empty", scenario: "empty", data: plain, setup: nothing, shows: &["empty-state"], sidebar: false },
];

/// A 120-character tag, on the first session beside its `bug`.
macro_rules! long_tag {
    () => {
        "an-extremely-long-tag-name-that-goes-on-and-on-to-check-that-chips-truncate-and-keep-their-remove-button-whole-and-seen!"
    };
}
const LONG_TAG: &str = long_tag!();
const LONG_CHIP: &str = concat!("chip:", long_tag!());

fn plain(_: &mut ScenarioData) {}

fn nothing(_: &mut Runtime<State>, _: (f32, f32)) {}

fn row(n: u32) -> String {
    format!("session:{}", ns(n))
}

/// Scrolls session `n`'s row into view and presses it.
fn open(rt: &mut Runtime<State>, n: u32) {
    reveal(rt, &row(n));
    click(rt, &row(n));
}

/// A worktree folder's name, as long as they get: what a row's project and the header's facts must give way to.
const LONG_PROJECT: &str = "claude-code-manager-monorepo-frontend-workspace-rewrite";

/// `inbox` with lineage (`0x10c` forked from `0x10a`, copied into `0x107`), the 120-character tag and a note on the
/// top row, and the sessions the cases open (`0x101`, `0x10c`) in a long-named worktree on a long branch.
fn rich(d: &mut ScenarioData) {
    for (child, refs) in [
        (0x10c, LineageRefs { forked_from: Some(sid(&ns(0x10a))), ..LineageRefs::default() }),
        (0x107, LineageRefs { copied_from: Some(sid(&ns(0x10c))), ..LineageRefs::default() }),
    ] {
        if let Some(r) = d.rows.iter_mut().find(|r| r.id.as_str() == ns(child)) {
            r.lineage = refs;
        }
    }
    d.meta.tags.push(TagDef { name: LONG_TAG.into(), color: "#db61a2".into(), archived: false });
    if let Some(meta) = d.meta.sessions.get_mut(ns(0x101).as_str()) {
        meta.tags.push(LONG_TAG.into());
        meta.note = Some("Flaky on CI only.".into());
    }
    assert_eq!(LONG_TAG.chars().count(), 120);
    for r in d.rows.iter_mut().filter(|r| [ns(0x101), ns(0x10c)].contains(&r.id.to_string())) {
        r.project = LONG_PROJECT.into();
        r.cwd = Some(format!("/Users/me/code/worktrees/{LONG_PROJECT}"));
        r.git_branch = Some("feature/rewrite-the-session-list-filters-and-their-menus".into());
    }
}

/// Opens the fork `0x10c`, then ⌘-clicks the two sessions waiting for an answer: a pick of three, all inside the
/// narrow window's list.
fn pick_three(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0x10c);
    for n in [0x103, 0x109] {
        reveal(rt, &row(n));
        click_with(rt, &row(n), CMD);
    }
}

/// Every filter the controls' line holds, set: the provider, a project naming one folder (so Open in Zed shows), a time
/// window and a tag, so each trigger draws in the accent and the ✕ shows.
fn filters_set(rt: &mut Runtime<State>, _: (f32, f32)) {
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

fn tag_menu(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0x101);
    click(rt, "filter-tags");
}

/// A right-click on the list's last visible row, a few points above the footer under it.
fn menu_at_bottom(rt: &mut Runtime<State>, _: (f32, f32)) {
    let Some((x, _)) = rt.find("session-list") else { panic!("no session list") };
    let [_, footer, _, _] = crate::support::rect(rt, "list-footer");
    right_click_at(rt, x, footer - BOTTOM_INSET);
}

const BOTTOM_INSET: f32 = 12.0;

fn tag_editor(rt: &mut Runtime<State>, _: (f32, f32)) {
    right_click(rt, &row(0x101));
    click(rt, "action-tags");
}

fn bookmarks(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0x10a);
    cmd(rt, '2');
}

fn search(rt: &mut Runtime<State>, query: &str) {
    cmd(rt, '3');
    type_text(rt, query);
}

/// Hits for a word, the second one opened so its card draws in the accent.
fn find_results(rt: &mut Runtime<State>, _: (f32, f32)) {
    search(rt, "the");
    press(rt, Key::Enter, Mods::default());
    rt.frame(0.0);
    click(rt, "hit:1");
}

fn find_complete(rt: &mut Runtime<State>, _: (f32, f32)) {
    search(rt, "login tag:");
}

fn find_calendar(rt: &mut Runtime<State>, _: (f32, f32)) {
    search(rt, "cookie before:2026-");
}

fn find_errors(rt: &mut Runtime<State>, _: (f32, f32)) {
    search(rt, "login before:2026-13-01 after:yesterday from:bot");
    press(rt, Key::Enter, Mods::default());
}

fn open_hosts(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0x105);
    cmd(rt, '4');
}

/// The header's Details popover on the long-named worktree's fork, with its note.
fn details(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0x101);
    click(rt, "header-details");
}

fn mode_menu(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0x101);
    click(rt, "header-mode");
}

fn settings(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0x101);
    cmd(rt, ',');
}

/// The window's close button while two hosts run and two wait for an answer.
fn close_guard(rt: &mut Runtime<State>, _: (f32, f32)) {
    rt.update(|s, tx| {
        close_request(s, tx);
    });
    rt.frame(0.0);
}

fn collapsed(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0x10b);
    cmd(rt, 'b');
}

fn widest(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0x10b);
    drag(rt, "sidebar-handle", WIDER);
}

/// Past the sidebar's widest, so the drag stops at what the window allows.
const WIDER: f32 = 900.0;
