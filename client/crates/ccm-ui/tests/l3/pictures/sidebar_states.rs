//! The sidebar's picture cases: Bookmarks with none yet, Find's legend under an empty field and its search that matches nothing, the Open
//! tab with no CLI and with another window's host under its caption, the project, time and provider filter menus (the project menu also
//! over nine projects, one split into folders under its header, its list scrolling in its cap, and with a folder picked and pinned over a
//! rule), the new-session ▾ and its folder list starting in a typed folder, a menu whose filter matches nothing, and Open in Zed's failure
//! under the filters.

use ccm_core::fake::ScenarioData;
use ccm_ui::State;
use rune::{Key, Mods, Runtime};

use super::{Case, backend};
use crate::session_rows::ns;
use crate::support::{click, cmd, menu_item, press, second_window, settle, sid, start_host, type_text};

pub const CASES: [Case; 14] = [
    Case {
        name: "bookmarks-empty",
        scenario: "empty",
        data: plain,
        setup: |rt, _| cmd(rt, '2'),
        shows: &["bookmarks-empty"],
        sidebar: true,
    },
    Case { name: "find-legend", scenario: "inbox", data: plain, setup: |rt, _| cmd(rt, '3'), shows: &["find-legend"], sidebar: true },
    Case { name: "find-none", scenario: "inbox", data: plain, setup: find_none, shows: &["find-count"], sidebar: true },
    Case { name: "open-empty", scenario: "idle", data: plain, setup: |rt, _| cmd(rt, '4'), shows: &["hosts-empty"], sidebar: true },
    Case {
        name: "open-other-windows",
        scenario: "inbox",
        data: plain,
        setup: other_windows,
        shows: &["group-here", "group-others"],
        sidebar: true,
    },
    Case {
        name: "menu-project",
        scenario: "inbox",
        data: plain,
        setup: |rt, _| click(rt, "filter-project"),
        shows: &["menu"],
        sidebar: true,
    },
    Case {
        name: "menu-project-collide",
        scenario: "inbox",
        data: crate::project_selector::crowded_projects,
        setup: |rt, _| click(rt, "filter-project"),
        shows: &["menu", "menu-items", "menu-section-1"],
        sidebar: true,
    },
    Case {
        name: "menu-project-picked",
        scenario: "inbox",
        data: crate::project_selector::crowded_projects,
        setup: project_picked,
        shows: &["menu", "menu-rule-1", "menu-section-2"],
        sidebar: true,
    },
    Case { name: "menu-time", scenario: "inbox", data: plain, setup: |rt, _| click(rt, "filter-time"), shows: &["menu"], sidebar: true },
    Case {
        name: "menu-provider",
        scenario: "inbox",
        data: plain,
        setup: |rt, _| click(rt, "filter-provider"),
        shows: &["menu"],
        sidebar: true,
    },
    Case {
        name: "menu-new-provider",
        scenario: "inbox",
        data: plain,
        setup: |rt, _| click(rt, "new-session-menu"),
        shows: &["menu", "menu-items"],
        sidebar: true,
    },
    Case { name: "menu-new-folder", scenario: "inbox", data: plain, setup: new_folder, shows: &["menu", "menu-items"], sidebar: true },
    Case { name: "menu-empty", scenario: "inbox", data: plain, setup: menu_empty, shows: &["menu", "menu-empty"], sidebar: true },
    Case { name: "zed-error", scenario: "inbox", data: plain, setup: zed_error, shows: &["zed-error", "open-in-zed"], sidebar: true },
];

fn plain(_: &mut ScenarioData) {}

fn find_none(rt: &mut Runtime<State>, _: (f32, f32)) {
    cmd(rt, '3');
    type_text(rt, "zyzzyva");
    press(rt, Key::Enter, Mods::default());
    rt.frame(0.0);
    assert_eq!(crate::support::elements(rt).text("find-count"), Some("No messages match"));
}

/// A second window over the same app starts `0x104`'s CLI, so this window's Open tab lists it under Other windows
/// beside its own four.
fn other_windows(rt: &mut Runtime<State>, _: (f32, f32)) {
    let (key, _other) = second_window(rt, None);
    start_host(&backend(), &sid(&ns(0x104)), &key);
    rt.frame(0.0);
    cmd(rt, '4');
    settle(rt);
}

/// The ▾'s Claude folders, with a typed folder offered first ("Start in …").
fn new_folder(rt: &mut Runtime<State>, _: (f32, f32)) {
    click(rt, "new-session-menu");
    let claude = menu_item(rt, "New Claude session…");
    click(rt, &claude);
    settle(rt);
    type_text(rt, "/tmp");
    let first = rt.state.open_menu_kind().and_then(|m| rt.state.menu_items(m).into_iter().next()).map(|i| i.label);
    assert_eq!(first.as_deref(), Some("Start in /tmp"));
}

/// One of core's two folders picked, the menu opened again over it.
fn project_picked(rt: &mut Runtime<State>, _: (f32, f32)) {
    click(rt, "filter-project");
    let work = menu_item(rt, "/fake/work/core");
    click(rt, &work);
    click(rt, "filter-project");
}

fn menu_empty(rt: &mut Runtime<State>, _: (f32, f32)) {
    click(rt, "filter-project");
    type_text(rt, "zyzzyva");
}

/// Open in Zed on the one folder the project filter names, on a Mac without Zed.
fn zed_error(rt: &mut Runtime<State>, _: (f32, f32)) {
    click(rt, "filter-project");
    let core = menu_item(rt, "core");
    click(rt, &core);
    backend().fail_zed(Some("Zed isn't installed".into()));
    click(rt, "open-in-zed");
    rt.frame(0.0);
}
