//! The mark lane's anchors: a fork's or fork origin's tick sits on, and its press lands on, the divider row under its
//! message, however tall the message; a bookmark's (forked from too or not) on the message's top, below an orphan
//! fork's heading origin; and the marks stay in order down the lane when a mode-hidden one borrows a forked turn.

use ccm_domain::backend::transcript::{Transcript, Turn};
use ccm_domain::marks::{ForkRef, MIN_GAP_PX, RefKind};
use ccm_domain::{LineageRefs, Provider, SessionId, appearance};

use super::super::{Land, Landing, Sources, TranscriptView};
use super::{bash_call, reply, sid, text, transcript, user};

/// The lane's height in these tests, and the tall reply's measured height.
const LANE_H: f32 = 500.0;
const TALL_H: f32 = 3000.0;

/// What a lane is built over besides the turns.
struct Marked<'a> {
    provider: Provider,
    mode: &'a str,
    derived: Vec<ForkRef>,
    bookmarks: Vec<String>,
    lineage: LineageRefs,
}

fn fork(n: u32, at: &str) -> ForkRef {
    ForkRef { session: sid(n), kind: RefKind::Forked, message: at.into() }
}

/// `turns` as `m` marks them, every row measured (`turn:a1` `TALL_H`, the rest 40) and the lane `LANE_H` tall.
fn lane_over(turns: Vec<Turn>, m: &Marked<'_>) -> TranscriptView {
    let mut tv = TranscriptView::default();
    tv.opening(1, sid(1), false);
    assert!(tv.opened(1, Transcript { provider: Some(m.provider), ..transcript(1, turns) }));
    let chip = |_: &SessionId, _: RefKind| Some("Fork".to_owned());
    let clock = |_: Option<i64>| String::new();
    let sources = Sources {
        mode: appearance::by_id(m.mode),
        derived: &m.derived,
        bookmarks: &m.bookmarks,
        lineage: Some(&m.lineage),
        chip: &chip,
        clock: &clock,
        find: None,
        cwd: None,
        pictures: &std::collections::BTreeMap::new(),
        running: false,
        opening: false,
    };
    tv.rebuild(&sources);
    let keys: Vec<String> = tv.rows().iter().map(|r| r.key.clone()).collect();
    let mut y = 0.0;
    for key in keys {
        let h = if key == "turn:a1" { TALL_H } else { 40.0 };
        tv.heights.measured(&key, [0.0, y, 400.0, h]);
        y += h;
    }
    tv.lane_sized(LANE_H);
    tv
}

/// A fork of `sid(7)` cut after the tall reply `a1`; `a2` forked from (`sid(8)`); `a3` bookmarked and forked from
/// (`sid(9)`).
fn marked() -> TranscriptView {
    let turns = vec![
        user("u1", "go"),
        reply("a1", vec![text("A very long answer.")]),
        user("u2", "fork here"),
        reply("a2", vec![text("short")]),
        user("u3", "bookmark here"),
        reply("a3", vec![text("short")]),
    ];
    let lineage = LineageRefs { forked_from: Some(sid(7)), fork_boundary: Some("a1".into()), ..LineageRefs::default() };
    let m = Marked {
        provider: Provider::Claude,
        mode: "default",
        derived: vec![fork(8, "a2"), fork(9, "a3")],
        bookmarks: vec!["a3".into()],
        lineage,
    };
    lane_over(turns, &m)
}

fn row_of(tv: &TranscriptView, key: &str) -> usize {
    tv.rows().iter().position(|r| r.key == key).unwrap_or_else(|| panic!("no row {key}"))
}

#[test]
fn a_fork_or_origin_mark_sits_on_its_divider_and_a_bookmark_on_its_message() {
    let tv = marked();
    let at: Vec<(&str, &str)> = tv.lane().iter().map(|m| (m.target.as_str(), tv.row_key(m.row))).collect();
    assert_eq!(at, [("a1", "origin:a1"), ("a2", "forks:a2"), ("a3", "turn:a3")], "each tick's row");
    let summed = tv.row_tops();
    let y_of = |key: &str| summed.tops[row_of(&tv, key)] / summed.total * LANE_H;
    let Some(origin) = tv.lane_ticks().iter().find(|t| t.marks.contains(&0)) else { panic!("no origin tick") };
    assert!((origin.y - y_of("origin:a1")).abs() < 0.5, "the origin tick at the divider's top: {} vs {}", origin.y, y_of("origin:a1"));
    assert!(origin.y - y_of("turn:a1") > MIN_GAP_PX, "below the tall message's top, not on it: {}", origin.y);
}

