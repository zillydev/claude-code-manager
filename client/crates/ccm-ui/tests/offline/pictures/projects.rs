//! The registry's pictures: the selector on All, browsing a space and after picking it; its edits in place (the ⋯ menu,
//! the repos to link to, a rename of a named and an untitled workspace, aliases with one refused, an archive refused by todos and by a checkout,
//! the undo); archived projects in place and folded under a search; "+ New" under no filter, the start screens it opens
//! under a space and a repo, a repo being opened and one that could not be, and the labels each filter leaves; and a
//! session's header with Open in Zed's worktrees listed.

use ccm_domain::backend::settings::FONT_SIZE_RANGE;
use ccm_ui::list::ProjectPick;
use rune::{Key, Mods};

use super::Case;
use crate::header_zed::{LINKS, link, show};
use crate::projects::{act, hover, lengthen, open_picker, pill, row_key, scroll_to, send_first, unfold};
use crate::registry::{UNCLONED, crowded_seed, hold_repo, mixed_todos, open_in, pid, ready, registry_seed, start_on};
use crate::support::{TestApp, click, press, settle, type_text};

pub const CASES: [Case; 44] = [
    Case { name: "projects-all", seed: registry_seed, setup: |app, _| open_picker(app), shows: &["menu", "space-pills"], sidebar: true },
    Case { name: "projects-unfolded", seed: crowded_seed, setup: unfolded, shows: &["menu", "space-pills"], sidebar: false },
    Case { name: "projects-hover", seed: registry_seed, setup: hovered, shows: &["menu"], sidebar: false },
    Case { name: "projects-hover-more", seed: registry_seed, setup: |app, _| over(app, "more"), shows: &["menu"], sidebar: false },
    Case { name: "projects-hover-fold", seed: registry_seed, setup: |app, _| over(app, "fold"), shows: &["menu"], sidebar: false },
    Case { name: "projects-picked", seed: registry_seed, setup: picked, shows: &["check"], sidebar: true },
    Case { name: "projects-repo-reopened", seed: registry_seed, setup: repo_reopened, shows: &["menu", "check"], sidebar: false },
    Case { name: "projects-long-names", seed: registry_seed, setup: long_names, shows: &["check", "alias"], sidebar: false },
    Case { name: "projects-space", seed: registry_seed, setup: browsed, shows: &["menu", "filter-hint"], sidebar: true },
    Case { name: "projects-case-repo", seed: registry_seed, setup: acme, shows: &["menu"], sidebar: false },
    Case { name: "projects-more-repos", seed: crowded_seed, setup: |app, _| crowd(app, false), shows: &["menu"], sidebar: false },
    Case { name: "projects-more-repos-open", seed: crowded_seed, setup: |app, _| crowd(app, true), shows: &["menu"], sidebar: false },
    Case { name: "projects-space-picked", seed: registry_seed, setup: space_picked, shows: &["project-label"], sidebar: true },
    Case { name: "projects-space-reopened", seed: registry_seed, setup: space_reopened, shows: &["menu", "check"], sidebar: true },
    Case { name: "projects-menu", seed: registry_seed, setup: row_menu, shows: &["project-menu"], sidebar: false },
    Case {
        name: "projects-menu-repo",
        seed: registry_seed,
        setup: repo_menu,
        shows: &["project-zed", "project-menu-rule", "project-archive"],
        sidebar: false,
    },
    Case {
        name: "projects-menu-repo-archived",
        seed: registry_seed,
        setup: archived_repo_menu,
        shows: &["project-zed", "project-menu-rule", "project-unarchive"],
        sidebar: false,
    },
    Case { name: "projects-menu-unlinked", seed: registry_seed, setup: standalone_menu, shows: &["project-link"], sidebar: false },
    Case {
        name: "projects-link-repos",
        seed: crowded_seed,
        setup: link_repos,
        shows: &["project-repos", "project-repos-legend"],
        sidebar: true,
    },
    Case { name: "projects-link-search", seed: crowded_seed, setup: link_search, shows: &["project-repos"], sidebar: false },
    Case { name: "projects-rename", seed: registry_seed, setup: renaming, shows: &["project-name"], sidebar: true },
    Case { name: "projects-name-untitled", seed: registry_seed, setup: naming, shows: &["project-name"], sidebar: false },
    Case { name: "projects-aliases", seed: registry_seed, setup: aliases, shows: &["alias-box", "alias-refused"], sidebar: true },
    Case { name: "projects-blocked", seed: registry_seed, setup: blocked, shows: &["project-blocked"], sidebar: true },
    Case { name: "projects-cleared", seed: registry_seed, setup: cleared, shows: &["project-archive-now"], sidebar: false },
    Case { name: "projects-unsafe", seed: registry_seed, setup: unsafe_copy, shows: &["project-blocked", "unsafe-ways"], sidebar: true },
    Case { name: "projects-working", seed: registry_seed, setup: working, shows: &["project-blocked", "working-ways"], sidebar: true },
    Case { name: "projects-archived", seed: registry_seed, setup: archived, shows: &["archive-undo"], sidebar: true },
    Case { name: "projects-archived-repo", seed: registry_seed, setup: archived_repo, shows: &["archive-undo"], sidebar: false },
    Case {
        name: "projects-large-text",
        seed: || registry_seed().settings(|c| c.typography.font_size = FONT_SIZE_RANGE.1),
        setup: |app, _| open_picker(app),
        shows: &["projects-legend"],
        sidebar: false,
    },
    Case { name: "projects-search", seed: registry_seed, setup: |app, _| search(app), shows: &["menu", "alias"], sidebar: true },
    Case { name: "projects-search-open", seed: registry_seed, setup: search_open, shows: &["menu", "alias"], sidebar: false },
    Case {
        name: "projects-search-strays",
        seed: crate::stray_matches::seed,
        setup: |app, _| crate::stray_matches::search(app, "clau"),
        shows: &["menu"],
        sidebar: true,
    },
    Case { name: "projects-search-strays-open", seed: crate::stray_matches::seed, setup: strays_open, shows: &["menu"], sidebar: false },
    Case { name: "projects-new", seed: registry_seed, setup: new_menu, shows: &["menu", "new-hints"], sidebar: true },
    Case { name: "projects-lazy-space", seed: registry_seed, setup: lazy_space, shows: &["start-later", "start-place"], sidebar: false },
    Case { name: "projects-lazy-repo", seed: registry_seed, setup: lazy_repo, shows: &["start-repo"], sidebar: false },
    Case { name: "projects-place", seed: registry_seed, setup: place_repo, shows: &["start-place", "menu", "space-pills"], sidebar: false },
    Case { name: "projects-place-found", seed: registry_seed, setup: place_found, shows: &["start-place", "menu"], sidebar: false },
    Case { name: "projects-place-workspace", seed: registry_seed, setup: place_workspace, shows: &["start-place"], sidebar: false },
    Case { name: "projects-lazy-working", seed: registry_seed, setup: lazy_working, shows: &["lazy-waiting"], sidebar: false },
    Case { name: "projects-lazy-failed", seed: registry_seed, setup: lazy_failed, shows: &["lazy-failed", "lazy-copy"], sidebar: false },
    Case {
        name: "header-zed-menu",
        seed: registry_seed,
        setup: zed_menu,
        shows: &["header-zed", "menu", "menu-section-1"],
        sidebar: false,
    },
    Case { name: "projects-repo-picked", seed: registry_seed, setup: repo_picked, shows: &["session-project"], sidebar: true },
];

