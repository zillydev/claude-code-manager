//! The header's and find's picture cases: the find bar over a session of thirty exchanges with its matches painted and
//! the ruler beside the scroll; find inside a card's output (tool calls included) and on an edit's diff line, selected; the
//! Details popover with the transcript's figures for a Claude and an Agy session; the lineage tree from the captured
//! family's root and from a fork of a fork; and a match running from a slash command's `/name` pill into its bubble.

use ccm_ui::WindowShell;
use rune::{Key, KeyEvent, Mods, Runtime};

use super::transcript::{AGY, CLAUDE, at_top, commands_seed, long_seed, open};
use super::{Case, plain};
use crate::support::{TestApp, click, settle};
use crate::test_app::commands;

pub const CASES: [Case; 9] = [
    Case { name: "find-long", seed: plain, setup: find_long, shows: &["find-bar", "find-ruler", "find-bar-index"], sidebar: false },
    Case { name: "find-card", seed: plain, setup: find_card, shows: &["find-bar", "find-ruler"], sidebar: false },
    Case { name: "find-diff", seed: plain, setup: find_diff, shows: &["find-bar", "find-ruler"], sidebar: false },
    Case { name: "find-invalid", seed: long_seed, setup: find_invalid, shows: &["find-bar-error"], sidebar: false },
    Case {
        name: "details-claude",
        seed: long_seed,
        setup: details_claude,
        shows: &["details", "details-models", "details-lifetime", "details-duration"],
        sidebar: false,
    },
    Case { name: "details-agy", seed: plain, setup: details_agy, shows: &["details", "details-lifetime"], sidebar: false },
    Case { name: "lineage-family", seed: plain, setup: lineage, shows: &["lineage", "you"], sidebar: false },
    Case { name: "lineage-deep", seed: plain, setup: lineage_deep, shows: &["lineage", "you"], sidebar: false },
    Case {
        name: "find-command",
        seed: commands_seed,
        setup: find_command,
        shows: &["find-bar", "command-pill", "find-active"],
        sidebar: false,
    },
];

/// ⌘F, `query`, and the typing pause.
fn find(rt: &mut Runtime<WindowShell>, query: &str) {
    rt.key(KeyEvent { key: Key::Command('f'), mods: Mods { cmd: true, ..Mods::default() } });
    rt.frame(0.0);
    rt.key(KeyEvent { key: Key::Text(query.to_owned()), mods: Mods::default() });
    rt.frame(0.3);
    settle(rt);
}

fn next(rt: &mut Runtime<WindowShell>, n: usize) {
    for _ in 0..n {
        rt.key(KeyEvent { key: Key::Command('g'), mods: Mods { cmd: true, ..Mods::default() } });
        rt.frame(0.0);
        settle(rt);
    }
}

/// The slash-commands session at its top, Find on a match from `/swarm`'s pill into its bubble.
fn find_command(app: &mut TestApp, _: (f32, f32)) {
    at_top(app, commands::NAME);
    find(&mut app.rt, "swarm I want");
    next(&mut app.rt, 1);
}

/// `shapes/long-line`'s thirty exchanges, each prompt and reply saying "Then this.".
fn find_long(app: &mut TestApp, _: (f32, f32)) {
    open(app, "shapes/long-line");
    find(&mut app.rt, "Then this");
    next(&mut app.rt, 2);
}

/// A file the reply's Glob and Bash calls list, found in their output.
fn find_card(app: &mut TestApp, _: (f32, f32)) {
    open(app, CLAUDE);
    find(&mut app.rt, "calc.py");
    click(&mut app.rt, "find-bar-tools");
    next(&mut app.rt, 1);
}

/// An Edit's changed line: its card opens and the line is selected in its box.
fn find_diff(app: &mut TestApp, _: (f32, f32)) {
    open(app, "claude-edit-diff");
    find(&mut app.rt, "def sum_two");
    click(&mut app.rt, "find-bar-tools");
}

fn find_invalid(app: &mut TestApp, _: (f32, f32)) {
    open(app, "long");
    find(&mut app.rt, "(sum_two");
    click(&mut app.rt, "find-bar-regex");
}

fn details_claude(app: &mut TestApp, _: (f32, f32)) {
    open(app, "long");
    click(&mut app.rt, "header-details");
}

fn details_agy(app: &mut TestApp, _: (f32, f32)) {
    open(app, AGY);
    click(&mut app.rt, "header-details");
}

fn lineage(app: &mut TestApp, _: (f32, f32)) {
    open(app, "lineage-family/root");
    click(&mut app.rt, "header-tree");
    app.pump_until("the tree", |rt| crate::support::elements(rt).has("lineage"));
    settle(&mut app.rt);
}

/// The tree from `fork-a-a`, a fork of a fork of the root.
fn lineage_deep(app: &mut TestApp, _: (f32, f32)) {
    open(app, "lineage-family/fork-a-a");
    click(&mut app.rt, "header-tree");
    app.pump_until("the tree", |rt| crate::support::elements(rt).has("lineage"));
    settle(&mut app.rt);
}