#[test]
fn a_marks_press_lands_on_the_row_its_tick_sits_on() {
    let mut tv = marked();
    for (target, want) in [("a1", "origin:a1"), ("a2", "forks:a2"), ("a3", "turn:a3")] {
        tv.jump_to_mark(target.into());
        let landed = match tv.take_landing() {
            Some(Landing::Row(at)) => tv.row_key(at).to_owned(),
            _ => panic!("{target} lands on no row"),
        };
        assert_eq!(landed, want, "{target}");
    }
}

#[test]
fn a_mark_whose_row_is_gone_lands_on_its_message() {
    let mut tv = marked();
    tv.land = Some(Land::Mark { key: "forks:gone".into(), message: "a2".into() });
    assert!(matches!(tv.take_landing(), Some(Landing::Row(at)) if at == row_of(&tv, "turn:a2")));
}

/// In Conversation the tool-only reply `t1` is hidden, its bookmark borrowing the tall forked reply `a1` before it:
/// that mark keeps below `a1`'s fork divider, so it and the bookmarked prompt just under it merge into the fork's tick.
#[test]
fn a_hidden_mark_on_a_forked_turn_keeps_the_lane_in_order() {
    let turns =
        vec![user("u1", "go"), reply("a1", vec![text("A very long answer.")]), reply("t1", vec![bash_call("c1")]), user("u2", "next")];
    let m = Marked {
        provider: Provider::Claude,
        mode: "conversation",
        derived: vec![fork(8, "a1")],
        bookmarks: vec!["t1".into(), "u2".into()],
        lineage: LineageRefs::default(),
    };
    let tv = lane_over(turns, &m);
    let at: Vec<(&str, bool, &str)> = tv.lane().iter().map(|m| (m.target.as_str(), m.hidden, tv.row_key(m.row))).collect();
    assert_eq!(at, [("a1", false, "forks:a1"), ("t1", true, "forks:a1"), ("u2", false, "turn:u2")], "rows down the lane");
    let ticks: Vec<&[usize]> = tv.lane_ticks().iter().map(|t| t.marks.as_slice()).collect();
    assert_eq!(ticks, [[0, 1, 2].as_slice()], "one tick for the three, not the prompt's overlapping the fork's");
}

/// A Codex fork whose parent's file is gone heads its transcript with `origin:head` under the first turn's index: a
/// bookmark on that turn sits on, and lands on, the message's own row.
#[test]
fn a_bookmark_on_an_orphan_forks_first_turn_sits_on_the_message() {
    let turns = vec![user("u1", "first"), reply("a1", vec![text("A very long answer.")]), user("u2", "next")];
    let m = Marked {
        provider: Provider::Codex,
        mode: "default",
        derived: Vec::new(),
        bookmarks: vec!["u1".into()],
        lineage: LineageRefs { forked_from: Some(sid(7)), ..LineageRefs::default() },
    };
    let mut tv = lane_over(turns, &m);
    assert_eq!(tv.row_key(0), "origin:head", "the orphan's origin heads the transcript");
    let rows: Vec<&str> = tv.lane().iter().map(|m| tv.row_key(m.row)).collect();
    assert_eq!(rows, ["turn:u1"]);
    tv.jump_to_mark("u1".into());
    assert!(matches!(tv.take_landing(), Some(Landing::Row(at)) if at == row_of(&tv, "turn:u1")), "the press lands on the message");
}

#[test]
fn unmeasured_row_estimates_count_only_mode_drawn_blocks_and_match_row_tops() {
    let mut blocks = vec![text("Done.")];
    for i in 0..20 {
        blocks.push(bash_call(&format!("c{i}")));
    }
    let turns = vec![user("u1", "go"), reply("a1", blocks)];
    let build = |mode: &str| {
        let mut tv = TranscriptView::default();
        tv.opening(1, sid(1), false);
        assert!(tv.opened(1, Transcript { provider: Some(Provider::Claude), ..transcript(1, turns.clone()) }));
        let chip = |_: &SessionId, _: RefKind| None;
        let clock = |_: Option<i64>| String::new();
        let sources = Sources {
            mode: appearance::by_id(mode),
            derived: &[],
            bookmarks: &[],
            lineage: None,
            chip: &chip,
            clock: &clock,
            find: None,
            cwd: None,
            pictures: &std::collections::BTreeMap::new(),
            running: false,
            opening: false,
        };
        tv.rebuild(&sources);
        tv
    };
    let default_tv = build("default");
    let conv_tv = build("conversation");
    let idx = row_of(&default_tv, "turn:a1");
    assert!(
        default_tv.row_estimate(idx) > conv_tv.row_estimate(idx) * 2.0,
        "Default counts drawn tool cards while Conversation ignores hidden ones: default={} conv={}",
        default_tv.row_estimate(idx),
        conv_tv.row_estimate(idx),
    );
    let tops = conv_tv.row_tops();
    assert_eq!(tops.total, conv_tv.row_estimate(0) + conv_tv.row_estimate(1));
}
