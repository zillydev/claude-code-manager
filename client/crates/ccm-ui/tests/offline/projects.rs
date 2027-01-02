//! The project selector over a registry, through real input and the backend that edits `registry.json`: what it lists and
//! filters by, its keys, the edits made in place, what "+ New" makes under each filter, and what rows and the header
//! call a session's project.

use ccm_core::persist::ConfigDir;
use ccm_domain::backend::composer::ComposerCommand;
use ccm_domain::backend::settings::FONT_SIZE_RANGE;
use ccm_ui::WindowShell;
use ccm_ui::list::ProjectPick;
use ccm_ui::list::projects::Folder;
use ccm_ui::list::registry::{PickerRow, RowKind};
use ccm_ui::state::chat::lazy::{LazyStep, LazyTarget};
use ccm_ui::state::menus::item_key;
use ccm_ui::state::projects::Inline;
use ccm_ui::state::{Menu, Pick, Tab};
use ccm_ui::tokens::palette;
use rune::{Key, Mods, Runtime};
use serde_json::json;

use crate::header_zed::opened;
use crate::registry::{
    LISTED, UNCLONED, all_stored, crowded_seed, edit_entry, folder, hold_repo, is_archived, newer_session, open_in, open_todos, pid,
    publish, put_away, ready, registry_seed, start, start_on, stored,
};
use crate::support::{
    Replay, TestApp, click, cmd, cmd_shift, elements, escape, focused, paints_in, press, rect, rect_in, reveal, settle, type_text,
};

/// Opens the selector once the registry is in.
pub fn open_picker(app: &mut TestApp) {
    ready(app);
    click(&mut app.rt, "filter-project");
    settle(&mut app.rt);
}

/// Presses the pill of `space` (`all` for every one).
pub fn pill(app: &mut TestApp, space: &str) {
    click(&mut app.rt, &format!("space-{space}"));
    settle(&mut app.rt);
}

/// Opens `repo`'s row by its chevron.
pub fn unfold(app: &mut TestApp, repo: &str) {
    assert_eq!(rows(app).iter().find(|r| r.label.name == repo).and_then(|r| r.open), Some(false), "{repo} is folded");
    let fold = row_key(app, repo).replace("menu-item", "project-fold");
    click(&mut app.rt, &fold);
    settle(&mut app.rt);
}

pub fn rows(app: &TestApp) -> Vec<PickerRow> {
    app.rt.state.session().picker_rows()
}

pub fn labels(app: &TestApp) -> Vec<String> {
    rows(app).iter().map(|r| r.label.text()).collect()
}

/// The key of the row labelled `label`.
pub fn row_key(app: &TestApp, label: &str) -> String {
    let at = labels(app).iter().position(|l| l == label);
    item_key(at.unwrap_or_else(|| panic!("no row {label:?} in {:#?}", labels(app))))
}

/// Wheels the open menu's list until `key` lies whole inside it.
pub fn scroll_to(rt: &mut Runtime<WindowShell>, key: &str) {
    for _ in 0..16 {
        let ([x, y, w, h], [_, ry, _, rh]) = (crate::support::rect(rt, "menu-items"), crate::support::rect(rt, key));
        let by = if ry < y { y - ry } else { (y + h - ry - rh).min(0.0) };
        if by == 0.0 {
            return;
        }
        rt.pointer_move(x + w / 2.0, y + h / 2.0);
        rt.wheel(x + w / 2.0, y + h / 2.0, by);
        settle(rt);
    }
    panic!("{key:?} never scrolled into the menu");
}

/// Opens the ⋯ menu of the row labelled `label` by hovering it and pressing its ⋯.
pub fn act(app: &mut TestApp, label: &str) {
    let row = row_key(app, label);
    scroll_to(&mut app.rt, &row);
    hover(&mut app.rt, &row);
    click(&mut app.rt, &row.replace("menu-item", "project-more"));
    settle(&mut app.rt);
}

/// Puts the pointer over `key`.
pub fn hover(rt: &mut Runtime<WindowShell>, key: &str) {
    let [x, y, w, h] = crate::support::rect(rt, key);
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    rt.frame(0.0);
}

/// Types `text` in a start screen's box and sends it.
pub fn send_first(app: &mut TestApp, text: &str) {
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, text);
    press(&mut app.rt, Key::Enter, Mods::default());
}

pub fn key(app: &mut TestApp, key: Key) {
    press(&mut app.rt, key, Mods::default());
    settle(&mut app.rt);
}

pub fn has(app: &TestApp, key: &str) -> bool {
    elements(&app.rt).has(key)
}

pub fn says(app: &TestApp, key: &str) -> String {
    elements(&app.rt).text(key).unwrap_or_else(|| panic!("no text {key:?}")).to_owned()
}

/// Each listed row's project as it draws, prefix and all.
fn shown_projects(app: &TestApp) -> Vec<String> {
    app.rt.state.session().visible().map(|r| app.rt.state.session().project_label(r).text()).collect()
}

pub fn project(name: &str) -> ProjectPick {
    ProjectPick::Project(pid(name))
}

#[test]
fn no_base_repo_or_knowledge_base_shows_in_the_list_the_selector_or_new() {
    let mut app = start(registry_seed());
    assert_eq!((app.rt.state.session().visible_len(), app.rt.state.session().listed_len()), (LISTED, LISTED));
    assert_eq!(says(&app, "count"), format!("{LISTED}/{LISTED} sessions"));
    let titles: Vec<&str> = app.rt.state.session().visible().map(|r| r.title.as_str()).collect();
    assert!(!titles.iter().any(|t| t.starts_with("Never listed")), "{titles:?}");

    open_picker(&mut app);
    let all = labels(&app);
    assert!(!all.contains(&"kb".to_owned()), "{all:#?}");
    assert_eq!(rows(&app)[0].when.as_deref(), Some(format!("{LISTED} sessions").as_str()));
    let repo = rows(&app).into_iter().find(|r| r.label.name == "claude-manager").unwrap();
    assert_eq!(repo.count.as_deref(), Some("5 sessions"), "its active workspaces', not archived ones, its main copy's, nor open-only ones");
    let repo = row_key(&app, "claude-manager");
    click(&mut app.rt, &repo);
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().visible_len(), 5);
    assert!(!app.rt.state.session().visible().any(|r| r.title == "Expire claims on archive"));

    for (pick, shown) in [(ProjectPick::Dir(Folder::local(folder(&app.root, "cm").display().to_string())), 0), (project("pkb"), 0)] {
        app.rt.update(|s, _| s.session_mut().set_project(Some(pick)));
        assert_eq!(app.rt.state.session().visible_len(), shown, "not even when an old setting names it");
        assert!(app.rt.state.session().filter_folder().is_none());
    }
    app.rt.update(|s, _| s.session_mut().set_project(None));
    click(&mut app.rt, "new-session");
    let offered: Vec<String> = app.rt.state.session().menu_items(Menu::NewSession).into_iter().map(|i| i.label).collect();
    assert!(!offered.iter().any(|l| l == "kb" || l.contains("in kb") || l.contains("acme-core")), "{offered:?}");
}

#[test]
fn a_pill_browses_without_filtering_and_two_presses_or_return_filter() {
    let mut app = start(registry_seed());
    open_picker(&mut app);
    pill(&mut app, "personal");
    assert_eq!(app.rt.state.session().open_menu_kind(), Some(Menu::Project));
    assert_eq!(
        (app.rt.state.session().filters.project.clone(), app.rt.state.session().visible_len()),
        (None, LISTED),
        "the list is untouched"
    );
    assert_eq!((rows(&app)[0].label.name.as_str(), app.rt.state.session().menu.cursor), ("All of Personal", 0));
    assert_eq!(says(&app, "filter-hint"), "↵ filter");
    key(&mut app, Key::Enter);
    assert_eq!(app.rt.state.session().filters.project, Some(ProjectPick::Space("personal".into())));
    assert_eq!((app.rt.state.session().open_menu_kind(), says(&app, "project-label").as_str()), (None, "Personal"));

    app.rt.update(|s, _| s.session_mut().set_project(None));
    open_picker(&mut app);
    for space in [Some("acme"), Some("personal"), None] {
        key(&mut app, Key::Tab);
        assert_eq!(app.rt.state.session().menu.picker.space.as_deref(), space, "⇥ walks the pills and wraps");
    }
    press(&mut app.rt, Key::Tab, Mods { shift: true, ..Mods::default() });
    assert_eq!(app.rt.state.session().menu.picker.space.as_deref(), Some("personal"));
    assert_eq!(app.rt.state.session().filters.project, None);

    let [x, y, w, h] = crate::support::rect(&app.rt, "space-acme");
    for _ in 0..2 {
        app.rt.pointer_down(x + w / 2.0, y + h / 2.0);
        app.rt.pointer_up(x + w / 2.0, y + h / 2.0);
    }
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().filters.project, Some(ProjectPick::Space("acme".into())), "a double press picks at once");
    assert_eq!(app.rt.state.session().open_menu_kind(), None);
}

#[test]
fn reopening_the_selector_under_a_space_filter_opens_on_that_space() {
    let mut app = start(registry_seed());
    open_picker(&mut app);
    pill(&mut app, "personal");
    key(&mut app, Key::Enter);
    assert_eq!(app.rt.state.session().filters.project, Some(ProjectPick::Space("personal".into())));

    open_picker(&mut app);
    assert_eq!(app.rt.state.session().menu.picker.space.as_deref(), Some("personal"));
    assert_eq!(
        (rows(&app)[0].label.name.as_str(), rows(&app)[0].checked, app.rt.state.session().menu.cursor),
        ("All of Personal", true, 0)
    );
    assert!(!has(&app, "filter-hint"), "already filtered to this space");
    let p = ccm_ui::tokens::palette(true);
    assert!(paints_in(&app.rt, "space-personal", p.picked) && !paints_in(&app.rt, "space-all", p.picked));

    // Browsing away and closing still reopens on the active space filter.
    pill(&mut app, "all");
    escape(&mut app.rt);
    cmd(&mut app.rt, 'p');
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().menu.picker.space.as_deref(), Some("personal"));

    // A space's Other row reopens on that space with Other checked and highlighted.
    let other = row_key(&app, "Other");
    scroll_to(&mut app.rt, &other);
    click(&mut app.rt, &other);
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().filters.project, Some(ProjectPick::Other { space: Some("personal".into()) }));
    open_picker(&mut app);
    assert_eq!(app.rt.state.session().menu.picker.space.as_deref(), Some("personal"));
    let lit = &rows(&app)[app.rt.state.session().menu.cursor];
    assert_eq!((lit.label.name.as_str(), lit.checked), ("Other", true));
    escape(&mut app.rt);

    // A workspace or repo reopens on its owning space with that row checked and highlighted.
    for (pick, space, label) in [
        (project("rune"), Some("personal"), "Rune Virtualizer"),
        (project("selector"), Some("personal"), "Selector Redesign"),
        (project("cm"), Some("personal"), "claude-manager"),
        (project("checkout"), Some("acme"), "Checkout timeout"),
        (
            ProjectPick::Dir(Folder::local(folder(&app.root, "cm").join("worktrees/usage-tiers").display().to_string())),
            Some("personal"),
            "claude-manager/worktrees/usage-tiers",
        ),
        (
            ProjectPick::Dir(Folder::local(app.root.join("scratch/rune-bench").display().to_string())),
            None,
            app.root.join("scratch/rune-bench").to_str().unwrap(),
        ),
    ] {
        app.rt.update(move |s, _| s.session_mut().set_project(Some(pick)));
        open_picker(&mut app);
        assert_eq!(app.rt.state.session().menu.picker.space.as_deref(), space, "{label}");
        let lit = &rows(&app)[app.rt.state.session().menu.cursor];
        assert_eq!((lit.label.name.as_str(), lit.checked), (label, true));
        escape(&mut app.rt);
    }

    // An unknown space falls back to All rather than an unselected empty view.
    app.rt.update(|s, _| s.session_mut().set_project(Some(ProjectPick::Space("gone".into()))));
    open_picker(&mut app);
    assert_eq!((app.rt.state.session().menu.picker.space.as_deref(), rows(&app)[0].label.name.as_str()), (None, "All spaces"));
}

/// The tooltip of the element keyed `key`.
fn help(app: &TestApp, key: &str) -> Option<String> {
    app.rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).and_then(|e| e.help)
}

#[test]
fn cmd_p_opens_the_selector_from_any_tab_and_closes_it() {
    let mut app = start(registry_seed());
    assert_eq!(help(&app, "filter-project").as_deref(), Some("Work filter (⌘P)"));
    cmd(&mut app.rt, '2');
    cmd(&mut app.rt, 'b');
    settle(&mut app.rt);
    assert!(app.rt.state.session().sidebar.collapsed && !has(&app, "filter-project"));
    cmd(&mut app.rt, 'p');
    settle(&mut app.rt);
    assert_eq!((app.rt.state.session().sidebar.tab, app.rt.state.session().sidebar.collapsed), (Tab::Sessions, false));
    assert_eq!(app.rt.state.session().open_menu_kind(), Some(Menu::Project));
    let ([_, top, ..], [_, y, _, h]) = (rect(&app.rt, "menu"), rect(&app.rt, "filter-project"));
    assert!((top - (y + h) - 4.0).abs() < 1.0, "hung under the filters: {top} under {}", y + h);
    type_text(&mut app.rt, "uuid");
    assert_eq!(labels(&app), ["claude-manager · UUID Projects"], "the query has the keys");
    cmd(&mut app.rt, 'p');
    settle(&mut app.rt);
    assert!(app.rt.state.session().open_menu_kind().is_none() && !has(&app, "menu"));

    // It takes another menu's place, and closes from inside an edit, which is dropped.
    click(&mut app.rt, "filter-tags");
    cmd(&mut app.rt, 'p');
    settle(&mut app.rt);
    assert_eq!((app.rt.state.session().open_menu_kind(), labels(&app)[0].as_str()), (Some(Menu::Project), "All spaces"), "afresh");
    let before = all_stored(&app);
    unfold(&mut app, "claude-manager");
    for edit in ["project-rename", "project-aliases"] {
        act(&mut app, "Selector Redesign");
        click(&mut app.rt, edit);
        type_text(&mut app.rt, "Never saved");
        cmd(&mut app.rt, 'p');
        settle(&mut app.rt);
        assert_eq!(app.rt.state.session().open_menu_kind(), None, "{edit}");
        cmd(&mut app.rt, 'p');
        settle(&mut app.rt);
        assert!(
            app.rt.state.session().menu.picker.inline.is_none() && focused(&app.rt).is_some_and(|k| k.contains("menu-query")),
            "{edit}"
        );
    }
    assert_eq!(all_stored(&app), before);
}

