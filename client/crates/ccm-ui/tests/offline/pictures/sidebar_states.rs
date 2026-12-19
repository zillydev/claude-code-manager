//! The sidebar's picture cases: Bookmarks with none yet, Find's legend under an empty field and its search that matches nothing, the Open
//! tab with no CLI and with another window's host under its caption, the project, time and provider filter menus (the project menu also
//! with core in two folders under its header, its list scrolling in its cap, and with a folder picked and pinned over a rule), the tag menu
//! with a pick pinned over a rule and archived tags under their header, "+ New"'s folder list (recent folders and every project, its
//! highlight on Settings' default project, and starting in a typed folder), a menu whose filter matches nothing, Open in Zed's failure under the filters for a folder that
//! is gone, a row's name as its inline rename field, a fork's origin badge under the pointer, rows with unsent
//! composer drafts, and rows of all three providers naming the model and effort each last ran on.

use ccm_domain::SessionState;
use ccm_ui::state::menus::item_key;
use ccm_ui::state::{Menu, Pick};

use super::{Case, plain};
use crate::support::{Replay, Seed, TestApp, click, cmd, inbox, menu_item, press, rect, rect_in, reveal, right_click, settle, type_text};
use crate::test_app::relocate;
use rune::{Key, Mods};

pub const CASES: [Case; 20] = [
    Case { name: "bookmarks-empty", seed: empty, setup: |app, _| cmd(&mut app.rt, '2'), shows: &["bookmarks-empty"], sidebar: true },
    Case { name: "find-legend", seed: inbox, setup: |app, _| cmd(&mut app.rt, '3'), shows: &["find-legend"], sidebar: true },
    Case { name: "find-none", seed: inbox, setup: find_none, shows: &["find-count"], sidebar: true },
    Case { name: "open-empty", seed: plain, setup: |app, _| cmd(&mut app.rt, '4'), shows: &["hosts-empty"], sidebar: true },
    Case { name: "open-other-windows", seed: other_seed, setup: other_windows, shows: &["group-here", "group-others"], sidebar: true },
    Case { name: "menu-project", seed: inbox, setup: |app, _| click(&mut app.rt, "filter-project"), shows: &["menu"], sidebar: true },
    Case {
        name: "menu-project-collide",
        seed: collide,
        setup: |app, _| click(&mut app.rt, "filter-project"),
        shows: &["menu", "menu-items"],
        sidebar: true,
    },
    Case { name: "menu-project-picked", seed: collide, setup: project_picked, shows: &["menu", "menu-rule-1"], sidebar: true },
    Case {
        name: "menu-tags-sections",
        seed: inbox,
        setup: tags_sections,
        shows: &["menu", "menu-rule-1", "menu-section-4"],
        sidebar: true,
    },
    Case { name: "menu-time", seed: inbox, setup: |app, _| click(&mut app.rt, "filter-time"), shows: &["menu"], sidebar: true },
    Case { name: "menu-provider", seed: inbox, setup: |app, _| click(&mut app.rt, "filter-provider"), shows: &["menu"], sidebar: true },
    Case { name: "menu-new-projects", seed: inbox, setup: new_projects, shows: &["menu", "menu-section-0"], sidebar: true },
    Case { name: "menu-new-folder", seed: docs_default, setup: new_folder, shows: &["menu", "menu-items"], sidebar: true },
    Case { name: "menu-new-typed", seed: inbox, setup: new_typed, shows: &["menu", "menu-items"], sidebar: true },
    Case { name: "menu-empty", seed: inbox, setup: menu_empty, shows: &["menu", "menu-empty"], sidebar: true },
    Case { name: "zed-error", seed: inbox, setup: zed_error, shows: &["zed-error", "open-in-zed"], sidebar: true },
    Case { name: "row-rename", seed: inbox, setup: row_rename, shows: &["rename-field"], sidebar: true },
    Case { name: "row-origin-hover", seed: plain, setup: origin_hover, shows: &["origin"], sidebar: true },
    Case { name: "row-drafts", seed: inbox, setup: row_drafts, shows: &["draft"], sidebar: true },
    Case { name: "row-models", seed: models, setup: models_listed, shows: &["model"], sidebar: true },
];

/// The captured sessions and Codex's beside them, every provider's models cached.
fn models() -> Seed {
    crate::chat::start_tabs::three_cached().with_codex()
}

fn models_listed(app: &mut TestApp, _: (f32, f32)) {
    app.pump_until("every provider's models", |rt| rt.state.data().infos.len() == 3);
}

fn empty() -> Seed {
    Seed::new().empty()
}

/// `inbox` with docs-site as Settings' default project.
fn docs_default() -> Seed {
    inbox().settings(|c| c.ui.default_project = "name:docs-site".into())
}

/// `inbox` with core's store session moved to `<root>/srv/core`, so two folders share the name.
fn collide() -> Seed {
    inbox().copy(|root, ids| relocate(root, &ids["inbox/store"], &root.join("srv/core")))
}

fn other_seed() -> Seed {
    let turn = Replay::new("claude-wire/turn-reply");
    inbox().replay("inbox/discovery", turn.clone()).replay("inbox/store", turn)
}

fn find_none(app: &mut TestApp, _: (f32, f32)) {
    cmd(&mut app.rt, '3');
    type_text(&mut app.rt, "zyzzyva");
    press(&mut app.rt, Key::Enter, Mods::default());
    app.pump_until("the empty answer", |rt| crate::support::elements(rt).text("find-count") == Some("No messages match"));
}

