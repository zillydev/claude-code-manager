//! The header's and find's picture cases: the find bar over `long-session` with its matches painted and the ruler
//! beside the scroll; find inside an opened card (`cards`, tool calls included) and on an edit's diff line, selected;
//! the Details popover with the
//! transcript's figures for a Claude and an Agy session; the mode menu; and the lineage tree over `long-session` and from
//! three levels down `lineage-family`, whose two loop sessions fork from each other.

use ccm_ui::State;
use rune::{Key, KeyEvent, Mods, Runtime};

use super::Case;
use super::transcript::{open, plain};
use crate::support::{click, settle};

pub const CASES: [Case; 8] = [
    Case {
        name: "find-long",
        scenario: "long-session",
        data: plain,
        setup: find_long,
        shows: &["find-bar", "find-ruler", "find-bar-index"],
        sidebar: false,
    },
    Case { name: "find-card", scenario: "cards", data: plain, setup: find_card, shows: &["find-bar", "find-ruler"], sidebar: false },
    Case { name: "find-diff", scenario: "cards", data: plain, setup: find_diff, shows: &["find-bar", "find-ruler"], sidebar: false },
    Case { name: "find-invalid", scenario: "long-session", data: plain, setup: find_invalid, shows: &["find-bar-error"], sidebar: false },
    Case {
        name: "details-claude",
        scenario: "long-session",
        data: plain,
        setup: details_claude,
        shows: &["details", "details-models", "details-lifetime", "details-duration"],
        sidebar: false,
    },
    Case {
        name: "details-agy",
        scenario: "cards",
        data: plain,
        setup: details_agy,
        shows: &["details", "details-lifetime"],
        sidebar: false,
    },
    Case { name: "lineage-family", scenario: "long-session", data: plain, setup: lineage, shows: &["lineage", "you"], sidebar: false },
    Case { name: "lineage-deep", scenario: "lineage-family", data: plain, setup: lineage_deep, shows: &["lineage", "you"], sidebar: false },
];

/// ⌘F, `query`, and the typing pause.
fn find(rt: &mut Runtime<State>, query: &str) {
    rt.key(KeyEvent { key: Key::Command('f'), mods: Mods { cmd: true, ..Mods::default() } });
    rt.frame(0.0);
    rt.key(KeyEvent { key: Key::Text(query.to_owned()), mods: Mods::default() });
    rt.frame(0.3);
    settle(rt);
}

fn next(rt: &mut Runtime<State>, n: usize) {
    for _ in 0..n {
        rt.key(KeyEvent { key: Key::Command('g'), mods: Mods { cmd: true, ..Mods::default() } });
        rt.frame(0.0);
        settle(rt);
    }
}

fn find_long(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xa01);
    find(rt, "module 7.");
    next(rt, 2);
}

fn find_card(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xe01);
    find(rt, "fetch_app_logs");
    click(rt, "find-bar-tools");
    next(rt, 1);
}

/// An Edit's changed line: its card opens and the line is selected in the middle of its box.
fn find_diff(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xe01);
    find(rt, "inode: u64");
    click(rt, "find-bar-tools");
}

fn find_invalid(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xa01);
    find(rt, "(module");
    click(rt, "find-bar-regex");
}

fn details_claude(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xa01);
    click(rt, "header-details");
}

fn details_agy(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xe02);
    click(rt, "header-details");
}

fn lineage(rt: &mut Runtime<State>, _: (f32, f32)) {
    open(rt, 0xa01);
    click(rt, "header-tree");
    settle(rt);
}

/// The tree from `0xc05`, a fork of a fork of the root.
fn lineage_deep(rt: &mut Runtime<State>, _: (f32, f32)) {
    crate::transcript::open(rt, &crate::session_rows::ns(0xc05));
    click(rt, "header-tree");
    settle(rt);
}