#[test]
fn cmd_p_closes_what_the_dock_has_open() {
    let mut app = start(registry_seed());
    let (row, session) = (app.row("session-2"), app.sid("session-2"));
    reveal(&mut app.rt, &row);
    click(&mut app.rt, &row);
    app.until_shown(&session);
    click(&mut app.rt, "composer");
    let option = Mods { alt: true, ..Mods::default() };
    let stash = |app: &mut TestApp| {
        cmd(&mut app.rt, 's');
        settle(&mut app.rt);
    };
    for popover in ["model", "slash", "stash"] {
        match popover {
            "model" => press(&mut app.rt, Key::Text("p".into()), option),
            "slash" => type_text(&mut app.rt, "/"),
            _ => {
                key(&mut app, Key::Backspace);
                for draft in ["first", "second"] {
                    type_text(&mut app.rt, draft);
                    stash(&mut app);
                }
                stash(&mut app);
            }
        }
        settle(&mut app.rt);
        let open = |app: &TestApp| {
            let chat = &app.rt.state.session().chat;
            [("model", chat.model.is_some()), ("slash", chat.slash.is_some()), ("stash", chat.stash.is_some())]
        };
        assert_eq!(open(&app).map(|(name, open)| open == (name == popover)), [true; 3], "only {popover} is open");
        cmd(&mut app.rt, 'p');
        settle(&mut app.rt);
        assert_eq!((app.rt.state.session().open_menu_kind(), open(&app).map(|o| o.1)), (Some(Menu::Project), [false; 3]), "{popover}");
        cmd(&mut app.rt, 'p');
        settle(&mut app.rt);
        assert!(app.rt.state.session().open_menu_kind().is_none() && open(&app).map(|o| o.1) == [false; 3], "{popover} stays closed");
        click(&mut app.rt, "composer");
    }
}

#[test]
fn the_legend_fits_one_line_and_wraps_between_hints_at_larger_text() {
    let (default, largest) = (ccm_domain::backend::settings::Config::default().typography.font_size, FONT_SIZE_RANGE.1);
    for size in [default, 15, largest] {
        let mut app = start(registry_seed().settings(move |c| c.typography.font_size = size));
        open_picker(&mut app);
        let [x, y, w, h] = rect(&app.rt, "projects-footer");
        let hints: Vec<_> = app.rt.elements().into_iter().filter(|e| e.path.contains("/projects-legend/") && e.text.is_some()).collect();
        let says: Vec<&str> = hints.iter().filter_map(|e| e.text.as_deref()).collect();
        assert_eq!(says, ["↑↓ move", "↵ pick", "⇥ space", "⌘K actions", "⌘⇧A archived", "esc close"], "{size}pt");
        let mut lines = std::collections::BTreeSet::new();
        for hint in &hints {
            let [hx, hy, hw, hh] = hint.rect;
            assert!(
                hx >= x && hx + hw <= x + w && hy >= y && hy + hh <= y + h,
                "{size}pt: {:?} {:?} in {:?}",
                hint.text,
                hint.rect,
                [x, y, w, h]
            );
            assert!(!hint.text_cut && hh < 2.0 * size as f32, "{size}pt: {:?} is whole, on one line of its own", hint.text);
            lines.insert(hy.round() as i32);
        }
        assert_eq!(lines.len(), if size == default { 1 } else { 2 }, "{size}pt: {lines:?}");
        let [_, my, _, mh] = rect(&app.rt, "menu");
        assert!(y + h <= my + mh, "{size}pt: the footer stays in the popover");
    }
}

#[test]
fn cmd_p_does_nothing_under_a_dialog() {
    let mut app = start(registry_seed());
    cmd(&mut app.rt, ',');
    settle(&mut app.rt);
    cmd(&mut app.rt, 'p');
    settle(&mut app.rt);
    assert!(has(&app, "settings-default-project") && app.rt.state.session().open_menu_kind().is_none(), "Settings keeps the keyboard");
    click(&mut app.rt, "settings-default-project");
    cmd(&mut app.rt, 'p');
    assert_eq!(app.rt.state.session().open_menu_kind(), Some(Menu::DefaultProject), "and so does a menu of its own");
    cmd(&mut app.rt, ',');
    settle(&mut app.rt);

    let (row, session) = (app.row("session-2"), app.sid("session-2"));
    reveal(&mut app.rt, &row);
    click(&mut app.rt, &row);
    app.until_shown(&session);
    cmd(&mut app.rt, '/');
    settle(&mut app.rt);
    assert!(app.rt.state.session().chat.keys_open);
    cmd(&mut app.rt, 'p');
    assert!(app.rt.state.session().chat.keys_open && app.rt.state.session().open_menu_kind().is_none(), "the keys sheet too");
    escape(&mut app.rt);
    cmd(&mut app.rt, 'p');
    assert_eq!(app.rt.state.session().open_menu_kind(), Some(Menu::Project));
}

#[test]
fn cmd_shift_a_toggles_archived_and_an_open_edit_keeps_its_row() {
    let mut app = start(registry_seed());
    cmd_shift(&mut app.rt, 'a');
    assert!(!app.rt.state.session().menu.picker.archived, "only the open selector hears it");
    open_picker(&mut app);
    pill(&mut app, "personal");
    unfold(&mut app, "claude-manager");
    assert_eq!(help(&app, "projects-archived").as_deref(), Some("Show archived work (⌘⇧A)"));
    assert!(elements(&app.rt).texts_under("projects-legend").contains(&"⌘⇧A archived"));
    cmd_shift(&mut app.rt, 'a');
    settle(&mut app.rt);
    assert!(app.rt.state.session().menu.picker.archived && labels(&app).contains(&"Todo Claims".into()));
    cmd_shift(&mut app.rt, 'A');
    assert!(!app.rt.state.session().menu.picker.archived && !labels(&app).contains(&"Todo Claims".into()));

    act(&mut app, "Rune Virtualizer");
    click(&mut app.rt, "project-rename");
    type_text(&mut app.rt, "Recycler");
    for archived in [true, false] {
        cmd_shift(&mut app.rt, 'a');
        settle(&mut app.rt);
        assert_eq!(
            (app.rt.state.session().menu.picker.archived, app.rt.state.session().menu.picker.field.text.as_str()),
            (archived, "Recycler")
        );
        assert_eq!(labels(&app)[app.rt.state.session().menu.cursor], "Rune Virtualizer", "the highlight follows its row");
        let ([_, y, _, h], [_, top, _, all]) = (rect(&app.rt, "project-name"), rect(&app.rt, "menu-items"));
        assert!(y >= top && y + h <= top + all, "the field is in view");
    }
    type_text(&mut app.rt, "!");
    key(&mut app, Key::Enter);
    app.pump_until("the name typed across both toggles", |rt| rt.state.session().picker_rows().iter().any(|r| r.label.name == "Recycler!"));

    cmd_shift(&mut app.rt, 'a');
    act(&mut app, "Todo Claims");
    click(&mut app.rt, "project-rename");
    type_text(&mut app.rt, "Never saved");
    cmd_shift(&mut app.rt, 'a');
    settle(&mut app.rt);
    assert!(app.rt.state.session().menu.picker.inline.is_none() && !has(&app, "project-name"), "its row went, and the edit with it");
    type_text(&mut app.rt, "uuid");
    assert_eq!(labels(&app), ["claude-manager · UUID Projects"], "the query has the keys again");
    assert_eq!(stored(&app, "claims")["name"], json!("Todo Claims"));
}

#[test]
fn cmd_shift_a_leaves_a_refusal_on_its_row_and_its_choice_made() {
    let mut app = refused();
    key(&mut app, Key::Tab);
    cmd_shift(&mut app.rt, 'a');
    settle(&mut app.rt);
    assert!(app.rt.state.session().menu.picker.archived && labels(&app).contains(&"Todo Claims".into()));
    assert!(has(&app, "project-blocked") && labels(&app)[app.rt.state.session().menu.cursor] == "Selector Redesign");
    assert!(!is_archived(&app, "selector"), "the toggle answers nothing");
    key(&mut app, Key::Enter);
    app.pump_until("the archive chosen before the toggle", |rt| elements(rt).has("archive-undo"));
    assert!(is_archived(&app, "selector"));
}

#[test]
fn the_pills_share_the_search_box_s_inset() {
    let mut app = start(registry_seed());
    open_picker(&mut app);
    let [menu, all, archived, query] = ["menu", "space-all", "projects-archived", "menu-query"].map(|k| rect(&app.rt, k));
    let inset = all[0] - menu[0];
    assert!(inset >= 8.0 && (all[1] - menu[1] - inset).abs() < 0.6, "as far from the top as from the side: {menu:?} {all:?}");
    assert!((query[0] - all[0]).abs() < 0.6, "{query:?} {all:?}");
    assert!((archived[0] + archived[2] - query[0] - query[2]).abs() < 0.6, "{archived:?} {query:?}");
}

#[test]
fn a_row_s_fold_and_actions_light_under_the_pointer_as_buttons_of_their_own() {
    let mut app = start(registry_seed());
    let p = ccm_ui::tokens::palette(true);
    open_picker(&mut app);
    let lit = row_key(&app, "claude-manager");
    for highlighted in [false, true] {
        if highlighted {
            app.rt.state.session_mut().menu.cursor = labels(&app).iter().position(|l| l == "claude-manager").unwrap();
            settle(&mut app.rt);
        }
        for button in ["project-fold", "project-more"] {
            let button = lit.replace("menu-item", button);
            hover(&mut app.rt, "menu-query");
            hover(&mut app.rt, &lit);
            assert!(!paints_in(&app.rt, &button, p.bg), "{button} at rest on a hovered row");
            let ([x, y, w, h], [_, ry, _, rh]) = (rect(&app.rt, &button), rect(&app.rt, &lit));
            assert!((w, h) == (20.0, 20.0) && y >= ry && y + h <= ry + rh, "{button} {x} {y} {w} {h} in {ry} {rh}");
            hover(&mut app.rt, &button);
            assert!(paints_in(&app.rt, &button, p.bg), "{button} under the pointer, highlighted: {highlighted}");
        }
    }
    let heights: Vec<f32> = (0..4).map(|at| rect(&app.rt, &item_key(at))[3]).collect();
    assert!(heights.iter().all(|h| (h - heights[0]).abs() < 0.6), "neither button makes its row taller: {heights:?}");
}

/// How opaque `child` draws in the row keyed `row`; none when it is not there.
fn shown(app: &TestApp, row: &str, child: &str) -> Option<f32> {
    let under = format!("/{row}/");
    let found = app.rt.elements().into_iter().find(|e| !e.exiting && e.path.contains(&under) && e.key.as_deref() == Some(child));
    found.map(|e| e.opacity)
}

#[test]
fn a_highlighted_or_picked_row_keeps_its_time_until_the_pointer_or_an_edit_is_on_it() {
    let mut app = start(registry_seed());
    start_on(&mut app, project("selector"));
    open_picker(&mut app);
    let row = row_key(&app, "Selector Redesign");
    let more = row.replace("menu-item", "project-more");
    let ends = |app: &TestApp| (shown(app, &row, "times"), shown(app, &row, &more));
    hover(&mut app.rt, "menu-query");
    settle(&mut app.rt);
    assert_eq!(item_key(app.rt.state.session().menu.cursor), row, "the pick is highlighted");
    assert_eq!(ends(&app), (Some(1.0), Some(0.0)), "and at rest shows its time alone");
    key(&mut app, Key::Up);
    key(&mut app, Key::Down);
    assert_eq!(ends(&app), (Some(1.0), Some(0.0)), "↑ and ↓ bring no ⋯ either");

    let time = rect_in(&app.rt, &row, "times");
    hover(&mut app.rt, &row);
    settle(&mut app.rt);
    assert_eq!(ends(&app), (Some(0.0), Some(1.0)), "the pointer trades one for the other");
    let button = rect(&app.rt, &more);
    assert!((time[0] + time[2] - button[0] - button[2]).abs() < 0.6, "at the same right edge: {time:?} {button:?}");
    app.rt.pointer_move(time[0] + 1.0, time[1] + time[3] / 2.0);
    settle(&mut app.rt);
    assert_eq!(ends(&app), (Some(0.0), Some(1.0)), "over where the time was too");

    hover(&mut app.rt, "menu-query");
    settle(&mut app.rt);
    cmd(&mut app.rt, 'k');
    settle(&mut app.rt);
    assert!(has(&app, "project-menu"), "⌘K opens the highlighted row's actions without the pointer");
    assert_eq!(ends(&app), (None, Some(1.0)), "its ⋯ shown while they are open");
    let (menu, button) = (rect(&app.rt, "project-menu"), rect(&app.rt, &more));
    assert!(menu[1] >= button[1] + button[3], "which they hang under: {menu:?} {button:?}");
    escape(&mut app.rt);
    settle(&mut app.rt);
    assert_eq!(ends(&app), (Some(1.0), Some(0.0)));
}

#[test]
fn the_check_follows_the_label_and_every_label_starts_by_the_chevrons() {
    let mut app = start(registry_seed());
    start_on(&mut app, project("selector"));
    open_picker(&mut app);
    let left = |app: &TestApp, label: &str| rect_in(&app.rt, &row_key(app, label), "label")[0];
    let (repo, child) = (left(&app, "claude-manager"), left(&app, "Selector Redesign"));
    for label in ["All of Personal", "workbench", "Rune Virtualizer"] {
        assert!((left(&app, label) - repo).abs() < 0.6, "{label} lines up with the repos");
    }
    assert!((child - repo - 8.0).abs() < 0.6, "a workspace is one step in: {child} from {repo}");
    let chevron = rect(&app.rt, &row_key(&app, "claude-manager").replace("menu-item", "project-fold"));
    assert!((0.0..8.0).contains(&(repo - chevron[0] - chevron[2])), "{chevron:?} then {repo}");

    let row = row_key(&app, "Selector Redesign");
    let (label, check) = (rect_in(&app.rt, &row, "label"), rect_in(&app.rt, &row, "check"));
    assert!((check[0] - label[0] - label[2] - 8.0).abs() < 0.6, "{check:?} right after {label:?}");
    let checks = app.rt.elements().into_iter().filter(|e| e.key.as_deref() == Some("check")).count();
    assert_eq!(checks, 1, "no other row keeps room for one");

    // An edit's field or box stands where the label it edits does, under a repo or not.
    for label in ["Selector Redesign", "Rune Virtualizer"] {
        let x = left(&app, label);
        for (edit, field) in [("project-rename", "project-name"), ("project-aliases", "alias-box")] {
            act(&mut app, label);
            click(&mut app.rt, edit);
            settle(&mut app.rt);
            let at = rect(&app.rt, field)[0];
            assert!((at - x).abs() < 0.6, "{label}'s {field} at {at}, its label at {x}");
            escape(&mut app.rt);
            settle(&mut app.rt);
        }
    }
}

