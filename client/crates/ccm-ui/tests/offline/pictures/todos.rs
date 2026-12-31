//! The Todos window's pinned pictures, and the session header's popover.

use ccm_domain::backend::todos::TodoScope;
use ccm_domain::window::WindowKind;
use ccm_ui::{TodosSeed, WindowSpawn};
use rune::{Key, Mods};

use super::Case;
use crate::support::{Seed, TestApp, click, cmd, cmd_shift, press, settle, type_text};
use crate::test_app::fixtures::NOW_MS;
use crate::todos::fixture::{
    ATTACHMENTS, CARD, DEEP, IMPORTER, PLAN, TREE, Todo, agent_edits, backlog, manager, nested, on, personal, popover_seed, ready, seeded,
    show_session,
};

/// At all three window sizes: two panes, two at their narrowest, and one.
pub const WINDOWS: [Case; 6] = [
    Case {
        name: "todos-spaces-foot",
        seed: crate::todos::foot::seed,
        setup: |app, _| crate::todos::foot::at_the_foot(app),
        shows: &["todos-list", "ring"],
        sidebar: false,
    },
    Case {
        name: "todos-spaces-folded",
        seed: spaces,
        setup: |app, _| {
            ready(app);
            click(&mut app.rt, "space-head");
            app.settle();
        },
        shows: &["fold", "space-head", "space-rule"],
        sidebar: false,
    },
    Case {
        name: "todos-spaces-open",
        seed: spaces,
        setup: |app, _| {
            ready(app);
            click(&mut app.rt, "fold");
            app.settle();
            press(&mut app.rt, Key::Right, Mods::default());
            app.settle();
        },
        shows: &["fold", "space-head", "space-rule", "ring"],
        sidebar: false,
    },
    Case {
        name: "todos-nested",
        seed: || seeded(nested(), TodosSeed { unfolded: vec![PLAN.into(), IMPORTER.into()], ..on(manager()) }).clock(NOW_MS),
        setup: nesting,
        shows: &["todo-parent", "todo-subs", "todo-sub-add"],
        sidebar: false,
    },
    Case {
        name: "todos-open-detail",
        seed: || seeded(backlog(), on(personal())).clock(NOW_MS),
        setup: open_first,
        shows: &["todo-title", "todo-facts", "todo-files", "todo-notes", "todo-done", "todo-trail"],
        sidebar: false,
    },
    Case {
        name: "todos-done-drill",
        seed: || seeded(backlog(), TodosSeed { done: true, ..on(manager()) }),
        setup: open_first,
        shows: &["todo-title", "todo-finished", "todo-reopen"],
        sidebar: false,
    },
];

fn spaces() -> Seed {
    let todos = vec![
        Todo::new("ac0001", "Rotate the signing keys", 1).repo("cm"),
        Todo::new("ac0002", "Update the release checklist", 2).repo("cm"),
        Todo::new("ac0003", "Schedule the next drill", 3).space("acme").repo("core"),
        Todo::new("ac0004", "Check the worker logs", 4).repo("sb"),
        Todo::new("ac0005", "Document the release steps", 5).repo("wb"),
    ];
    seeded(todos, on(TodoScope::All))
}

/// What opens over the window, or in it, each fresh at its size.
pub const SURFACES: [Case; 12] = [
    Case { name: "todos-nested-deep", seed: deep_seed, setup: adding_sub, shows: &["todo-subs", "todo-sub-field"], sidebar: false },
    Case { name: "todos-nested-move", seed: deep_seed, setup: moving_under, shows: &["todos-menu", "todos-menu-query"], sidebar: false },
    Case {
        name: "todos-launcher",
        seed: || seeded(backlog(), launched()),
        setup: open_first_listed,
        shows: &["todos-scope", "todos-list"],
        sidebar: false,
    },
    Case {
        name: "todos-picking",
        seed: || seeded(backlog(), on(TodoScope::All)),
        setup: |app, _| {
            ready(app);
            cmd(&mut app.rt, 'p');
            app.settle();
        },
        shows: &["scope-picker", "scope-legend"],
        sidebar: false,
    },
    Case { name: "todos-conflict", seed: personal_seed, setup: conflict, shows: &["todo-conflict", "conflict-keep"], sidebar: false },
    Case { name: "todos-adding", seed: personal_seed, setup: adding, shows: &["new-todo", "new-scope", "new-create"], sidebar: false },
    Case { name: "todos-tagging", seed: personal_seed, setup: tagging, shows: &["todos-menu", "todos-menu-query"], sidebar: false },
    Case { name: "todos-leaving", seed: personal_seed, setup: leaving, shows: &["exit-prompt", "exit-save"], sidebar: false },
    Case { name: "todos-undoable", seed: personal_seed, setup: undoable, shows: &["todos-pill", "todos-undo"], sidebar: false },
    Case { name: "todos-editing", seed: personal_seed, setup: editing, shows: &["todo-body-field"], sidebar: false },
    Case { name: "todos-searching", seed: personal_seed, setup: searching, shows: &["todos-search", "todos-tags"], sidebar: false },
    Case { name: "todos-plain", seed: personal_seed, setup: plain, shows: &["todo-title", "todo-body-add"], sidebar: false },
];