/// The header's ▾ over a workspace's worktrees, one of them its repo's under another name.
fn zed_menu(app: &mut TestApp, _: (f32, f32)) {
    link(app, "uuid", &LINKS);
    show(app, 0);
    click(&mut app.rt, "header-zed-menu");
    settle(&mut app.rt);
}

/// Reads the fixture's folders as the user's own, from `~`.
fn at_home(app: &mut TestApp) {
    app.rt.state.shared().set_home_for_test(app.root.to_str().unwrap());
}

fn hovered(app: &mut TestApp, _: (f32, f32)) {
    open_picker(app);
    unfold(app, "claude-manager");
    let row = row_key(app, "Selector Redesign");
    hover(&mut app.rt, &row);
}

/// The pointer on claude-manager's `button`, `more` or `fold`.
fn over(app: &mut TestApp, button: &str) {
    open_picker(app);
    let row = row_key(app, "claude-manager");
    hover(&mut app.rt, &row);
    hover(&mut app.rt, &row.replace("menu-item", &format!("project-{button}")));
}

/// The selector reopened while it filters by a workspace, whose row is checked and highlighted.
fn picked(app: &mut TestApp, _: (f32, f32)) {
    start_on(app, ProjectPick::Project(pid("selector")));
    open_picker(app);
}

/// The selector reopened while it filters by a repo that is not the newest, the only one unfolded.
fn repo_reopened(app: &mut TestApp, _: (f32, f32)) {
    start_on(app, ProjectPick::Project(pid("wb")));
    open_picker(app);
}

fn long_names(app: &mut TestApp, _: (f32, f32)) {
    lengthen(app);
    open_picker(app);
    type_text(&mut app.rt, "proj-todo");
    settle(&mut app.rt);
}

fn browsed(app: &mut TestApp, _: (f32, f32)) {
    open_picker(app);
    pill(app, "personal");
    let other = row_key(app, "Other");
    scroll_to(&mut app.rt, &other);
    let fold = other.replace("menu-item", "project-fold");
    click(&mut app.rt, &fold);
    app.rt.state.session_mut().menu.cursor = 0;
    settle(&mut app.rt);
}