/// Filters by Proj Backlog, its name and its alias made longer than a row.
pub fn lengthen(app: &mut TestApp) {
    ready(app);
    edit_entry(app, "backlog", |p| {
        p["name"] = json!("Sort the whole backlog by age and by whoever claimed it last");
        p["aliases"] = json!(["proj-todo-with-a-long-tail-nobody-would-type-twice"]);
    });
    start_on(app, project("backlog"));
}

#[test]
fn a_long_name_and_alias_give_way_to_the_check_and_the_time() {
    let mut app = start(registry_seed());
    lengthen(&mut app);
    open_picker(&mut app);
    for query in ["", "proj-todo"] {
        type_text(&mut app.rt, query);
        settle(&mut app.rt);
        let at = rows(&app).iter().position(|r| r.project.as_deref() == Some(&pid("backlog"))).unwrap();
        let row = item_key(at);
        scroll_to(&mut app.rt, &row);
        let shown: &[&str] = if query.is_empty() { &["label", "check", "times"] } else { &["label", "check", "alias", "times"] };
        let parts: Vec<[f32; 4]> = shown.iter().map(|part| rect_in(&app.rt, &row, part)).collect();
        for pair in parts.windows(2) {
            assert!(pair[0][0] + pair[0][2] <= pair[1][0], "{query:?}: one after another, none crossing: {parts:?}");
        }
        assert_eq!(parts[1][2], 12.0, "{query:?}: the check is whole");
        let [x, _, w, _] = rect(&app.rt, &row);
        assert!(parts.iter().all(|p| p[0] >= x && p[0] + p[2] <= x + w - 12.0 + 0.6), "{query:?}: {parts:?} in {x} {w}");
        assert!(parts[0][2] > 60.0, "{query:?}: the name still reads: {parts:?}");
    }
}

/// The repos whose workspaces the selector lists.
fn unfolded(app: &TestApp) -> Vec<String> {
    rows(app).into_iter().filter(|r| r.kind == RowKind::Repo && r.open == Some(true)).map(|r| r.label.text()).collect()
}

#[test]
fn the_selector_opens_unfolded_around_the_picked_repo_alone() {
    let mut app = start(registry_seed());
    let reopen = |app: &mut TestApp| {
        escape(&mut app.rt);
        open_picker(app);
        unfolded(app)
    };
    open_picker(&mut app);
    assert!(unfolded(&app).is_empty(), "nothing is picked");
    let repo = row_key(&app, "workbench");
    click(&mut app.rt, &repo);
    settle(&mut app.rt);
    open_picker(&mut app);
    assert_eq!(unfolded(&app), ["workbench"], "though claude-manager has newer sessions");
    newer_session(&mut app, "selector");
    settle(&mut app.rt);
    assert_eq!(unfolded(&app), ["workbench"], "nor does a new one open its repo");

    let fold = row_key(&app, "workbench").replace("menu-item", "project-fold");
    click(&mut app.rt, &fold);
    settle(&mut app.rt);
    assert!(reopen(&mut app).is_empty(), "closed by hand, it stays closed");
    start_on(&mut app, project("selector"));
    assert_eq!(reopen(&mut app), ["claude-manager"], "around a picked workspace");
    start_on(&mut app, project("wb"));
    assert_eq!(reopen(&mut app), ["workbench"], "picked again, it opens again");
}

#[test]
fn arrows_fold_repos_and_the_toggle_resets_when_the_popover_reopens() {
    let mut app = start(registry_seed());
    open_picker(&mut app);
    pill(&mut app, "personal");
    key(&mut app, Key::Down);
    key(&mut app, Key::Right);
    assert!(labels(&app).contains(&"UUID Projects".into()) && !labels(&app).contains(&"Proj KB Audit".into()));
    key(&mut app, Key::Left);
    assert!(!labels(&app).contains(&"UUID Projects".into()));
    let workbench = labels(&app).iter().position(|l| l == "workbench").unwrap();
    while app.rt.state.session().menu.cursor < workbench {
        key(&mut app, Key::Down);
    }
    key(&mut app, Key::Right);
    assert!(labels(&app).contains(&"Proj KB Audit".into()));
    key(&mut app, Key::Down);
    key(&mut app, Key::Left);
    assert_eq!(rows(&app)[app.rt.state.session().menu.cursor].label.name, "workbench", "← from a workspace folds its repo");
    click(&mut app.rt, "projects-archived");
    assert!(labels(&app).contains(&"Todo CLI Trial".into()));
    escape(&mut app.rt);
    assert_eq!(app.rt.state.session().open_menu_kind(), None);
    open_picker(&mut app);
    assert!(!app.rt.state.session().menu.picker.archived && app.rt.state.session().menu.picker.space.is_none());
}

#[test]
fn repos_without_workspaces_unfold_by_key_and_press_and_fold_away_when_the_popover_reopens() {
    let mut app = start(crowded_seed());
    open_picker(&mut app);
    pill(&mut app, "personal");
    let more = row_key(&app, "38 more repos");
    scroll_to(&mut app.rt, &more);
    let folded = labels(&app).len();
    click(&mut app.rt, &more);
    settle(&mut app.rt);
    assert_eq!(
        (labels(&app).len(), app.rt.state.session().open_menu_kind()),
        (folded + 38, Some(Menu::Project)),
        "a press unfolds, and picks nothing"
    );
    let at = labels(&app).iter().position(|l| l == "38 more repos").unwrap();
    app.rt.state.session_mut().menu.cursor = at;
    key(&mut app, Key::Enter);
    assert_eq!(labels(&app).len(), folded);
    key(&mut app, Key::Right);
    for _ in 0..3 {
        key(&mut app, Key::Down);
    }
    assert_eq!(labels(&app)[app.rt.state.session().menu.cursor], "browser-pool");
    key(&mut app, Key::Left);
    assert_eq!((app.rt.state.session().menu.cursor, labels(&app).len()), (at, folded), "← from a repo inside goes up and closes it");
    key(&mut app, Key::Right);
    act(&mut app, "homelab");
    assert!(has(&app, "project-archive") && !has(&app, "project-rename"));
    for _ in 0..2 {
        escape(&mut app.rt);
    }

    open_picker(&mut app);
    pill(&mut app, "personal");
    assert_eq!(labels(&app).len(), folded, "closed afresh");
    let more = row_key(&app, "38 more repos");
    scroll_to(&mut app.rt, &more);
    click(&mut app.rt, &more);
    let repo = row_key(&app, "homelab");
    scroll_to(&mut app.rt, &repo);
    click(&mut app.rt, &repo);
    settle(&mut app.rt);
    assert_eq!(says(&app, "project-label"), "homelab");
    open_picker(&mut app);
    let rows = rows(&app);
    assert!(
        rows[app.rt.state.session().menu.cursor].checked && rows[app.rt.state.session().menu.cursor].child,
        "open around the pick, which is highlighted"
    );
    escape(&mut app.rt);
    click(&mut app.rt, "filters-clear");
    click(&mut app.rt, "new-session");
    type_text(&mut app.rt, "homel");
    let offered: Vec<Pick> = app.rt.state.session().menu_items(Menu::NewSession).into_iter().map(|i| i.pick).collect();
    assert!(matches!(&offered[0], Pick::Lazy(target) if target.repo.is_some()), "+ New finds a folded repo: {offered:?}");
}

/// A repo's label, its short name in the registry, and what its ⋯ offers under Open in Zed.
const REPO_MENUS: [(&str, &str, &str); 2] = [("claude-manager", "cm", "Archive"), ("legacy-tauri", "tauri", "Unarchive")];

/// Opens the selector on Personal with its archived rows listed.
fn open_archived(app: &mut TestApp) {
    open_picker(app);
    pill(app, "personal");
    click(&mut app.rt, "projects-archived");
    settle(&mut app.rt);
}

/// Opens the ⋯ menu of the row labelled `label` with ⌘K.
fn act_by_key(app: &mut TestApp, label: &str) {
    app.rt.state.session_mut().menu.cursor = labels(app).iter().position(|l| l == label).unwrap();
    cmd(&mut app.rt, 'k');
    settle(&mut app.rt);
    assert!(has(app, "project-menu"), "{label}");
}

#[test]
fn a_repos_menu_opens_its_main_copy_in_zed_and_closes_the_selector() {
    let mut app = start(registry_seed());
    for (at, (label, name, away)) in REPO_MENUS.into_iter().enumerate() {
        let there = folder(&app.root, name);
        open_archived(&mut app);
        act(&mut app, label);
        assert_eq!(elements(&app.rt).texts_under("project-menu"), ["Open in Zed", away], "{label}");
        let item = format!("project-{}", away.to_lowercase());
        let [zed, rule, last] = ["project-zed", "project-menu-rule", &item].map(|key| rect(&app.rt, key));
        assert!(zed[1] + zed[3] <= rule[1] && rule[1] + rule[3] <= last[1], "{label}: a rule between them: {zed:?} {rule:?} {last:?}");
        assert!((zed[3] - last[3]).abs() < 0.1, "{label}: items of one height");
        click(&mut app.rt, "project-zed");
        opened(&mut app, &there, 2 * at + 1);
        settle(&mut app.rt);
        assert!(app.rt.state.session().open_menu_kind().is_none() && !has(&app, "menu") && !has(&app, "project-menu"), "{label}");

        open_archived(&mut app);
        act_by_key(&mut app, label);
        key(&mut app, Key::Enter);
        opened(&mut app, &there, 2 * at + 2);
        assert!(app.rt.state.session().open_menu_kind().is_none() && !has(&app, "menu"), "{label}: ⌘K then ↵ does the same");
        assert_eq!(app.rt.state.session().filters.project, None, "{label}: it picks nothing");
        assert_eq!(is_archived(&app, name), away == "Unarchive", "{label}: nor is it put away or brought back");
    }
}

#[test]
fn arrows_cross_the_rule_in_a_repos_menu_and_return_takes_the_lit_item() {
    let mut app = start(registry_seed());
    let lit = |app: &TestApp, key: &str| paints_in(&app.rt, key, palette(true).highlight);
    for (label, name, away) in REPO_MENUS {
        open_archived(&mut app);
        act_by_key(&mut app, label);
        let item = format!("project-{}", away.to_lowercase());
        // Past either end the highlight stays where it is.
        for (step, on) in [(Key::Up, 0), (Key::Down, 1), (Key::Down, 1), (Key::Up, 0), (Key::Down, 1)] {
            key(&mut app, step);
            assert_eq!(app.rt.state.session().inline_on(&pid(name)), Some(&Inline::Menu { cursor: on }), "{label}");
            assert_eq!((lit(&app, "project-zed"), lit(&app, &item)), (on == 0, on == 1), "{label}");
        }
        let was = is_archived(&app, name);
        key(&mut app, Key::Enter);
        app.pump_until("the registry's answer", |rt| {
            rt.state.session().data().projects.repo(&pid(name)).is_some_and(|r| r.archived_at_ms.is_some() != was)
        });
        assert!(app.opener.effects().is_empty(), "{label}: nothing opened in Zed");
        assert_eq!(app.rt.state.session().open_menu_kind(), Some(Menu::Project), "{label}: the selector stays for its undo");
        escape(&mut app.rt);
        settle(&mut app.rt);
    }
}

#[test]
fn a_workspaces_menu_has_no_open_in_zed() {
    let mut app = start(registry_seed());
    open_archived(&mut app);
    unfold(&mut app, "claude-manager");
    for (label, last) in
        [("Selector Redesign", "Archive"), ("Todo Claims", "Unarchive"), ("Shared Hooks", "Archive"), ("Todo CLI Trial", "Unarchive")]
    {
        act(&mut app, label);
        let offered = elements(&app.rt).texts_under("project-menu").join("|");
        assert!(offered.starts_with("Rename|") && offered.ends_with(last) && !offered.contains("Zed"), "{label}: {offered}");
        escape(&mut app.rt);
        settle(&mut app.rt);
    }
}

#[test]
fn a_repo_with_no_main_copy_on_disk_says_so_once_the_selector_closed() {
    let mut app = start(registry_seed());
    open_picker(&mut app);
    act(&mut app, "switchboard");
    click(&mut app.rt, "project-zed");
    app.pump_until("the refusal", |rt| elements(rt).has("zed-error"));
    settle(&mut app.rt);
    let gone = format!("{} no longer exists", folder(&app.root, UNCLONED).display());
    assert_eq!(elements(&app.rt).texts_under("zed-error"), [gone.as_str()]);
    assert!(app.rt.state.session().open_menu_kind().is_none() && app.opener.effects().is_empty());
}

#[test]
fn other_folders_filter_together_or_alone_and_take_no_actions() {
    let mut app = start(registry_seed());
    open_picker(&mut app);
    let other = row_key(&app, "Other");
    scroll_to(&mut app.rt, &other);
    click(&mut app.rt, &other.replace("menu-item", "project-fold"));
    settle(&mut app.rt);
    let strays: Vec<PickerRow> = rows(&app).into_iter().skip_while(|r| r.label.name != "Other").collect();
    assert_eq!(
        strays.iter().map(|r| r.label.name.as_str()).collect::<Vec<_>>(),
        ["Other", "claude-manager/worktrees/usage-tiers", app.root.join("scratch/rune-bench").to_str().unwrap()]
    );
    assert!(strays.iter().all(|r| r.project.is_none()));
    let stray = row_key(&app, "claude-manager/worktrees/usage-tiers");
    // A mono glyph is 0.6 em wide, so the path's width says its size: 11pt at the default text, as every row's is.
    let em = rect_in(&app.rt, &stray, "label")[2] / strays[1].label.name.chars().count() as f32 / 0.6;
    assert!((em - 11.0).abs() < 0.4, "{em}pt");
    app.rt.state.session_mut().menu.cursor = labels(&app).len() - 1;
    cmd(&mut app.rt, 'k');
    assert!(app.rt.state.session().menu.picker.inline.is_none(), "⌘K opens nothing on a folder");

    scroll_to(&mut app.rt, &other);
    click(&mut app.rt, &other);
    assert_eq!(
        (app.rt.state.session().filters.project.clone(), app.rt.state.session().visible_len()),
        (Some(ProjectPick::Other { space: None }), 2)
    );
    assert!(app.rt.state.session().filter_folder().is_none(), "the group is no one folder");
    app.rt.update(|s, _| s.session_mut().set_project(strays[1].pick.clone()));
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().visible_len(), 1);
    assert!(app.rt.state.session().filter_folder().is_some(), "a single stray folder is");
}