/// What ⌘T from a session on `claude-manager` opens.
fn launched() -> TodosSeed {
    let WindowSpawn::Todos(seed) = WindowSpawn::launched(WindowKind::Todos, Some(manager())) else {
        panic!("a Todos window was asked for");
    };
    seed
}

/// A sub-todo with its own, beside a folded parent, an unfolded one and a finished one.
fn nesting(app: &mut TestApp, _: (f32, f32)) {
    ready(app);
    app.rt.update(|w, _| w.todos_mut().open(TREE));
    app.settle();
}

/// Every branch unfolded.
fn deep_seed() -> Seed {
    let unfolded = [PLAN, TREE, DEEP[0], DEEP[1]].map(str::to_owned).to_vec();
    seeded(nested(), TodosSeed { unfolded, ..on(manager()) })
}

fn adding_sub(app: &mut TestApp, _: (f32, f32)) {
    ready(app);
    app.rt.update(|w, _| w.todos_mut().open(PLAN));
    app.settle();
    typed(app, "s");
    typed(app, "Write it up in the change log");
}

fn moving_under(app: &mut TestApp, _: (f32, f32)) {
    ready(app);
    app.rt.update(|w, tx| {
        w.todos_mut().open(CARD);
        w.todos_mut().run(ccm_ui::state::todos::Action::Under, tx);
    });
    app.settle();
}

fn open_first_listed(app: &mut TestApp, _: (f32, f32)) {
    ready(app);
    pictures_in(app);
}

fn searching(app: &mut TestApp, _: (f32, f32)) {
    ready(app);
    app.rt.update(|w, _| w.todos_mut().toggle_tag("bug"));
    typed(app, "/");
    typed(app, "claim");
}

/// A todo with no text, files or notes, which offers only what can be added.
fn plain(app: &mut TestApp, _: (f32, f32)) {
    ready(app);
    app.rt.update(|w, _| w.todos_mut().open("c0ffee"));
    app.settle();
}

fn personal_seed() -> Seed {
    seeded(backlog(), on(personal()))
}

fn typed(app: &mut TestApp, text: &str) {
    type_text(&mut app.rt, text);
    app.settle();
}

fn conflict(app: &mut TestApp, at: (f32, f32)) {
    open_first(app, at);
    typed(app, "e");
    typed(app, " and back");
    agent_edits(app, ATTACHMENTS, "audit", |t| t["title"] = "Files stay behind when a todo moves to another space".into());
    app.pump_until("the conflict", |rt| crate::support::elements(rt).has("todo-conflict"));
}

fn adding(app: &mut TestApp, _: (f32, f32)) {
    ready(app);
    typed(app, "n");
    typed(app, "Keep the tray icon crisp at 1x #bug ");
}

fn tagging(app: &mut TestApp, at: (f32, f32)) {
    open_first(app, at);
    typed(app, "t");
    typed(app, "c");
}

fn leaving(app: &mut TestApp, at: (f32, f32)) {
    open_first(app, at);
    typed(app, "a");
    typed(app, "Half a note");
    app.rt.update(|w, tx| {
        ccm_ui::state::close_request(w, tx);
    });
}

fn undoable(app: &mut TestApp, at: (f32, f32)) {
    open_first(app, at);
    typed(app, "x");
    app.pump_until("the band", |rt| rt.state.todos().band().is_some());
}

fn editing(app: &mut TestApp, at: (f32, f32)) {
    open_first(app, at);
    app.rt.update(|w, _| w.todos_mut().edit(ccm_ui::state::todos::Field::Body));
    app.settle();
}

pub const SESSIONS: [Case; 2] = [
    Case {
        name: "todos-popover-keys",
        seed: || popover_seed().clock(NOW_MS),
        setup: |app, at| {
            popover(app, at);
            press(&mut app.rt, Key::Down, Mods::default());
            settle(&mut app.rt);
        },
        shows: &["todos-popover", "act"],
        sidebar: false,
    },
    Case {
        name: "todos-popover", // By the fixtures' own clock its first session is mid-turn.
        seed: || popover_seed().clock(NOW_MS),
        setup: popover,
        shows: &["todos-popover", "todos-quick-add"],
        sidebar: false,
    },
];

fn open_first(app: &mut TestApp, _: (f32, f32)) {
    ready(app);
    press(&mut app.rt, Key::Enter, Mods::default());
    app.settle();
    pictures_in(app);
}

/// The first todo's pictures are read and decoded before it is drawn.
fn pictures_in(app: &mut TestApp) {
    app.pump_until("its pictures", |rt| {
        rt.state.todos().files.images.wait();
        !rt.state.todos().selected().is_some_and(|i| i.attachments.iter().any(|a| a.display_name.ends_with(".png")))
            || rt.state.todos().files.thumb(&crate::todos::fixture::blob("after.png")).is_some_and(|t| t.size.is_some())
    });
}

fn popover(app: &mut TestApp, _: (f32, f32)) {
    show_session(app);
    cmd_shift(&mut app.rt, 't');
    settle(&mut app.rt);
}