/// The 40 repos of Personal, those without workspaces folded or, `open`, listed.
fn crowd(app: &mut TestApp, open: bool) {
    personal(app);
    if open {
        let more = row_key(app, "38 more repos");
        scroll_to(&mut app.rt, &more);
        click(&mut app.rt, &more);
        settle(&mut app.rt);
    }
}

fn space_picked(app: &mut TestApp, _: (f32, f32)) {
    open_picker(app);
    pill(app, "personal");
    press(&mut app.rt, Key::Enter, Mods::default());
    settle(&mut app.rt);
}

fn space_reopened(app: &mut TestApp, _: (f32, f32)) {
    start_on(app, ProjectPick::Space("personal".into()));
    open_picker(app);
}

fn personal(app: &mut TestApp) {
    open_picker(app);
    pill(app, "personal");
}

fn row_menu(app: &mut TestApp, _: (f32, f32)) {
    personal(app);
    unfold(app, "claude-manager");
    act(app, "Selector Redesign");
}

fn repo_menu(app: &mut TestApp, _: (f32, f32)) {
    personal(app);
    act(app, "claude-manager");
}

fn archived_repo_menu(app: &mut TestApp, _: (f32, f32)) {
    personal(app);
    click(&mut app.rt, "projects-archived");
    settle(&mut app.rt);
    act(app, "legacy-tauri");
}

/// The ⋯ menu of a feature under no repo.
fn standalone_menu(app: &mut TestApp, _: (f32, f32)) {
    personal(app);
    act(app, "Shared Hooks");
}

/// Link to repo's list among 40, the two open in the workspace first and the highlight on the second.
fn link_repos(app: &mut TestApp, _: (f32, f32)) {
    standalone_menu(app, (0.0, 0.0));
    click(&mut app.rt, "project-link");
    press(&mut app.rt, Key::Down, Mods::default());
    settle(&mut app.rt);
}

fn link_search(app: &mut TestApp, at: (f32, f32)) {
    row_menu(app, at);
    click(&mut app.rt, "project-relink");
    type_text(&mut app.rt, "do");
    settle(&mut app.rt);
}

/// Repos open over their workspaces among those linked to none, in every space.
fn unfolded(app: &mut TestApp, _: (f32, f32)) {
    open_picker(app);
    for repo in ["workbench", "claude-manager", "acme-core"] {
        let row = row_key(app, repo);
        scroll_to(&mut app.rt, &row);
        unfold(app, repo);
    }
}

fn renaming(app: &mut TestApp, _: (f32, f32)) {
    personal(app);
    unfold(app, "claude-manager");
    act(app, "Selector Redesign");
    click(&mut app.rt, "project-rename");
    type_text(&mut app.rt, "Project Selector");
    settle(&mut app.rt);
}

fn naming(app: &mut TestApp, _: (f32, f32)) {
    personal(app);
    act(app, "New workspace");
    click(&mut app.rt, "project-rename");
    settle(&mut app.rt);
}

fn aliases(app: &mut TestApp, _: (f32, f32)) {
    personal(app);
    unfold(app, "claude-manager");
    act(app, "Selector Redesign");
    click(&mut app.rt, "project-aliases");
    type_text(&mut app.rt, "CCM TODO");
    press(&mut app.rt, Key::Enter, Mods::default());
    app.pump_until("the refusal", |rt| crate::support::elements(rt).has("alias-refused"));
}

fn blocked(app: &mut TestApp, _: (f32, f32)) {
    mixed_todos(app, "selector");
    personal(app);
    unfold(app, "claude-manager");
    act(app, "Selector Redesign");
    click(&mut app.rt, "project-archive");
    app.pump_until("the refusal", |rt| crate::support::elements(rt).has("project-blocked"));
}

/// The same card once every todo on it was dealt with.
fn cleared(app: &mut TestApp, at: (f32, f32)) {
    blocked(app, at);
    for act in ["x", "c"] {
        press(&mut app.rt, Key::Down, Mods::default());
        type_text(&mut app.rt, act);
    }
    app.pump_until("nothing open", |rt| crate::support::elements(rt).has("project-archive-now"));
}

/// Acme alone, whose case has a repo open and stands among the cases all the same.
fn acme(app: &mut TestApp, _: (f32, f32)) {
    at_home(app);
    open_picker(app);
    pill(app, "acme");
}

fn unsafe_copy(app: &mut TestApp, _: (f32, f32)) {
    let checkout = open_in(app, "cm", "selector");
    std::fs::write(checkout.join("draft.txt"), "unsaved").unwrap();
    personal(app);
    unfold(app, "claude-manager");
    act(app, "Selector Redesign");
    click(&mut app.rt, "project-archive");
    app.pump_until("the refusal", |rt| crate::support::elements(rt).has("project-blocked"));
}