#[test]
fn a_filter_names_a_folder_for_any_one_workspace_or_folder_and_for_nothing_wider() {
    let mut app = start(registry_seed());
    assert!(app.rt.state.session().filter_folder().is_none(), "All is no one folder");
    let stray = Folder::local(app.root.join("scratch/rune-bench").display().to_string());
    let kb = Folder::local(folder(&app.root, "pkb").display().to_string());
    let check = |app: &mut TestApp, pick: ProjectPick, shown: bool| {
        let says = format!("{pick:?}");
        app.rt.update(|s, _| s.session_mut().set_project(Some(pick)));
        settle(&mut app.rt);
        assert_eq!(app.rt.state.session().filter_folder().is_some(), shown, "{says}");
        assert!(!has(app, "open-in-zed"), "{says}: the sidebar opens nothing in Zed");
    };
    for name in ["uuid", "hooks", "rune", "checkout", "claims", "todocli"] {
        check(&mut app, project(name), true);
    }
    check(&mut app, ProjectPick::Dir(stray), true);
    for name in ["cm", "tauri", "core", "pkb"] {
        check(&mut app, project(name), false);
    }
    check(&mut app, ProjectPick::Dir(kb), false);
    for pick in
        [ProjectPick::Space("personal".into()), ProjectPick::Other { space: None }, ProjectPick::Other { space: Some("personal".into()) }]
    {
        check(&mut app, pick, false);
    }
}

#[test]
fn an_archived_workspace_and_one_of_an_archived_repo_keep_their_folder_and_start_nothing() {
    let mut app = start(registry_seed());
    put_away(&mut app, "cm");
    for name in ["claims", "uuid"] {
        app.rt.update(|s, _| s.session_mut().set_project(Some(project(name))));
        settle(&mut app.rt);
        let there = folder(&app.root, name);
        assert_eq!(app.rt.state.session().filter_folder(), Some(Folder::local(there.display().to_string())), "{name}");
        click(&mut app.rt, "new-session");
        settle(&mut app.rt);
        assert!(has(&app, "start-refused") && app.rt.state.session().fresh_session().is_none(), "{name}: no session starts there");
    }
}

#[test]
fn a_rename_keeps_the_old_name_as_an_alias_and_an_empty_or_unchanged_one_does_nothing() {
    let mut app = start(registry_seed());
    open_picker(&mut app);
    pill(&mut app, "personal");
    unfold(&mut app, "claude-manager");
    let before = all_stored(&app);
    act(&mut app, "Selector Redesign");
    click(&mut app.rt, "project-rename");
    assert_eq!(says(&app, "project-name-note"), "Keeps Selector Redesign as an alias");
    key(&mut app, Key::Enter);
    assert!(app.rt.state.session().menu.picker.inline.is_none());
    act(&mut app, "Selector Redesign");
    click(&mut app.rt, "project-rename");
    key(&mut app, Key::Backspace);
    key(&mut app, Key::Enter);
    act(&mut app, "Selector Redesign");
    click(&mut app.rt, "project-rename");
    type_text(&mut app.rt, "Never saved");
    escape(&mut app.rt);
    assert_eq!(app.rt.state.session().open_menu_kind(), Some(Menu::Project), "esc leaves the field, not the popover");
    assert_eq!(all_stored(&app), before);

    act(&mut app, "Selector Redesign");
    click(&mut app.rt, "project-rename");
    type_text(&mut app.rt, "Project Selector");
    key(&mut app, Key::Enter);
    app.pump_until("the new name", |rt| rt.state.session().picker_rows().iter().any(|r| r.label.name == "Project Selector"));
    let p = stored(&app, "selector");
    assert_eq!((&p["name"], &p["aliases"]), (&json!("Project Selector"), &json!(["picker", "2e41", "Selector Redesign"])));

    act(&mut app, "New workspace");
    key(&mut app, Key::Enter);
    assert_eq!(says(&app, "project-name-note"), "A name you type is never replaced by the AI title");
    type_text(&mut app.rt, "Fonts");
    key(&mut app, Key::Enter);
    app.pump_until("its first name", |rt| rt.state.session().picker_rows().iter().any(|r| r.label.name == "Fonts"));
    assert_eq!(stored(&app, "blank")["aliases"], json!([]));
    assert_eq!(app.rt.state.session().open_menu_kind(), Some(Menu::Project), "the popover stays");
}

#[test]
fn aliases_add_and_go_by_key_or_press_and_another_project_s_is_refused_in_place() {
    let mut app = start(registry_seed());
    open_picker(&mut app);
    pill(&mut app, "personal");
    unfold(&mut app, "claude-manager");
    act(&mut app, "Selector Redesign");
    click(&mut app.rt, "project-aliases");
    assert!(says(&app, "project-folder").ends_with(&pid("selector")));
    let before = all_stored(&app);
    type_text(&mut app.rt, "ccm todo");
    key(&mut app, Key::Enter);
    app.pump_until("the refusal", |rt| elements(rt).has("alias-refused"));
    assert_eq!(says(&app, "alias-refused"), "“ccm todo” already names CCM Todo");
    assert_eq!(all_stored(&app), before);
    key(&mut app, Key::Backspace);
    assert!(!has(&app, "alias-refused"), "typing on takes it away");
    while !app.rt.state.session().menu.picker.field.text.is_empty() {
        key(&mut app, Key::Backspace);
    }
    type_text(&mut app.rt, "proj-sel");
    key(&mut app, Key::Enter);
    app.pump_until("the new chip", |rt| elements(rt).has("alias:proj-sel"));
    // The registry's change comes ahead of the answer that clears the field.
    app.pump_until("the field ready for the next", |rt| rt.state.session().menu.picker.field.text.is_empty());
    key(&mut app, Key::Backspace);
    app.pump_until("the last chip gone", |rt| !elements(rt).has("alias:proj-sel"));
    let remove = crate::support::rect_in(&app.rt, "alias:picker", "remove");
    let (x, y) = (remove[0] + remove[2] / 2.0, remove[1] + remove[3] / 2.0);
    app.rt.pointer_down(x, y);
    app.rt.pointer_up(x, y);
    app.pump_until("the pressed chip gone", |rt| !elements(rt).has("alias:picker"));
    assert_eq!(stored(&app, "selector")["aliases"], json!(["2e41"]));
}

#[test]
fn an_archive_goes_at_once_and_undo_brings_it_back() {
    let mut app = start(registry_seed());
    open_todos(&app, "cm", &[("aaaaaa", "A repo's todo never holds it")]);
    for (name, label) in [("rune", "Rune Virtualizer"), ("cm", "claude-manager")] {
        open_picker(&mut app);
        pill(&mut app, "personal");
        act(&mut app, label);
        assert_eq!(has(&app, "project-rename"), name == "rune", "a repo's names come from GitHub");
        for _ in 0..3 {
            key(&mut app, Key::Down);
        }
        key(&mut app, Key::Enter);
        app.pump_until("the undo", |rt| elements(rt).has("archive-undo"));
        assert_eq!(says(&app, "archived-says"), format!("Archived {label}"));
        assert!(!labels(&app).contains(&label.to_owned()) && is_archived(&app, name));
        click(&mut app.rt, "archive-undo");
        app.pump_until("it back", |rt| {
            !elements(rt).has("archive-undo") && rt.state.session().picker_rows().iter().any(|r| r.label.name == label)
        });
        assert!(!is_archived(&app, name));
        escape(&mut app.rt);
    }
}

/// Everything in a refusal's card starts where its title does.
fn one_left_edge(app: &TestApp, keys: &[&str]) {
    starts_at(app, "blocked-title", keys);
}

/// Each of `keys` starts where `edge` does.
fn starts_at(app: &TestApp, edge: &str, keys: &[&str]) {
    let at = rect(&app.rt, edge)[0];
    for key in keys {
        assert!((rect(&app.rt, key)[0] - at).abs() < 0.6, "{key} at {} under {edge} at {at}", rect(&app.rt, key)[0]);
    }
}

#[test]
fn a_checkout_opened_under_another_name_says_whose_it_is() {
    let mut app = start(registry_seed());
    let checkout = open_in(&app, "cm", "selector");
    let renamed = checkout.with_file_name("api");
    let main = folder(&app.root, "cm");
    let moved = std::process::Command::new("git").current_dir(main).args(["worktree", "move"]).args([&checkout, &renamed]).status();
    assert!(moved.unwrap().success());
    std::fs::write(renamed.join("draft.txt"), "unsaved").unwrap();
    open_picker(&mut app);
    unfold(&mut app, "claude-manager");
    act(&mut app, "Selector Redesign");
    click(&mut app.rt, "project-archive");
    app.pump_until("the refusal", |rt| elements(rt).has("project-blocked"));
    assert_eq!(says(&app, "copy:worktrees/api"), "worktrees/api (claude-manager) · uncommitted changes");
}

#[test]
fn open_todos_refuse_an_archive_until_it_is_forced() {
    let mut app = start(registry_seed());
    crate::registry::mixed_todos(&app, "selector");
    open_picker(&mut app);
    pill(&mut app, "personal");
    unfold(&mut app, "claude-manager");
    let refuse = |app: &mut TestApp| {
        act(app, "Selector Redesign");
        click(&mut app.rt, "project-archive");
        app.pump_until("the refusal", |rt| elements(rt).has("project-blocked"));
    };
    refuse(&mut app);
    assert_eq!(says(&app, "blocked-title"), "Not archived yet: 2 open todos");
    assert!(has(&app, "board:2e41aa") && has(&app, "board:7c0abb"));
    assert!(has(&app, "group:In this workspace") && has(&app, "group:Claimed from elsewhere"));
    assert!(elements(&app.rt).texts_under("move-all").contains(&"Move to claude-manager"));
    assert_eq!(says(&app, "blocked-force"), "Archive anyway keeps 1 todo inside and releases 1 claim.");
    starts_at(&app, "group:In this workspace", &["group:Claimed from elsewhere", "project-keep", "blocked-force"]);
    key(&mut app, Key::Enter);
    assert!(!has(&app, "project-blocked"), "↵ keeps the workspace");
    refuse(&mut app);
    escape(&mut app.rt);
    assert_eq!((has(&app, "project-blocked"), app.rt.state.session().open_menu_kind()), (false, Some(Menu::Project)));
    assert!(!is_archived(&app, "selector"));
    refuse(&mut app);
    key(&mut app, Key::Tab);
    key(&mut app, Key::Enter);
    app.pump_until("the forced archive", |rt| elements(rt).has("archive-undo"));
    assert!(is_archived(&app, "selector"));
}

#[test]
fn a_session_still_working_refuses_an_archive_that_nothing_forces() {
    let mut app = start(registry_seed());
    open_picker(&mut app);
    pill(&mut app, "personal");
    unfold(&mut app, "claude-manager");
    act(&mut app, "UUID Projects");
    click(&mut app.rt, "project-archive");
    app.pump_until("busy refusal", |rt| elements(rt).has("working:0"));
    assert_eq!(says(&app, "blocked-title"), "Not archived — 1 session is still working");
    assert_eq!(says(&app, "working:0"), "Link repos to old worktrees");
    assert!(!has(&app, "working:1"), "its idle session holds nothing up");
    assert_eq!(elements(&app.rt).label("project-keep"), Some("OK"), "with nothing to choose between");
    assert!(!has(&app, "project-force"));
    one_left_edge(&app, &["working:0", "working-ways", "project-keep"]);
    app.backend.poll_now();
    settle(&mut app.rt);
    assert!(!is_archived(&app, "uuid"), "preflight must be read-only");
    key(&mut app, Key::Enter);
    assert!(!has(&app, "project-blocked"));
    // With no row to open the card on, a notice says it.
    escape(&mut app.rt);
    app.rt.update(|s, _| s.session_mut().archive_project(&pid("uuid"), true));
    settle(&mut app.rt);
    let said = elements(&app.rt).texts_under("project-report").join(" ");
    assert!(said.contains("UUID Projects was not archived.") && said.contains("“Link repos to old worktrees” is still working"), "{said}");
    // Two workspaces share this name, so the notice places the one it means.
    edit_entry(&mut app, "uuid", |w| w["name"] = json!("Rune Virtualizer"));
    app.rt.update(|s, _| s.session_mut().archive_project(&pid("uuid"), true));
    settle(&mut app.rt);
    let said = elements(&app.rt).texts_under("project-report").join(" ");
    assert!(said.contains("claude-manager · Rune Virtualizer was not archived."), "{said}");
}

/// Asks to archive Selector Redesign, which an open todo refuses, then runs `then` before the answer can land.
fn refused_after(then: impl FnOnce(&mut ccm_ui::state::State) + 'static) -> TestApp {
    let mut app = start(registry_seed());
    open_todos(&app, "selector", &[("2e41aa", "Workspace UX")]);
    open_picker(&mut app);
    pill(&mut app, "personal");
    unfold(&mut app, "claude-manager");
    app.rt.update(move |s, _| {
        let s = s.session_mut();
        s.archive_project(&pid("selector"), false);
        then(s);
    });
    app.pump_until("the refusal's answer", |rt| !rt.state.session().data().answers.is_empty());
    settle(&mut app.rt);
    app
}

/// The refusal of Selector Redesign's archive, asked for from its ⋯ menu.
fn refused() -> TestApp {
    let mut app = start(registry_seed());
    open_todos(&app, "selector", &[("2e41aa", "Workspace UX")]);
    open_picker(&mut app);
    pill(&mut app, "personal");
    unfold(&mut app, "claude-manager");
    act(&mut app, "Selector Redesign");
    click(&mut app.rt, "project-archive");
    app.pump_until("the refusal", |rt| elements(rt).has("project-blocked"));
    app
}

#[test]
fn a_refusal_whose_row_left_the_popover_opens_no_card_and_takes_no_keys() {
    let mut app = refused_after(|s| s.browse_space(Some("acme".into())));
    assert!(app.rt.state.session().menu.picker.inline.is_none() && !has(&app, "project-blocked"));
    assert_eq!(says(&app, "project-report"), "Selector Redesign was not archived.\nIN THIS WORKSPACE [2e41aa] Workspace UX");
    key(&mut app, Key::Tab);
    assert_eq!(app.rt.state.session().menu.picker.space.as_deref(), Some("personal"), "⇥ walks the pills on");
    app.rt.state.session_mut().menu.cursor = 0;
    key(&mut app, Key::Enter);
    assert_eq!(app.rt.state.session().open_menu_kind(), None, "↵ picks the highlighted row");
    app.backend.poll_now();
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().data().answers.len(), 1, "nothing more was asked of the registry");
    assert!(!is_archived(&app, "selector"));
}

