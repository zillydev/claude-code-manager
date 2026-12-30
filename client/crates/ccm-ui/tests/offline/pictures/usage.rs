//! The sidebar's Usage popover over real replies: every provider's limits, then with each weekly window's pace marked;
//! Claude's limits past the meter's warning and critical, refreshing over its cached bars with the header's refresh icon
//! spinning, and Codex signed out with Retry; Codex's bars kept under a refresh that failed; and, closed, the footer's dot.

use ccm_ui::state::usage::LEAVE_GRACE;

use super::{Case, plain};
use crate::support::{Seed, TestApp, click};
use crate::usage::{
    claude_at, codex_signed_out, codex_then_offline, hover, opencodes_limits, pace_clock, peek, peek_then_fail, with_usage,
};

pub const CASES: [Case; 5] = [
    Case {
        name: "usage-popover",
        seed: every,
        setup: every_one,
        shows: &["usage-popover", "usage-claude", "usage-agy", "usage-codex", "usage-opencode"],
        sidebar: true,
    },
    Case { name: "usage-pace", seed: paced, setup: open, shows: &["usage-popover", "usage-pace-tick", "usage-pace"], sidebar: true },
    Case {
        name: "usage-states",
        seed: states,
        setup: refreshing,
        shows: &["usage-popover", "usage-refresh-spinning", "usage-dot", "usage-retry", "usage-error"],
        sidebar: true,
    },
    Case {
        name: "usage-outdated",
        seed: failing,
        setup: |app, _| peek_then_fail(app),
        shows: &["usage-popover", "usage-bucket-codex/primary", "usage-error", "usage-retry"],
        sidebar: true,
    },
    Case { name: "usage-footer-warning", seed: warning, setup: closed, shows: &["usage-button", "usage-dot"], sidebar: true },
];

/// Claude's second run in the states case, held before its answer (agy runs with stdin closed, which ends a held
/// replay).
const AGAIN: &str = "claude-again";

fn every() -> Seed {
    with_usage(plain().on_fleet())
}

fn paced() -> Seed {
    with_usage(plain().clock(pace_clock()))
}

fn states() -> Seed {
    let claude = claude_at(78, Some(92)).then(claude_at(78, Some(92)).hold(AGAIN, "rate_limits_available"));
    with_usage(plain()).replay_hostless(claude).replay_codex(codex_signed_out())
}

fn failing() -> Seed {
    with_usage(plain().clock(pace_clock())).replay_codex(codex_then_offline())
}

fn warning() -> Seed {
    with_usage(plain()).replay_hostless(claude_at(78, None))
}

fn every_one(app: &mut TestApp, size: (f32, f32)) {
    open(app, size);
    opencodes_limits(app);
}

fn open(app: &mut TestApp, _: (f32, f32)) {
    peek(app);
    hover(&mut app.rt, "usage-popover");
}

/// Every answer in, then Refresh: Claude's second run held, so its cached bars and plan stay while the refresh icon spins.
fn refreshing(app: &mut TestApp, _: (f32, f32)) {
    open(app, (0.0, 0.0));
    click(&mut app.rt, "usage-refresh");
    app.hold(AGAIN);
    app.pump_until("agy's and Codex's answers", |rt| {
        let board = &rt.state.session().data().usage;
        [ccm_domain::Provider::Agy, ccm_domain::Provider::Codex].iter().all(|p| board.get(*p).is_some_and(|u| !u.refreshing))
    });
    hover(&mut app.rt, "usage-popover");
}

/// Every answer in, then the pointer gone: the popover closes once the grace has passed, leaving the footer's dot.
fn closed(app: &mut TestApp, _: (f32, f32)) {
    peek(app);
    app.rt.pointer_leave();
    app.rt.frame(0.0);
    app.rt.frame(LEAVE_GRACE.as_secs_f64() + 0.05);
    app.rt.frame(0.0);
    assert!(!app.rt.state.session().usage_open(), "the popover closed");
}