fn working(app: &mut TestApp, _: (f32, f32)) {
    personal(app);
    unfold(app, "claude-manager");
    act(app, "UUID Projects");
    click(&mut app.rt, "project-archive");
    app.pump_until("busy refusal", |rt| crate::support::elements(rt).has("working:0"));
}

fn archived(app: &mut TestApp, _: (f32, f32)) {
    personal(app);
    unfold(app, "claude-manager");
    act(app, "Selector Redesign");
    click(&mut app.rt, "project-archive");
    app.pump_until("the undo", |rt| crate::support::elements(rt).has("archive-undo"));
    click(&mut app.rt, "projects-archived");
    settle(&mut app.rt);
}

fn archived_repo(app: &mut TestApp, _: (f32, f32)) {
    personal(app);
    act(app, "claude-manager");
    click(&mut app.rt, "project-archive");
    app.pump_until("the undo", |rt| crate::support::elements(rt).has("archive-undo"));
    click(&mut app.rt, "projects-archived");
    let fold = row_key(app, "claude-manager").replace("menu-item", "project-fold");
    click(&mut app.rt, &fold);
    settle(&mut app.rt);
}

fn search(app: &mut TestApp) {
    open_picker(app);
    type_text(&mut app.rt, "todo");
    settle(&mut app.rt);
}

fn search_open(app: &mut TestApp, _: (f32, f32)) {
    search(app);
    let fold = row_key(app, "2 archived matches");
    click(&mut app.rt, &fold);
    settle(&mut app.rt);
}

fn strays_open(app: &mut TestApp, _: (f32, f32)) {
    crate::stray_matches::search(app, "clau");
    let fold = row_key(app, crate::stray_matches::FOLDED);
    click(&mut app.rt, &fold);
    settle(&mut app.rt);
}

fn new_menu(app: &mut TestApp, _: (f32, f32)) {
    ready(app);
    click(&mut app.rt, "new-session");
    settle(&mut app.rt);
}

/// `pick` filtered by and "+ New" pressed, the start screen's draft typed.
fn lazy(app: &mut TestApp, pick: ProjectPick) {
    at_home(app);
    start_on(app, pick);
    click(&mut app.rt, "new-session");
    settle(&mut app.rt);
}

fn lazy_space(app: &mut TestApp, _: (f32, f32)) {
    lazy(app, ProjectPick::Space("personal".into()));
}

fn lazy_repo(app: &mut TestApp, _: (f32, f32)) {
    lazy(app, ProjectPick::Project(pid("cm")));
}

/// The title's menu over a repo's start screen.
fn place_repo(app: &mut TestApp, _: (f32, f32)) {
    lazy(app, ProjectPick::Project(pid("cm")));
    click(&mut app.rt, "start-place");
    settle(&mut app.rt);
}

fn place_found(app: &mut TestApp, at: (f32, f32)) {
    place_repo(app, at);
    type_text(&mut app.rt, "wo");
    settle(&mut app.rt);
}

/// A workspace's start screen, its label longer than the pane is wide at its smallest.
fn place_workspace(app: &mut TestApp, _: (f32, f32)) {
    lengthen(app);
    at_home(app);
    start_on(app, ProjectPick::Project(pid("backlog")));
    click(&mut app.rt, "new-session");
    app.pump_until("the start screen", |rt| crate::support::elements(rt).has("start-place"));
    app.rt.update(|s, _| s.session_mut().set_project(None));
    settle(&mut app.rt);
}

const PROMPT: &str = "Add an Archived pill to the tag menu so both menus toggle the same way.";

fn lazy_working(app: &mut TestApp, _: (f32, f32)) {
    lazy(app, ProjectPick::Project(pid(UNCLONED)));
    // Held until the test process ends, so every picture is of the wait.
    std::mem::forget(hold_repo(app, UNCLONED));
    send_first(app, PROMPT);
    app.pump_until("the wait", |rt| crate::support::elements(rt).has("lazy-waiting"));
}

/// Nothing stands at the repo's `origin`, so its first clone fails.
fn lazy_failed(app: &mut TestApp, _: (f32, f32)) {
    lazy(app, ProjectPick::Project(pid(UNCLONED)));
    send_first(app, PROMPT);
    app.pump_until("the failure", |rt| crate::support::elements(rt).has("lazy-again"));
}

fn repo_picked(app: &mut TestApp, _: (f32, f32)) {
    start_on(app, ProjectPick::Project(pid("cm")));
    let (row, session) = (app.row("session-2"), app.sid("session-2"));
    click(&mut app.rt, &row);
    app.until_shown(&session);
    settle(&mut app.rt);
}