#[test]
fn a_refusal_that_lands_once_the_popover_closed_is_said_in_a_notice() {
    let mut app = start(registry_seed());
    let checkout = open_in(&app, "cm", "selector");
    std::fs::write(checkout.join("draft.txt"), "unsaved").unwrap();
    let held = hold_repo(&app, "cm");
    open_picker(&mut app);
    pill(&mut app, "personal");
    unfold(&mut app, "claude-manager");
    act(&mut app, "Selector Redesign");
    click(&mut app.rt, "project-archive");
    escape(&mut app.rt);
    drop(held);
    app.pump_until("the refusal", |rt| elements(rt).has("project-report"));
    let said = elements(&app.rt).texts_under("project-report").join(" ");
    let blocker = format!("claude-manager ({}): uncommitted changes", checkout.display());
    assert!(said.contains("Selector Redesign was not archived.") && said.contains(&blocker), "{said}");
    assert!(!is_archived(&app, "selector"));
}

#[test]
fn a_late_refusal_leaves_another_row_s_open_edit_alone() {
    let mut app = start(registry_seed());
    open_todos(&app, "selector", &[("2e41aa", "Workspace UX")]);
    let held = std::fs::File::create(app.config.path().join("todos.json.lock")).unwrap();
    held.lock().unwrap();
    open_picker(&mut app);
    pill(&mut app, "personal");
    unfold(&mut app, "claude-manager");
    act(&mut app, "Selector Redesign");
    click(&mut app.rt, "project-archive");
    act(&mut app, "Rune Virtualizer");
    click(&mut app.rt, "project-rename");
    type_text(&mut app.rt, "Recycler");
    drop(held);
    app.pump_until("the refusal", |rt| elements(rt).has("project-report"));
    assert_eq!(says(&app, "project-report"), "Selector Redesign was not archived.\nIN THIS WORKSPACE [2e41aa] Workspace UX");
    assert!(!has(&app, "project-blocked") && has(&app, "project-name"));
    type_text(&mut app.rt, "!");
    key(&mut app, Key::Enter);
    app.pump_until("the name typed across the refusal", |rt| rt.state.session().picker_rows().iter().any(|r| r.label.name == "Recycler!"));
    assert!(!is_archived(&app, "selector"));
}

#[test]
fn a_refusal_opens_on_its_own_row_wherever_the_highlight_went() {
    let moved: [fn(&mut ccm_ui::state::State); 2] = [|s| s.menu.cursor = 0, ccm_ui::state::State::toggle_archived_projects];
    for then in moved {
        let mut app = refused_after(then);
        let at = labels(&app).iter().position(|l| l == "Selector Redesign").unwrap();
        assert!(has(&app, "project-blocked"));
        assert_eq!(app.rt.state.session().menu.cursor, at);
        key(&mut app, Key::Tab);
        key(&mut app, Key::Enter);
        app.pump_until("the archive asked for on the card", |rt| elements(rt).has("archive-undo"));
        assert!(is_archived(&app, "selector"));
    }
}

#[test]
fn an_open_edit_follows_its_row_as_sessions_move_it_and_closes_when_the_row_goes() {
    let mut app = refused();
    let at = app.rt.state.session().menu.cursor;
    newer_session(&mut app, "todo");
    settle(&mut app.rt);
    assert_eq!(labels(&app)[at], "UUID Projects", "another row stands where the card was");
    assert_eq!((app.rt.state.session().menu.cursor, labels(&app)[at + 1].as_str()), (at + 1, "Selector Redesign"));
    assert!(has(&app, "project-blocked"));
    key(&mut app, Key::Tab);
    key(&mut app, Key::Enter);
    app.pump_until("the visible card's archive", |rt| elements(rt).has("archive-undo"));
    assert_eq!((is_archived(&app, "selector"), is_archived(&app, "uuid")), (true, false));

    // A newer session in another repo moves the card's repo down, still open.
    let mut app = refused();
    newer_session(&mut app, "audit");
    settle(&mut app.rt);
    assert_eq!(labels(&app)[app.rt.state.session().menu.cursor], "Selector Redesign");
    assert!(has(&app, "project-blocked"));

    let mut app = refused();
    let repo = row_key(&app, "claude-manager");
    click(&mut app.rt, &repo.replace("menu-item", "project-fold"));
    settle(&mut app.rt);
    assert!(app.rt.state.session().menu.picker.inline.is_none() && !has(&app, "project-blocked"), "folded away under it");
    key(&mut app, Key::Tab);
    assert_eq!(app.rt.state.session().menu.picker.space, None, "the keys are the popover's again");
    assert!(!is_archived(&app, "selector"));
}

#[test]
fn archiving_a_repo_puts_its_workspaces_away_everywhere_and_unarchiving_brings_them_back() {
    let mut app = start(registry_seed());
    let visible = app.rt.state.session().visible_len();
    let archive = |app: &mut TestApp| {
        open_picker(app);
        pill(app, "personal");
        act(app, "claude-manager");
        click(&mut app.rt, "project-archive");
        app.pump_until("the undo", |rt| elements(rt).has("archive-undo"));
    };
    archive(&mut app);
    let gone = ["claude-manager", "UUID Projects", "Selector Redesign", "CCM Todo"];
    let listed = |app: &TestApp| labels(app).iter().filter(|l| gone.contains(&l.as_str())).count();
    assert_eq!((listed(&app), rows(&app)[0].when.as_deref()), (0, Some("5 sessions")), "{:#?}", labels(&app));
    assert!(app.rt.state.session().menu.cursor < rows(&app).len());
    for name in ["uuid", "selector", "todo"] {
        assert!(!is_archived(&app, name), "{name}'s own flag is left alone");
    }
    assert!(labels(&app).contains(&"Shared Hooks".into()), "one of several repos stays");
    assert_eq!(
        app.rt.state.session().visible_len(),
        visible - 5,
        "its workspaces' sessions leave the roll-up list while the repo is archived"
    );
    type_text(&mut app.rt, "uuid");
    assert_eq!(labels(&app), ["1 archived match", "claude-manager · UUID Projects"]);
    escape(&mut app.rt);

    click(&mut app.rt, "new-session");
    let offered: Vec<String> = app.rt.state.session().menu_items(Menu::NewSession).into_iter().map(|i| i.label).collect();
    assert!(!offered.iter().any(|l| gone.contains(&l.as_str())) && offered.contains(&"Rune Virtualizer".into()), "{offered:?}");
    escape(&mut app.rt);
    cmd(&mut app.rt, ',');
    click(&mut app.rt, "settings-default-project");
    let offered: Vec<String> = app.rt.state.session().menu_items(Menu::DefaultProject).into_iter().map(|i| i.label).collect();
    assert!(!offered.iter().any(|l| gone.contains(&l.as_str())), "{offered:?}");
    cmd(&mut app.rt, ',');
    settle(&mut app.rt);

    // A filter left on one of its workspaces starts nothing there, whichever way it is asked.
    app.rt.update(|s, _| s.session_mut().set_project(Some(project("uuid"))));
    settle(&mut app.rt);
    assert!(app.rt.state.session().filter_folder().is_some(), "it still names its folder");
    let there = folder(&app.root, "uuid").display().to_string();
    let path = there.clone();
    for asked in [true, false] {
        if asked {
            click(&mut app.rt, "new-session");
        } else {
            let path = path.clone();
            app.rt.update(move |s, _| s.session_mut().new_session(&path));
        }
        settle(&mut app.rt);
        assert!(elements(&app.rt).texts_under("start-refused").contains(&"claude-manager is archived, so no session starts there."));
        assert!(app.rt.state.session().fresh_session().is_none());
        if asked {
            app.rt.update(|s, _| s.session_mut().dismiss_refused_start());
        }
    }
    click(&mut app.rt, "archived-unarchive");
    app.pump_until("the notice gone", |rt| !elements(rt).has("start-refused"));
    open_picker(&mut app);
    pill(&mut app, "personal");
    assert_eq!(listed(&app), 4, "its workspaces are back as they were");
    escape(&mut app.rt);
    click(&mut app.rt, "new-session");
    app.pump_until("a session there", move |rt| rt.state.session().fresh_session() == Some(there.as_str()));
}

#[test]
fn archived_workspaces_stay_out_of_rollup_filters_and_counts_until_picked_directly() {
    let mut app = start(registry_seed());
    fn titles(app: &TestApp) -> Vec<&str> {
        app.rt.state.session().visible().map(|r| r.title.as_str()).collect()
    }

    // All spaces excludes archived workspaces (`claims` and `todocli`).
    assert_eq!((app.rt.state.session().visible_len(), app.rt.state.session().listed_len()), (LISTED, LISTED));
    assert!(!titles(&app).contains(&"Expire claims on archive") && !titles(&app).contains(&"Try a todo CLI"));

    // Space filter excludes archived workspaces and matches the selector count.
    open_picker(&mut app);
    pill(&mut app, "personal");
    assert_eq!(rows(&app)[0].when.as_deref(), Some("10 sessions"));
    key(&mut app, Key::Enter);
    assert_eq!(app.rt.state.session().visible_len(), 10);
    assert!(!titles(&app).contains(&"Expire claims on archive") && !titles(&app).contains(&"Try a todo CLI"));

    // Active repo filter excludes archived workspaces; its lazy "+ New" screen does too.
    app.rt.update(|s, _| s.session_mut().set_project(Some(project("cm"))));
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().visible_len(), 5);
    assert!(!titles(&app).contains(&"Expire claims on archive"));
    click(&mut app.rt, "new-session");
    settle(&mut app.rt);
    let recent: Vec<String> = app.rt.state.session().lazy_start_facts().unwrap().recent.into_iter().map(|(_, name, ..)| name).collect();
    assert!(!recent.iter().any(|name| name == "Expire claims on archive"), "{recent:?}");

    // Picking an archived workspace directly via the Archived toggle shows its session.
    open_picker(&mut app);
    click(&mut app.rt, "projects-archived");
    settle(&mut app.rt);
    let claims = row_key(&app, "Todo Claims");
    scroll_to(&mut app.rt, &claims);
    click(&mut app.rt, &claims);
    settle(&mut app.rt);
    assert_eq!(titles(&app), ["Expire claims on archive"]);

    // Archiving a repo removes its workspaces from All spaces, while picking the archived repo directly shows them all.
    app.rt.update(|s, _| s.session_mut().set_project(None));
    settle(&mut app.rt);
    put_away(&mut app, "cm");
    settle(&mut app.rt);
    assert_eq!((app.rt.state.session().visible_len(), app.rt.state.session().listed_len()), (LISTED - 5, LISTED - 5));

    open_picker(&mut app);
    pill(&mut app, "personal");
    click(&mut app.rt, "projects-archived");
    settle(&mut app.rt);
    let cm = row_key(&app, "claude-manager");
    scroll_to(&mut app.rt, &cm);
    click(&mut app.rt, &cm);
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().visible_len(), 6, "archived repo pick shows all workspaces under it");
    assert!(titles(&app).contains(&"Expire claims on archive"));
}

#[test]
fn a_search_folds_archived_matches_and_unarchives_from_there() {
    let mut app = start(registry_seed());
    open_picker(&mut app);
    type_text(&mut app.rt, "TODO");
    settle(&mut app.rt);
    assert_eq!(labels(&app), ["claude-manager · CCM Todo", "workbench · Proj Backlog", "2 archived matches"]);
    assert_eq!(says(&app, "alias"), "alias proj-todo");
    key(&mut app, Key::Down);
    key(&mut app, Key::Down);
    key(&mut app, Key::Right);
    assert_eq!(labels(&app).len(), 5);
    act(&mut app, "claude-manager · Todo Claims");
    assert!(!has(&app, "project-archive"));
    click(&mut app.rt, "project-unarchive");
    app.pump_until("it active", |rt| rt.state.session().picker_rows().iter().any(|r| r.label.name == "1 archived match"));
    assert!(!is_archived(&app, "claims"));
}

#[test]
fn rows_and_the_header_drop_what_the_filter_already_says() {
    let mut app = start(registry_seed());
    let all = shown_projects(&app);
    for label in [
        "claude-manager · UUID Projects",
        "acme-core · API-534",
        "Shared Hooks",
        "Personal · New workspace",
        "Acme · New workspace",
        "usage-tiers",
    ] {
        assert!(all.contains(&label.to_owned()), "{label} in {all:#?}");
    }
    let row = app.row("session-2");
    reveal(&mut app.rt, &row);
    click(&mut app.rt, &row);
    settle(&mut app.rt);
    let header = |app: &TestApp| {
        let tree = elements(&app.rt);
        (tree.text("session-project-prefix").map(str::to_owned), tree.text("session-project").map(str::to_owned))
    };
    let (repo, name) = (Some("claude-manager ·".to_owned()), Some("Selector Redesign".to_owned()));
    assert_eq!(header(&app), (repo.clone(), name.clone()));
    for (pick, prefix) in [
        (ProjectPick::Space("personal".into()), repo.clone()),
        (project("cm"), None),
        (project("selector"), None),
        (project("uuid"), None),
        (project("wb"), repo),
    ] {
        app.rt.update(|s, _| s.session_mut().set_project(Some(pick.clone())));
        settle(&mut app.rt);
        assert_eq!(header(&app), (prefix, name.clone()), "{pick:?}");
    }
    app.rt.update(|s, _| s.session_mut().set_project(Some(ProjectPick::Space("personal".into()))));
    let personal = shown_projects(&app);
    assert!(personal.contains(&"New workspace".into()) && personal.contains(&"workbench · Proj KB Audit".into()), "{personal:#?}");
    let accent = app.rt.state.session().config().theme.clone();
    assert_eq!(accent, "github-dark");
    let dark = ccm_ui::tokens::palette(true);
    for part in ["session-project-prefix", "session-project"] {
        assert!(crate::support::paints_in(&app.rt, part, dark.accent), "{part} is in the accent");
    }
}

#[test]
fn new_offers_a_workspace_per_space_the_recent_ones_and_one_in_the_repo_typed() {
    let mut app = start(registry_seed());
    click(&mut app.rt, "new-session");
    let offered = |app: &TestApp| -> Vec<(Option<String>, String)> {
        app.rt.state.session().menu_items(Menu::NewSession).into_iter().map(|i| (i.section, i.label)).collect()
    };
    let items = offered(&app);
    let fresh: Vec<&str> = items.iter().filter(|(s, _)| s.as_deref() == Some("New")).map(|(_, l)| l.as_str()).collect();
    assert_eq!(fresh, ["Workspace in Acme", "Workspace in Personal"]);
    let recent: Vec<&str> = items.iter().filter(|(s, _)| s.as_deref() == Some("Recent workspaces")).map(|(_, l)| l.as_str()).collect();
    assert_eq!(recent[..3], ["UUID Projects", "API-534", "Selector Redesign"]);
    assert_eq!(items.last().map(|(_, l)| l.as_str()), Some("Other folder…"));
    assert!(
        app.rt.state.session().menu_items(Menu::NewSession).iter().filter(|i| matches!(i.pick, Pick::Lazy(_))).all(|i| i.detail.is_none())
    );
    assert_eq!(elements(&app.rt).texts_under("new-hints"), ["↵ start", "↑↓ move", "esc close"], "the field says what can be typed");
    let row = item_key(items.iter().position(|(_, l)| l == "UUID Projects").unwrap());
    let (dot, time) = (rect_in(&app.rt, &row, "status"), rect_in(&app.rt, &row, "detail"));
    assert!((time[0] - dot[0] - dot[2] - 6.0).abs() < 0.6, "the dot sits beside its time, as in the selector: {dot:?} {time:?}");
    type_text(&mut app.rt, "workb");
    let found = app.rt.state.session().menu_items(Menu::NewSession);
    assert_eq!((found[0].section.as_deref(), found[0].label.as_str()), (Some("New"), "Workspace in workbench"));
    key(&mut app, Key::Enter);
    let target = app.rt.state.session().chat.lazy.as_ref().map(|l| l.target.clone()).unwrap();
    assert_eq!((target.space.as_str(), target.repo), ("personal", Some(pid("wb"))));
    assert_eq!((says(&app, "start-lead").as_str(), says(&app, "start-project").as_str()), ("New workspace in", "workbench"));
    assert!(has(&app, "start-repo"));
}