/// A second window over the same app starts `0x104`'s CLI, so this window's Open tab lists it under Other windows
/// beside its own four.
/// A host this window started and one another window did: the Open tab captions each group.
fn other_windows(app: &mut TestApp, _: (f32, f32)) {
    let (key, _other) = app.second_window(None);
    app.send_in(&key, "inbox/discovery", "Go on.");
    app.send("inbox/store", "Go on.");
    app.until_host("inbox/discovery", SessionState::Idle);
    app.until_host("inbox/store", SessionState::Idle);
    cmd(&mut app.rt, '4');
    settle(&mut app.rt);
}

/// The tag menu with archived tags shown and `feature` picked: pinned over a rule, `q3` last under Archived.
fn tags_sections(app: &mut TestApp, _: (f32, f32)) {
    click(&mut app.rt, "filter-tags");
    click(&mut app.rt, "menu-archived");
    let feature = menu_item(&app.rt, "feature");
    click(&mut app.rt, &feature);
}

/// Rename on the open row: its name a field holding the CLI's title, selected.
fn row_rename(app: &mut TestApp, _: (f32, f32)) {
    let row = app.row("inbox/discovery");
    reveal(&mut app.rt, &row);
    click(&mut app.rt, &row);
    right_click(&mut app.rt, &row);
    click(&mut app.rt, "action-rename");
    settle(&mut app.rt);
}

/// "+ New"'s folders with no project picked: the recent folders, then every project under its header.
fn new_projects(app: &mut TestApp, _: (f32, f32)) {
    click(&mut app.rt, "new-session");
    settle(&mut app.rt);
}

/// "+ New" under All projects with docs-site the default project: the folders, its highlight on docs-site's row.
fn new_folder(app: &mut TestApp, size: (f32, f32)) {
    let docs = app.listed("inbox/links").cwd.unwrap_or_default();
    app.rt.update(|s, _| s.set_project(None));
    new_projects(app, size);
    let rt = &app.rt;
    let items = rt.state.menu_items(Menu::NewSession);
    let at = rt.state.menu.cursor;
    assert!(at > 0, "the default project, not merely the first folder");
    assert_eq!(items.get(at).map(|i| &i.pick), Some(&Pick::Folder(ccm_ui::list::projects::Folder::local(docs))));
    assert_eq!(items.get(at).map(|i| i.label.as_str()), Some("docs-site"));
    let ([_, top, _, h], [_, menu_top, _, menu_h]) = (rect(rt, &item_key(at)), rect(rt, "menu"));
    assert!(top >= menu_top && top + h <= menu_top + menu_h, "the highlight is scrolled into view");
}

/// "+ New"'s folders, with a typed folder offered first ("Start in …").
fn new_typed(app: &mut TestApp, size: (f32, f32)) {
    new_projects(app, size);
    let rt = &mut app.rt;
    type_text(rt, "/tmp");
    let first = rt.state.open_menu_kind().and_then(|m| rt.state.menu_items(m).into_iter().next()).map(|i| i.label);
    assert_eq!(first.as_deref(), Some("Start in /tmp"));
}

/// One of core's two folders picked, the menu opened again over it.
fn project_picked(app: &mut TestApp, _: (f32, f32)) {
    let srv = app.root.join("srv/core").display().to_string();
    let rt = &mut app.rt;
    click(rt, "filter-project");
    let home = rt.state.shared().home().map(str::to_owned);
    let work = menu_item(rt, &ccm_ui::list::paths::abbreviate(&srv, home.as_deref()));
    click(rt, &work);
    click(rt, "filter-project");
}

fn menu_empty(app: &mut TestApp, _: (f32, f32)) {
    click(&mut app.rt, "filter-project");
    type_text(&mut app.rt, "zyzzyva");
}

/// Open in Zed on the one folder the project filter names, on a Mac without Zed.
/// The captured `/tmp/demo` sessions name a folder this Mac does not have: Open in Zed refuses it.
fn zed_error(app: &mut TestApp, _: (f32, f32)) {
    click(&mut app.rt, "filter-project");
    let demo = menu_item(&app.rt, "demo");
    click(&mut app.rt, &demo);
    click(&mut app.rt, "open-in-zed");
    app.pump_until("the refusal", |rt| crate::support::elements(rt).has("zed-error"));
}

/// The pointer over fork-a's "from" badge.
fn origin_hover(app: &mut TestApp, _: (f32, f32)) {
    let fork = app.row("lineage-family/fork-a");
    reveal(&mut app.rt, &fork);
    let [x, y, w, h] = rect_in(&app.rt, &fork, "origin");
    app.rt.pointer_move(x + w / 2.0, y + h / 2.0);
    settle(&mut app.rt);
}

/// Two unselected rows with unsent drafts (including a long project name) beside an open row that also holds a draft
/// (whose own row omits the icon while selected).
fn row_drafts(app: &mut TestApp, _: (f32, f32)) {
    for (name, text) in [
        ("inbox/long-names", "Check CI retry logic"),
        ("inbox/store", "Split out the index queries"),
        ("inbox/discovery", "Follow up on index"),
    ] {
        let row = app.row(name);
        reveal(&mut app.rt, &row);
        click(&mut app.rt, &row);
        click(&mut app.rt, "composer");
        type_text(&mut app.rt, text);
    }
    settle(&mut app.rt);
}