#[test]
fn new_starts_in_the_filtered_workspace_and_an_archived_one_offers_to_come_back() {
    let mut app = start(registry_seed());
    app.rt.update(|s, _| s.session_mut().set_project(Some(project("uuid"))));
    click(&mut app.rt, "new-session");
    app.pump_until("its start screen", |rt| rt.state.session().fresh_session().is_some());
    assert_eq!(app.rt.state.session().fresh_session(), Some(folder(&app.root, "uuid").to_str().unwrap()));
    assert_eq!(says(&app, "start-project"), "UUID Projects");

    app.rt.update(|s, _| s.session_mut().set_project(Some(project("claims"))));
    let shown = app.rt.state.session().active_id().cloned();
    click(&mut app.rt, "new-session");
    settle(&mut app.rt);
    assert!(has(&app, "start-refused") && app.rt.state.session().active_id() == shown.as_ref(), "nothing starts there");
    click(&mut app.rt, "archived-unarchive");
    app.pump_until("the notice gone", |rt| !elements(rt).has("start-refused"));
    assert!(!is_archived(&app, "claims"));
    click(&mut app.rt, "new-session");
    let there = folder(&app.root, "claims").display().to_string();
    app.pump_until("a session there", move |rt| rt.state.session().fresh_session() == Some(there.as_str()));
}

#[test]
fn new_never_starts_in_a_knowledge_base_or_a_repo_s_main_copy() {
    let mut app = start(registry_seed());
    let at = |app: &TestApp, name: &str| folder(&app.root, name).display().to_string();
    let offered = |app: &mut TestApp, path: &str| -> Vec<String> {
        click(&mut app.rt, "new-session");
        type_text(&mut app.rt, path);
        settle(&mut app.rt);
        app.rt.state.session().menu_items(Menu::NewSession).into_iter().map(|i| i.label).collect()
    };
    let idle = |app: &TestApp| app.rt.state.session().active_id().is_none() && app.rt.state.session().fresh_session().is_none();
    let (kb, notes, repo) = (at(&app, "pkb"), at(&app, "pkb") + "/notes", at(&app, "cm"));
    for path in [&kb, &notes, &at(&app, "tauri")] {
        assert_eq!(offered(&mut app, path), ["Other folder…"], "{path}");
        escape(&mut app.rt);
    }
    assert_eq!(offered(&mut app, &format!("{repo}/worktrees")), [format!("Start in {repo}/worktrees"), "Other folder…".into()]);
    escape(&mut app.rt);

    // A link and a dotted path name the same folder.
    let link = app.root.join("kb-link");
    std::os::unix::fs::symlink(&kb, &link).unwrap();
    for (path, says_why) in [
        (kb.clone(), "kb is a knowledge base, so no session starts there."),
        (link.display().to_string(), "kb is a knowledge base, so no session starts there."),
        (at(&app, "tauri"), "legacy-tauri is archived, so no session starts there."),
    ] {
        app.rt.update(move |s, _| s.session_mut().new_session(&path));
        settle(&mut app.rt);
        assert!(elements(&app.rt).texts_under("start-refused").contains(&says_why), "{says_why}");
        assert_eq!(has(&app, "archived-unarchive"), says_why.contains("archived"), "{says_why}");
        assert!(idle(&app) && app.rt.state.session().chat.lazy.is_none(), "{says_why}");
    }

    for typed in [true, false] {
        let mut app = start(registry_seed());
        let repo = at(&app, "cm");
        if typed {
            assert_eq!(offered(&mut app, &repo)[0], "Workspace in claude-manager");
            key(&mut app, Key::Enter);
        } else {
            app.rt.update(move |s, _| s.session_mut().new_session(&format!("{repo}/../{}/", pid("cm"))));
            settle(&mut app.rt);
        }
        let target = app.rt.state.session().chat.lazy.as_ref().map(|l| l.target.clone()).unwrap();
        assert_eq!(target.repo, Some(pid("cm")));
        assert!(has(&app, "start-repo") && !has(&app, "start-refused") && idle(&app));
    }
}

#[test]
fn settings_default_project_lists_the_registry_and_windows_start_on_it() {
    let mut app = start(registry_seed());
    cmd(&mut app.rt, ',');
    settle(&mut app.rt);
    click(&mut app.rt, "settings-default-project");
    let items = app.rt.state.session().menu_items(Menu::DefaultProject);
    let at = |label: &str| items.iter().position(|i| i.label == label).unwrap_or_else(|| panic!("no {label} in {items:#?}"));
    assert!(matches!(items[at("All of Personal")].pick, Pick::DefaultProject(Some(ProjectPick::Space(_)))));
    assert_eq!(items[at("UUID Projects")].prefix.as_deref(), Some("claude-manager"));
    assert_eq!(items[at("Shared Hooks")].prefix, None);
    assert!(!items.iter().any(|i| ["Todo Claims", "kb", "legacy-tauri"].contains(&i.label.as_str())));
    let repo = item_key(at("workbench"));
    scroll_to(&mut app.rt, &repo);
    click(&mut app.rt, &repo);
    let setting = format!("project:{}", pid("wb"));
    app.pump_until("the setting", move |rt| rt.state.session().config().ui.default_project == setting);

    let seed = registry_seed().settings(|c| c.ui.default_project = "space:acme".into());
    let app = start(seed);
    assert_eq!(app.rt.state.session().filters.project, Some(ProjectPick::Space("acme".into())));
}

#[test]
fn a_broken_registry_lists_folders_under_a_warning_and_is_left_alone() {
    let mut app = start(registry_seed());
    let file = app.config.path().join("registry.json");
    std::fs::write(&file, "{").unwrap();
    app.poll_until("the broken registry", |rt| rt.state.session().data().projects.error.is_some());
    click(&mut app.rt, "filter-project");
    settle(&mut app.rt);
    assert!(has(&app, "registry-error") && !has(&app, "space-pills"));
    assert!(app.rt.state.session().menu_items(Menu::Project).len() > 3, "every folder");
    assert_eq!(std::fs::read_to_string(file).unwrap(), "{");
}

#[test]
fn a_list_filtered_by_what_a_broken_registry_held_says_why_it_is_empty() {
    let picks = [project("uuid"), ProjectPick::Space("personal".into()), ProjectPick::Other { space: Some("personal".into()) }];
    for pick in picks {
        let mut app = start(registry_seed());
        start_on(&mut app, pick.clone());
        assert!(app.rt.state.session().visible_len() > 0 && !has(&app, "registry-filter-error"), "{pick:?}");
        let file = app.config.path().join("registry.json");
        let good = std::fs::read(&file).unwrap();
        std::fs::write(&file, "{").unwrap();
        app.poll_until("the broken registry", |rt| rt.state.session().data().projects.error.is_some());
        settle(&mut app.rt);
        assert_eq!(app.rt.state.session().visible_len(), 0);
        assert!(says(&app, "registry-filter-error-says").starts_with("Can’t read registry.json, so this filter finds nothing."));
        assert!(!says(&app, "registry-filter-error-why").is_empty());
        assert_ne!(says(&app, "project-label"), "Unknown workspace");
        std::fs::write(&file, good).unwrap();
        app.poll_until("the registry back", |rt| rt.state.session().data().projects.error.is_none());
        settle(&mut app.rt);
        assert!(app.rt.state.session().visible_len() > 0 && !has(&app, "registry-filter-error"), "{pick:?}");
    }

    // With no filter the list is all there, so nothing is said over it.
    let mut app = start(registry_seed());
    std::fs::write(app.config.path().join("registry.json"), "{").unwrap();
    app.poll_until("the broken registry", |rt| rt.state.session().data().projects.error.is_some());
    settle(&mut app.rt);
    assert!(app.rt.state.session().visible_len() > 0 && !has(&app, "registry-filter-error"));
}

/// A trace any new Claude session plays.
pub fn playing(seed: crate::support::Seed) -> crate::support::Seed {
    seed.replay_any(Replay::new("claude-wire/turn-reply"))
}

/// The workspaces in the personal space's folder that the fixture did not make.
pub fn made(app: &TestApp) -> Vec<std::path::PathBuf> {
    let known: Vec<String> = (0..64).map(|n| format!("019b3f2a-7c41-7000-8000-0000000000{n:02x}")).collect();
    let dirs = std::fs::read_dir(app.root.join("Personal/w")).unwrap().map(|e| e.unwrap().path());
    dirs.filter(|p| p.is_dir() && !known.iter().any(|k| p.ends_with(k))).collect()
}

/// Whether `text` went as the shown chat's prompt.
pub fn went(rt: &Runtime<WindowShell>, text: &str) -> bool {
    rt.state.session().chat().is_some_and(|c| c.live.prompts().iter().any(|p| p.text == text))
}

#[test]
fn the_first_send_makes_the_workspace_opens_its_repo_and_starts_the_session_there() {
    let mut app = start(playing(registry_seed()));
    publish(&app, UNCLONED);
    let before = all_stored(&app);
    start_on(&mut app, project(UNCLONED));
    click(&mut app.rt, "new-session");
    settle(&mut app.rt);
    assert!(app.rt.state.session().active_id().is_none() && has(&app, "start-later") && says(&app, "start-project") == "switchboard");
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Reply with ok");
    app.rt.update(|s, _| s.session_mut().set_project(Some(ProjectPick::Space("personal".into()))));
    click(&mut app.rt, "new-session");
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().chat.draft.text, "", "another target's screen has its own draft");
    assert_eq!(says(&app, "recent-label"), "Recent in Personal");
    start_on(&mut app, project(UNCLONED));
    click(&mut app.rt, "new-session");
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().chat.draft.text, "Reply with ok", "and each is kept");
    let drafts = app.rt.state.shared().composer_doc();
    assert!(drafts.drafts.contains_key(&format!("lazy:personal:{}", pid(UNCLONED))), "{drafts:?}");
    assert_eq!((all_stored(&app), made(&app).len()), (before, 0), "nothing is made before a send");

    let held = hold_repo(&app, UNCLONED);
    press(&mut app.rt, Key::Enter, Mods::default());
    settle(&mut app.rt);
    assert_eq!(says(&app, "lazy-waiting"), "Opening switchboard in a new workspace… The first time clones it, which can take a while.");
    assert!(!has(&app, "start-later"), "it is being created now");
    type_text(&mut app.rt, " please");
    press(&mut app.rt, Key::Enter, Mods::default());
    assert_eq!(app.rt.state.session().chat.draft.text, "Reply with ok please", "the window answers meanwhile, and a second send waits");
    drop(held);
    app.pump_until("the prompt", |rt| went(rt, "Reply with ok"));
    let workspace = made(&app);
    assert_eq!(workspace.len(), 1, "one send, one workspace");
    assert!(workspace[0].join("worktrees/switchboard/README.md").is_file() && workspace[0].join("notes").is_dir());
    let id = app.rt.state.session().active_id().cloned().unwrap();
    assert_eq!(app.rt.state.session().data().created.get(&id).map(|c| c.cwd.clone()), Some(workspace[0].display().to_string()));
    assert_eq!(app.rt.state.session().chat.draft.text, "Reply with ok please", "what was typed after the press waits in the session's box");
    assert!(app.rt.state.session().chat.lazy.is_none());
    assert!(!app.rt.state.shared().composer_doc().drafts.keys().any(|k| k.starts_with("lazy:")), "its draft is spent");
    assert_eq!(says(&app, "session-project"), "New workspace", "under its repo's filter the repo goes unsaid");
    open_picker(&mut app);
    let at = labels(&app).iter().position(|l| l == "switchboard").unwrap();
    assert_eq!((labels(&app)[at + 1].as_str(), rows(&app)[at + 1].child), ("New workspace", true), "listed under its repo");
}

#[test]
fn a_repo_with_a_main_copy_opens_with_no_word_of_a_clone() {
    let mut app = start(playing(registry_seed()));
    let _held = hold_repo(&app, "cm");
    new_under(&mut app, project("cm"));
    assert!(has(&app, "start-later"));
    send_first(&mut app, "Quick");
    settle(&mut app.rt);
    assert_eq!(says(&app, "lazy-waiting"), "Opening claude-manager in a new workspace…");
    assert!(!has(&app, "start-later"));
}

#[test]
fn a_space_s_new_workspace_is_listed_under_no_repo() {
    let mut app = start(playing(registry_seed()));
    start_on(&mut app, ProjectPick::Space("personal".into()));
    click(&mut app.rt, "new-session");
    settle(&mut app.rt);
    assert!(!has(&app, "start-repo"));
    send_first(&mut app, "Look into it");
    app.pump_until("the prompt", |rt| went(rt, "Look into it"));
    let path = made(&app).remove(0);
    let id = path.file_name().unwrap().to_str().unwrap().to_owned();
    open_picker(&mut app);
    let row = rows(&app).into_iter().find(|r| r.project.as_ref() == Some(&id)).unwrap();
    assert_eq!((row.child, row.section.as_deref(), row.label.untitled), (false, None, true));
}

#[test]
fn a_repo_that_cannot_be_opened_leaves_no_workspace_and_the_draft_to_try_again() {
    let mut app = start(playing(registry_seed()));
    start_on(&mut app, project(UNCLONED));
    let before = all_stored(&app);
    click(&mut app.rt, "new-session");
    settle(&mut app.rt);
    send_first(&mut app, "Keep me");
    for _ in 0..2 {
        app.pump_until("the failure", |rt| elements(rt).has("lazy-again"));
        assert_eq!(says(&app, "lazy-title"), "Couldn’t create the workspace");
        assert!(says(&app, "lazy-why").contains("git clone"), "{}", says(&app, "lazy-why"));
        assert_eq!((app.rt.state.session().chat.draft.text.as_str(), app.rt.state.session().active_id()), ("Keep me", None));
        assert_eq!((all_stored(&app), made(&app).len()), (before.clone(), 0), "no orphan, however often it is tried");
        click(&mut app.rt, "lazy-again");
        settle(&mut app.rt);
    }
    app.pump_until("the failure", |rt| elements(rt).has("lazy-again"));
    publish(&app, UNCLONED);
    click(&mut app.rt, "lazy-again");
    app.pump_until("the prompt after the retry", |rt| went(rt, "Keep me"));
    assert_eq!(made(&app).len(), 1);
}

#[test]
fn a_send_retried_after_a_lost_answer_goes_to_the_workspace_already_made() {
    let space = LazyTarget::space("personal");
    for target in [space.clone(), space.automating()] {
        let mut app = start(playing(registry_seed()).on_fleet());
        let automation = target.automation;
        app.rt.update(move |s, _| s.session_mut().open_lazy(target));
        settle(&mut app.rt);
        for _ in 0..2 {
            app.fleet.as_ref().unwrap().lose_prepared();
        }
        send_first(&mut app, "Keep me");
        app.pump_until("the lost answer", |rt| elements(rt).has("lazy-again"));
        let first = made(&app);
        assert_eq!(first.len(), 1, "the daemon made it before the connection dropped");
        // Edited before it is sent again, it is still the same start.
        type_text(&mut app.rt, " too");
        press(&mut app.rt, Key::Enter, Mods::default());
        app.pump_until("the second lost answer", |rt| elements(rt).has("lazy-again"));
        click(&mut app.rt, "lazy-again");
        app.pump_until("the prompt", |rt| went(rt, "Keep me too"));
        assert_eq!(made(&app), first, "automation {automation}: every retry reuses it");

        // What comes next is another start.
        app.rt.update(|s, _| s.session_mut().open_lazy(LazyTarget::space("personal")));
        settle(&mut app.rt);
        send_first(&mut app, "Another");
        app.pump_until("the next prompt", |rt| went(rt, "Another"));
        assert_eq!(made(&app).len(), 2);
    }
}

#[test]
fn a_checkout_with_unsaved_work_refuses_an_archive_that_nothing_forces() {
    let mut app = start(registry_seed());
    let checkout = open_in(&app, "cm", "selector");
    std::fs::write(checkout.join("draft.txt"), "unsaved").unwrap();
    open_todos(&app, "selector", &[("2e41aa", "Workspace UX")]);
    open_picker(&mut app);
    pill(&mut app, "personal");
    unfold(&mut app, "claude-manager");
    let refuse = |app: &mut TestApp| {
        act(app, "Selector Redesign");
        click(&mut app.rt, "project-archive");
        app.pump_until("the refusal", |rt| elements(rt).has("project-blocked"));
        settle(&mut app.rt);
    };
    refuse(&mut app);
    assert!(has(&app, "board:2e41aa"), "show todos before unsafe copies");
    click(&mut app.rt, "project-force");
    app.pump_until("unsafe copy refusal", |rt| elements(rt).has("unsafe-ways"));
    assert_eq!(says(&app, "blocked-title"), "Not archived — 1 checkout isn’t safe to remove");
    assert_eq!(says(&app, "copy:worktrees/claude-manager"), "worktrees/claude-manager · uncommitted changes");
    assert_eq!(elements(&app.rt).label("project-keep"), Some("OK"), "with nothing to choose between");
    one_left_edge(&app, &["copy:worktrees/claude-manager", "unsafe-ways", "project-keep"]);
    assert!(!has(&app, "project-force"), "only todos can be archived over");
    for keys in [Key::Tab, Key::Enter] {
        key(&mut app, keys);
    }
    assert!(!has(&app, "project-blocked") && !is_archived(&app, "selector") && checkout.join("draft.txt").is_file());

    std::fs::remove_file(checkout.join("draft.txt")).unwrap();
    refuse(&mut app);
    assert!(has(&app, "board:2e41aa") && has(&app, "project-force"), "todos are what is left");
    click(&mut app.rt, "project-force");
    app.pump_until("the forced archive", |rt| elements(rt).has("archive-undo"));
    assert!(is_archived(&app, "selector") && !checkout.exists(), "the whole archive ran");

    click(&mut app.rt, "archive-undo");
    app.pump_until("what could not be restored", |rt| elements(rt).has("project-report"));
    assert!(says(&app, "project-report").starts_with("Selector Redesign is back.\nbranch"), "{}", says(&app, "project-report"));
    assert!(!is_archived(&app, "selector") && !has(&app, "archive-undo"));
}

#[test]
fn an_archive_under_way_says_so_and_its_answer_finds_the_user_once_the_popover_closed() {
    let mut app = start(registry_seed());
    open_in(&app, "cm", "selector");
    std::fs::remove_dir_all(app.root.join("remotes")).unwrap();
    let held = hold_repo(&app, "cm");
    open_picker(&mut app);
    pill(&mut app, "personal");
    unfold(&mut app, "claude-manager");
    act(&mut app, "Selector Redesign");
    click(&mut app.rt, "project-archive");
    settle(&mut app.rt);
    assert_eq!(says(&app, "project-moving"), "Archiving Selector Redesign…");
    drop(held);
    app.pump_until("the undo", |rt| elements(rt).has("archive-undo"));

    let held = hold_repo(&app, "cm");
    click(&mut app.rt, "archive-undo");
    settle(&mut app.rt);
    assert_eq!(says(&app, "project-moving"), "Unarchiving Selector Redesign…");
    escape(&mut app.rt);
    drop(held);
    app.pump_until("the report", |rt| elements(rt).has("project-report"));
    let report = elements(&app.rt).texts_under("project-report").join(" ");
    assert!(report.contains("Selector Redesign is back.") && report.contains("origin could not be checked"), "{report}");
    click(&mut app.rt, "project-report-dismiss");
    settle(&mut app.rt);
    assert!(!has(&app, "project-report"));

    app.rt.update(|s, _| s.session_mut().set_project(Some(project("claims"))));
    click(&mut app.rt, "new-session");
    settle(&mut app.rt);
    let held = hold_repo(&app, "cm");
    click(&mut app.rt, "archived-unarchive");
    settle(&mut app.rt);
    assert_eq!(says(&app, "moving"), "Unarchiving Todo Claims…");
    assert!(!has(&app, "archived-unarchive"), "one press is enough");
    drop(held);
    app.pump_until("the notice gone", |rt| !elements(rt).has("start-refused"));
}

/// Archives switchboard from the selector, over whatever the window shows.
fn archive_repo(app: &mut TestApp) {
    cmd(&mut app.rt, 'p');
    settle(&mut app.rt);
    act(app, "switchboard");
    click(&mut app.rt, "project-archive");
    app.pump_until("the undo", |rt| elements(rt).has("archive-undo"));
    cmd(&mut app.rt, 'p');
    settle(&mut app.rt);
}

#[test]
fn a_repo_archived_under_its_start_screen_takes_no_send_until_it_is_back() {
    let mut app = start(playing(registry_seed()));
    publish(&app, UNCLONED);
    start_on(&mut app, project(UNCLONED));
    click(&mut app.rt, "new-session");
    settle(&mut app.rt);
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Keep me");
    archive_repo(&mut app);
    let before = all_stored(&app);
    click(&mut app.rt, "composer");
    key(&mut app, Key::Enter);
    assert!(elements(&app.rt).texts_under("start-refused").contains(&"switchboard is archived, so no session starts there."));
    assert!(app.rt.state.session().lazy_step().is_none() && app.rt.state.session().active_id().is_none());
    assert_eq!((all_stored(&app), made(&app).len(), app.rt.state.session().chat.draft.text.as_str()), (before, 0, "Keep me"));

    click(&mut app.rt, "archived-unarchive");
    app.pump_until("the notice gone", |rt| !elements(rt).has("start-refused"));
    click(&mut app.rt, "composer");
    key(&mut app, Key::Enter);
    app.pump_until("the prompt", |rt| went(rt, "Keep me"));
    assert_eq!(made(&app).len(), 1);
}

#[test]
fn a_workspace_that_cannot_be_made_leaves_the_draft_and_its_images_to_try_again() {
    let mut app = start(playing(registry_seed()));
    start_on(&mut app, ProjectPick::Space("personal".into()));
    click(&mut app.rt, "new-session");
    settle(&mut app.rt);
    let (dir, aside) = (app.root.join("Personal/w"), app.root.join("Personal/aside"));
    std::fs::rename(&dir, &aside).unwrap();
    std::fs::write(&dir, "").unwrap();
    let mut png = Vec::new();
    png.extend(rune::ClipboardImage::from_rgba(1, 1, &[255, 0, 0, 255]).unwrap().png());
    app.rt.update(|s, _| s.session_mut().attach(Some("shot.png".into()), &png));
    send_first(&mut app, "Try me");
    app.pump_until("the failure", |rt| elements(rt).has("lazy-again"));
    assert_eq!(says(&app, "lazy-title"), "Couldn’t create the workspace");
    assert_eq!((app.rt.state.session().chat.draft.text.as_str(), app.rt.state.session().chat.attachments.len()), ("Try me", 1));
    let board = rune::clipboard::memory();
    app.rt.use_clipboard(&board);
    click(&mut app.rt, "lazy-copy");
    assert!(board.text().is_some_and(|copied| copied.contains("Personal/w")));

    std::fs::remove_file(&dir).unwrap();
    std::fs::rename(&aside, &dir).unwrap();
    click(&mut app.rt, "lazy-again");
    let sent = |rt: &Runtime<WindowShell>| {
        rt.state.session().chat().is_some_and(|c| c.live.prompts().iter().any(|p| p.text == "Try me" && p.images.len() == 1))
    };
    app.pump_until("the prompt with its image", sent);
    assert!(app.rt.state.session().chat.attachments.is_empty());
}

/// How many times a CLI was handed `text` as a prompt, and with how many images in all.
fn handed(config: &ConfigDir, text: &str) -> (usize, usize) {
    let logs = std::fs::read_dir(config.path().join("cli")).unwrap().map(|e| e.unwrap().path());
    let sent = logs.filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("stdin-")));
    let logged: String = sent.map(|p| std::fs::read_to_string(p).unwrap()).collect();
    // A prompt with no image is its message's whole content, one with some a block of it.
    let shapes = ["text", "content"].map(|field| format!("{field:?}:{text:?}"));
    let ours: Vec<&str> = logged.lines().filter(|l| shapes.iter().any(|shape| l.contains(shape))).collect();
    (ours.len(), ours.iter().map(|l| l.matches("\"type\":\"image\"").count()).sum())
}

/// Waits for `text` to reach a CLI, then for all to be still; what `handed` says then.
fn until_handed(app: &mut TestApp, others: &mut [&mut Runtime<WindowShell>], text: &str) -> (usize, usize) {
    let config = app.config.clone();
    let there = ccm_core::timing::poll_until(crate::test_app::NEVER, || {
        app.rt.frame(0.0);
        others.iter_mut().for_each(|rt| _ = rt.frame(0.0));
        handed(&config, text).0 > 0
    });
    assert!(there, "{text:?} never reached a CLI");
    app.quiet();
    handed(&config, text)
}

/// Presses "+ New" under `pick`.
pub fn new_under(app: &mut TestApp, pick: ProjectPick) {
    start_on(app, pick);
    click(&mut app.rt, "new-session");
    settle(&mut app.rt);
}

pub fn in_personal() -> ProjectPick {
    ProjectPick::Space("personal".into())
}

/// "+ New" under Personal, and `text` sent with an image while the space's harness is locked, so the send stays under
/// way until the lock drops.
fn press_held(app: &mut TestApp, text: &str) -> std::fs::File {
    // Making any workspace reads its space's harness.
    let held = hold_repo(app, "wb");
    new_under(app, in_personal());
    let png = rune::ClipboardImage::from_rgba(1, 1, &[255, 0, 0, 255]).unwrap().png().to_vec();
    app.rt.update(move |s, _| s.session_mut().attach(Some("shot.png".into()), &png));
    send_first(app, text);
    settle(&mut app.rt);
    assert!(has(app, "lazy-waiting"));
    held
}

/// Opens another session over the start screen.
pub fn leave(app: &mut TestApp) -> ccm_domain::SessionId {
    app.rt.update(|s, _| s.session_mut().set_project(None));
    settle(&mut app.rt);
    let row = app.row("session-6");
    reveal(&mut app.rt, &row);
    click(&mut app.rt, &row);
    app.sid("session-6")
}

#[test]
fn leaving_mid_send_delivers_the_prompt_with_its_image_once_and_the_window_stays_where_it_went() {
    let mut app = start(playing(registry_seed()));
    let held = press_held(&mut app, "Goes without me");
    let open = leave(&mut app);
    drop(held);
    assert_eq!(until_handed(&mut app, &mut [], "Goes without me"), (1, 1));
    assert_eq!((app.rt.state.session().active_id(), made(&app).len()), (Some(&open), 1), "nothing takes the window");
    assert!(!has(&app, "project-report"));

    new_under(&mut app, in_personal());
    assert!(!has(&app, "lazy-waiting") && !has(&app, "lazy-failed"));
    assert_eq!(
        (app.rt.state.session().chat.draft.text.as_str(), app.rt.state.session().chat.attachments.len()),
        ("", 0),
        "its draft is spent"
    );
    app.quiet();
    assert_eq!(handed(&app.config, "Goes without me"), (1, 1));
}

#[test]
fn text_typed_after_the_press_stays_a_draft_once_the_screen_is_left() {
    let mut app = start(playing(registry_seed()));
    let held = press_held(&mut app, "As pressed");
    type_text(&mut app.rt, " and more");
    leave(&mut app);
    drop(held);
    app.pump_until("the send gone", |rt| rt.state.session().data().first_sends.is_empty());
    assert_eq!((until_handed(&mut app, &mut [], "As pressed").0, handed(&app.config, "As pressed and more").0), (1, 0));
    new_under(&mut app, in_personal());
    assert_eq!(app.rt.state.session().chat.draft.text, "As pressed and more", "what was typed and never sent is kept");
}

#[test]
fn returning_mid_send_shows_it_still_under_way_and_another_enter_sends_nothing_more() {
    let mut app = start(playing(registry_seed()));
    let held = press_held(&mut app, "Only once");
    leave(&mut app);
    new_under(&mut app, in_personal());
    assert!(has(&app, "lazy-waiting"));
    assert_eq!((app.rt.state.session().chat.draft.text.as_str(), app.rt.state.session().chat.attachments.len()), ("Only once", 1));
    click(&mut app.rt, "composer");
    for _ in 0..2 {
        key(&mut app, Key::Enter);
    }
    drop(held);
    app.pump_until("the prompt", |rt| went(rt, "Only once"));
    assert_eq!((until_handed(&mut app, &mut [], "Only once"), made(&app).len()), ((1, 1), 1), "it opens here, as it was waited for here");
}

#[test]
fn a_send_that_fails_while_away_says_so_and_comes_back_whole_to_try_again() {
    let mut app = start(playing(registry_seed()));
    let held = press_held(&mut app, "Try me later");
    leave(&mut app);
    let (dir, aside) = (app.root.join("Personal/w"), app.root.join("Personal/aside"));
    std::fs::rename(&dir, &aside).unwrap();
    std::fs::write(&dir, "").unwrap();
    drop(held);
    app.pump_until("the notice", |rt| elements(rt).has("project-report"));
    let said = elements(&app.rt).texts_under("project-report").join(" ");
    assert!(said.starts_with("Couldn’t create the workspace in Personal.") && said.contains("Personal/w"), "{said}");

    for _ in 0..2 {
        new_under(&mut app, in_personal());
        assert!(has(&app, "lazy-failed") && has(&app, "start-later"));
        assert_eq!((app.rt.state.session().chat.draft.text.as_str(), app.rt.state.session().chat.attachments.len()), ("Try me later", 1));
        leave(&mut app);
    }
    new_under(&mut app, in_personal());
    std::fs::remove_file(&dir).unwrap();
    std::fs::rename(&aside, &dir).unwrap();
    click(&mut app.rt, "lazy-again");
    app.pump_until("the prompt", |rt| went(rt, "Try me later"));
    assert_eq!((until_handed(&mut app, &mut [], "Try me later"), made(&app).len()), ((1, 1), 1));
}

#[test]
fn another_window_starts_its_own_work_while_a_send_is_under_way_and_each_prompt_goes_once() {
    for sender_leaves in [false, true] {
        let mut app = start(playing(registry_seed()));
        let (_, mut other) = app.second_window(None);
        let held = press_held(&mut app, "One of us");
        if sender_leaves {
            leave(&mut app);
        }
        let target = LazyTarget::space("personal");
        other.update(move |s, _| s.session_mut().open_lazy(target));
        settle(&mut other);
        assert!(!elements(&other).has("lazy-waiting"), "the other window's send goes on without this one");
        assert_eq!((other.state.session().chat.draft.text.as_str(), other.state.session().chat.attachments.len()), ("", 0));
        click(&mut other, "composer");
        type_text(&mut other, "The other one");
        press(&mut other, Key::Enter, Mods::default());
        drop(held);
        app.pump_with(&mut [&mut other], "the other prompt", |_, others| went(&*others[0], "The other one"));
        assert_eq!(until_handed(&mut app, &mut [&mut other], "One of us"), (1, 1), "the sender leaves: {sender_leaves}");
        assert_eq!(until_handed(&mut app, &mut [&mut other], "The other one"), (1, 0), "the sender leaves: {sender_leaves}");
        assert_eq!(made(&app).len(), 2);
    }
}

/// Runs frames until the session of `app`'s send is asked for, then waits until the backend has made it: its event is
/// queued, and no frame has folded it.
fn until_created_unseen(app: &mut TestApp) {
    let starting =
        |rt: &Runtime<WindowShell>| rt.state.session().data().first_sends.values().any(|s| matches!(s.step, LazyStep::Starting { .. }));
    app.pump_until("the session asked for", starting);
    // The backend takes commands in order, so once this later draft is on disk the session was made.
    let marker = ComposerCommand::SetDraft { key: "barrier".into(), text: "past the session".into(), attachments: Vec::new() };
    app.rt.state.shared().compose_for_test(marker);
    let file = app.config.path().join("composer.json");
    let written = || std::fs::read_to_string(&file).is_ok_and(|t| t.contains("past the session"));
    assert!(ccm_core::timing::poll_until(crate::test_app::NEVER, written));
}

#[test]
fn a_session_made_as_its_window_closes_gets_its_prompt_through_another() {
    let mut app = start(playing(registry_seed()));
    let (_, mut other) = app.second_window(None);
    drop(press_held(&mut app, "Just closing"));
    until_created_unseen(&mut app);
    app.rt.update(ccm_ui::state::on_close);
    other.frame(0.0);
    assert!(other.state.session().data().first_sends.is_empty(), "the close itself lets it go on");
    let config = app.config.clone();
    let there = ccm_core::timing::poll_until(crate::test_app::NEVER, || {
        other.frame(0.0);
        handed(&config, "Just closing").0 > 0
    });
    assert!(there);
    assert_eq!((handed(&config, "Just closing"), made(&app).len()), ((1, 1), 1));
}

#[test]
fn a_session_made_as_the_app_quits_gets_nothing_and_the_draft_stays() {
    let mut app = start(playing(registry_seed()));
    let held = press_held(&mut app, "Just quitting");
    leave(&mut app);
    drop(held);
    until_created_unseen(&mut app);
    app.rt.update(ccm_ui::state::on_quit);
    let draft = app.rt.state.shared().composer_doc().draft("lazy:personal").to_owned();
    assert_eq!(draft, "Just quitting");
    app.backend.shutdown();
    assert_eq!(handed(&app.config, "Just quitting"), (0, 0));
    assert!(std::fs::read_to_string(app.config.path().join("composer.json")).unwrap().contains("Just quitting"));
}

#[test]
fn closing_the_window_that_pressed_send_leaves_the_prompt_to_go_through_another() {
    let mut app = start(playing(registry_seed()));
    let (_, mut other) = app.second_window(None);
    let held = press_held(&mut app, "Window or not");
    app.rt.update(ccm_ui::state::on_close);
    drop(held);
    app.pump_with(&mut [&mut other], "the send gone", |_, others| others[0].state.session().data().first_sends.is_empty());
    assert_eq!((until_handed(&mut app, &mut [&mut other], "Window or not"), made(&app).len()), ((1, 1), 1));
}

#[test]
fn quitting_mid_send_sends_nothing_and_the_next_launch_has_the_draft() {
    let mut app = start(playing(registry_seed()));
    let held = press_held(&mut app, "After the restart");
    leave(&mut app);
    app.rt.update(ccm_ui::state::on_quit);
    drop(held);
    let config = app.config.clone();
    let kept = || std::fs::read_to_string(config.path().join("composer.json")).is_ok_and(|t| t.contains("After the restart"));
    assert!(ccm_core::timing::poll_until(crate::test_app::NEVER, kept));
    app.backend.shutdown();
    app.quiet();
    assert_eq!(handed(&config, "After the restart"), (0, 0));
    let mut next = start(crate::chat::next_run(&app, playing(registry_seed())));
    new_under(&mut next, in_personal());
    next.pump_until("its image read", |rt| !rt.state.session().chat.attachments.is_empty());
    assert!(!has(&next, "lazy-waiting") && !has(&next, "lazy-failed"));
    assert_eq!(
        (next.rt.state.session().chat.draft.text.as_str(), next.rt.state.session().chat.attachments.len()),
        ("After the restart", 1),
        "its image with it"
    );
    click(&mut next.rt, "composer");
    key(&mut next, Key::Enter);
    next.pump_until("the prompt", |rt| went(rt, "After the restart"));
}

/// The registry's record of the one workspace made for `app`'s sends, by its id.
fn registered(app: &TestApp) -> Option<(String, serde_json::Value)> {
    let doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(app.config.registry_json()).ok()?).ok()?;
    let id = made(app).first()?.file_name()?.to_str()?.to_owned();
    let record = doc["workspaces"].get(&id)?.clone();
    Some((id, record))
}

/// The creations `app` stored for sends still to be tried again.
fn pending_creations(app: &TestApp) -> Vec<String> {
    let doc = app.rt.state.shared().composer_doc();
    doc.creations.iter().map(|(key, creation)| format!("{key} {}", creation.id)).collect()
}

/// `app` quit while its workspace was made: the next launch on the same files.
fn next_launch(app: TestApp) -> TestApp {
    let composer = std::fs::read_to_string(app.config.path().join("composer.json")).unwrap();
    let (id, mut record) = registered(&app).expect("the workspace the first launch asked for");
    let from = made(&app).remove(0);
    start(playing(registry_seed()).files(move |config, ids| {
        // Kept until its folder has moved.
        let _app = app;
        let to = std::path::Path::new(&ids[crate::registry::ROOT]).join("Personal/w").join(&id);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::rename(from, &to).unwrap();
        record["path"] = to.display().to_string().into();
        let path = config.registry_json();
        let mut doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        doc["workspaces"][&id] = record;
        std::fs::write(path, doc.to_string()).unwrap();
        std::fs::write(config.path().join("composer.json"), composer).unwrap();
    }))
}

/// Quits once the workspace of `text`'s send is made and before the app hears of it.
fn quit_mid_create(text: &str) -> TestApp {
    let mut app = start(playing(registry_seed()));
    let held = press_held(&mut app, text);
    drop(held);
    assert!(ccm_core::timing::poll_until(crate::test_app::NEVER, || registered(&app).is_some()));
    app.rt.update(ccm_ui::state::on_quit);
    app.backend.shutdown();
    app
}

#[test]
fn a_send_tried_again_after_a_relaunch_goes_to_the_workspace_the_last_launch_asked_for() {
    let mut app = next_launch(quit_mid_create("After the restart"));
    let first = made(&app);
    assert_eq!((first.len(), pending_creations(&app).len()), (1, 1));
    new_under(&mut app, in_personal());
    click(&mut app.rt, "composer");
    // Edited before it is sent again, it is still the same start.
    type_text(&mut app.rt, " today");
    key(&mut app, Key::Enter);
    app.pump_until("the prompt", |rt| went(rt, "After the restart today"));
    assert_eq!(made(&app), first, "the retry reuses what the last launch made");
    assert_eq!(pending_creations(&app), Vec::<String>::new(), "its creation is spent");

    new_under(&mut app, in_personal());
    send_first(&mut app, "Another");
    app.pump_until("the next prompt", |rt| went(rt, "Another"));
    assert_eq!(made(&app).len(), 2, "what comes next is another start");
}

#[test]
fn a_prompt_dropped_after_a_relaunch_takes_its_creation_with_it() {
    let mut app = next_launch(quit_mid_create("Never mind"));
    assert_eq!(pending_creations(&app).len(), 1);
    new_under(&mut app, in_personal());
    click(&mut app.rt, "composer");
    cmd(&mut app.rt, 'a');
    key(&mut app, Key::Backspace);
    leave(&mut app);
    assert_eq!(pending_creations(&app), Vec::<String>::new());
    new_under(&mut app, in_personal());
    send_first(&mut app, "Something else");
    app.pump_until("the prompt", |rt| went(rt, "Something else"));
    assert_eq!(made(&app).len(), 2);
}

#[test]
fn a_new_message_or_fold_keeps_the_project_selector_scroll_in_place() {
    use ccm_domain::backend::transcript::{Block, TranscriptDelta, TurnKind};
    use ccm_ui::state::WindowEvent;

    let mut app = start(crowded_seed().size((1200.0, 700.0)));
    let sid = app.rt.state.session().data().rows[0].id.clone();
    app.rt.state.session_mut().select(&sid);
    app.pump_until("transcript opened", |rt| rt.state.session().transcript().is_some());
    start_on(&mut app, project("rune"));
    open_picker(&mut app);

    let more = rows(&app).iter().position(|r| r.label.name.contains("more repo")).unwrap();
    let [mx, my, mw, mh] = rect(&app.rt, "menu-items");
    app.rt.wheel(mx + mw * 0.5, my + mh * 0.5, 5000.0);
    settle(&mut app.rt);
    assert_eq!(app.rt.scroll_offset_f64("menu-items").map(|(_, y)| y), Some(0.0));

    // Unfolding a row near the top shifts the highlighted row below without yanking the scroll down to it.
    click(&mut app.rt, &item_key(more));
    settle(&mut app.rt);
    assert_eq!(labels(&app)[app.rt.state.session().menu.cursor], "Rune Virtualizer");
    assert_eq!(app.rt.scroll_offset_f64("menu-items").map(|(_, y)| y), Some(0.0));

    // With the pointer inside the list, both a transcript delta in the open session and a session update that reorders
    // the selector keep the highlight on its row without scrolling down.
    let [mx, my, mw, mh] = rect(&app.rt, "menu-items");
    app.rt.pointer_move(mx + mw * 0.8, my + mh * 0.5);
    app.rt.frame(1.0 / 60.0);

    for i in 0..5 {
        let t = app.rt.state.session().transcript().unwrap();
        let mut last = t.turns.last().cloned().unwrap();
        let big = (0..15).map(|j| format!("Paragraph {i}-{j}: enough text to grow and scroll the transcript.\n\n")).collect::<String>();
        match &mut last.kind {
            TurnKind::Assistant { blocks, .. } => blocks.push(Block::Text { text: big }),
            TurnKind::User { text, .. } => text.push_str(&big),
            _ => {}
        }
        let delta = TranscriptDelta { from: u32::try_from(t.turns.len() - 1).unwrap(), turns: vec![last], ..TranscriptDelta::default() };
        let view = app.rt.state.session().transcript_view().view().unwrap();
        let wkey = app.rt.state.key().clone();
        app.rt.state.shared().deliver(&wkey, WindowEvent::TranscriptDelta { view, delta });
        for _ in 0..4 {
            app.rt.frame(1.0 / 60.0);
        }
    }
    settle(&mut app.rt);
    assert_eq!(app.rt.scroll_offset_f64("menu-items").map(|(_, y)| y), Some(0.0));

    let before = app.rt.state.session().menu.cursor;
    newer_session(&mut app, "blank");
    settle(&mut app.rt);
    assert_ne!(app.rt.state.session().menu.cursor, before, "the new session moved the highlighted row's index");
    assert_eq!(labels(&app)[app.rt.state.session().menu.cursor], "Rune Virtualizer");
    assert_eq!(app.rt.scroll_offset_f64("menu-items").map(|(_, y)| y), Some(0.0));
}

#[cfg(debug_assertions)]
#[test]
fn a_first_send_waits_for_a_session_mount_when_only_an_inspector_survives() {
    let mut app = start(playing(registry_seed()));
    let (_, mut inspector) = app.sibling(ccm_ui::WindowSpawn::default_for(ccm_domain::window::WindowKind::Inspector));
    let held = press_held(&mut app, "Wait for a host");
    app.rt.update(ccm_ui::state::on_close);
    drop(held);
    app.pump_with(&mut [&mut inspector], "session created without a host", |rt, _| !rt.state.session().data().created.is_empty());
    assert_eq!(handed(&app.config, "Wait for a host"), (0, 0));
    let (_, mut host) = app.second_window(None);
    assert_eq!(until_handed(&mut app, &mut [&mut host, &mut inspector], "Wait for a host"), (1, 1));
}
