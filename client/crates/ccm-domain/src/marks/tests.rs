use std::collections::BTreeSet;

use proptest::prelude::*;

use super::*;
use crate::appearance::testkit::{assistant, call, copied, forked, row, sid, text, turn, user};
use crate::backend::transcript::TurnKind;

fn fork(id: &str, at: &str) -> ForkRef {
    ForkRef { session: sid(id), kind: RefKind::Forked, message: at.to_owned() }
}

fn copy(id: &str, at: &str) -> ForkRef {
    ForkRef { session: sid(id), kind: RefKind::Copied, message: at.to_owned() }
}

fn turns() -> Vec<Turn> {
    vec![user("u1", "hi"), assistant(&["a1", "a1b"], vec![text("ok")]), user("u2", "more"), assistant(&["a2"], vec![text("ok")])]
}

fn marks_of(all: &[Turn], visible: Option<&[usize]>, derived: &[ForkRef], bookmarks: &[&str], lineage: Option<&LineageRefs>) -> Marks {
    let every: Vec<usize> = (0..all.len()).collect();
    let bookmarks: Vec<String> = bookmarks.iter().map(|b| (*b).to_owned()).collect();
    collect_marks(MarkInput { all, visible: visible.unwrap_or(&every), derived, bookmarks: &bookmarks, lineage })
}

#[test]
fn a_fork_point_matches_by_fork_uuid_or_a_later_uuid_of_a_merged_reply() {
    let mut cut = user("u1", "hi");
    cut.fork_uuid = Some("u1-fork".into());
    let m = marks_of(&[cut], None, &[fork("f", "u1-fork")], &[], None);
    assert_eq!(m.marks.iter().map(|m| m.at).collect::<Vec<_>>(), [0]);

    let m = marks_of(&turns(), None, &[fork("f", "a1b")], &[], None);
    assert_eq!((m.marks.len(), m.marks[0].at, m.marks[0].uuid.as_str()), (1, 1, "a1"));
}

#[test]
fn one_mark_holds_a_fork_a_bookmark_and_the_origin() {
    let lineage = LineageRefs { fork_boundary: Some("u2".into()), ..forked("p", "pm") };
    let m = marks_of(&turns(), None, &[fork("f", "u2"), fork("g", "u2")], &["u2"], Some(&lineage));
    assert_eq!(m.marks.len(), 1);
    let mark = &m.marks[0];
    assert_eq!((mark.at, mark.bookmarked, mark.hidden), (2, true, false));
    assert_eq!(mark.forks, [sid("f"), sid("g")]);
    let origin = Origin { parent: sid("p"), parent_message: Some("pm".into()) };
    assert_eq!(mark.origin.as_ref(), Some(&origin));
    assert_eq!(m.rows.get(&2).and_then(|r| r.origin.as_ref()), Some(&origin));
}

#[test]
fn copies_get_rows_but_never_marks() {
    let m = marks_of(&turns(), None, &[copy("c", "u1")], &[], None);
    assert!(m.marks.is_empty());
    assert_eq!(m.rows.get(&0).map(|r| r.refs.iter().map(|r| r.kind).collect::<Vec<_>>()), Some(vec![RefKind::Copied]));
}

#[test]
fn a_hidden_mark_attaches_to_the_nearest_earlier_drawn_turn() {
    let all = [user("u1", "hi"), assistant(&["tool"], vec![call("Bash", None)]), user("u2", "x")];
    let m = marks_of(&all, Some(&[0, 2]), &[fork("f", "tool")], &[], None);
    assert_eq!(m.marks.len(), 1);
    let mark = &m.marks[0];
    assert_eq!((mark.at, mark.uuid.as_str(), mark.target.as_str(), mark.hidden), (0, "u1", "tool", true));
    assert!(m.rows.get(&0).is_none_or(|r| r.refs.is_empty()));

    let lineage = LineageRefs { forked_from: Some(sid("p")), fork_boundary: Some("tool".into()), ..LineageRefs::default() };
    let m = marks_of(&all, Some(&[0, 2]), &[], &[], Some(&lineage));
    assert_eq!(m.rows.get(&0).and_then(|r| r.origin.as_ref()).map(|o| o.parent.as_str()), Some("p"));

    let all = [assistant(&["tool"], vec![call("Bash", None)]), user("u2", "x")];
    assert!(marks_of(&all, Some(&[1]), &[], &["tool"], None).marks.is_empty(), "nothing drawn before it");
}

/// An OpenCode reply that was stopped names the stop, a turn of its own, as its fork point; and a `/compact` comes with
/// a divider that has no id.
#[test]
fn a_forks_origin_comes_below_everything_it_copied() {
    let origin_at = |all: &[Turn], visible: Option<&[usize]>, boundary: &str| {
        let lineage = LineageRefs { fork_boundary: Some(boundary.to_owned()), ..forked("p", "pm") };
        let m = marks_of(all, visible, &[], &[], Some(&lineage));
        let rows: Vec<usize> = m.rows.iter().filter(|(_, r)| r.origin.is_some()).map(|(&at, _)| at).collect();
        (rows, m.marks.into_iter().map(|m| (m.at, m.target)).collect::<Vec<_>>())
    };
    let mut cut = assistant(&["a1"], vec![text("Half a")]);
    cut.fork_uuid = Some("end".into());
    let stopped = [user("u1", "hi"), cut, turn(&["end"], TurnKind::Interrupted), user("u2", "own")];
    assert_eq!(origin_at(&stopped, None, "end"), (vec![2], vec![(2, "end".to_owned())]));

    let compact = turn(&["c1"], TurnKind::Command { command: "/compact".into(), output: None });
    let divider = turn(&[], TurnKind::Compaction { messages_before: 2, summary: Some("Talk".into()) });
    let compacted = [user("u1", "hi"), compact, divider, user("u2", "own")];
    assert_eq!(origin_at(&compacted, None, "c1"), (vec![2], vec![(1, "c1".to_owned())]), "the jump stays on the message");
    assert_eq!(origin_at(&compacted, Some(&[0, 1, 3]), "c1").0, [1], "below the last one drawn");
}

#[test]
fn unknown_ids_and_plain_sessions_mark_nothing() {
    assert_eq!(marks_of(&turns(), None, &[fork("f", "elsewhere")], &["gone"], None), Marks::default());
    assert_eq!(marks_of(&turns(), None, &[], &[], Some(&forked("p", "pm"))), Marks::default(), "no boundary in this file");
}

#[test]
fn a_uuid_two_turns_carry_marks_the_first_and_only_a_fork_leaves_an_origin() {
    let all = [user("u1", "hi"), assistant(&["a1", "u1"], vec![text("ok")])];
    assert_eq!(marks_of(&all, None, &[], &["u1"], None).marks.iter().map(|m| m.at).collect::<Vec<_>>(), [0]);
    let copy = LineageRefs { fork_boundary: Some("u1".into()), ..copied("p", "pm") };
    assert_eq!(marks_of(&all, None, &[], &[], Some(&copy)), Marks::default(), "a copy has no fork origin");
}

#[test]
fn marks_come_in_transcript_order() {
    let m = marks_of(&turns(), None, &[fork("f", "a2")], &["u1"], None);
    assert_eq!(m.marks.iter().map(|m| m.at).collect::<Vec<_>>(), [0, 3]);
}

#[test]
fn derived_refs_name_the_sessions_cut_from_the_open_one() {
    let rows = [
        row("f", forked("open", "m1")),
        row("c", copied("open", "m2")),
        row("x", forked("other", "m3")),
        row("open", LineageRefs::default()),
    ];
    assert_eq!(derived_refs(&rows, &sid("open")), [fork("f", "m1"), copy("c", "m2")]);
}

#[test]
fn ticks_merge_below_the_gap_and_chain() {
    assert_eq!(merge_ticks(&[0.0, 11.0], MIN_GAP_PX), [vec![0, 1]]);
    assert_eq!(merge_ticks(&[0.0, 12.0], MIN_GAP_PX), [vec![0], vec![1]]);
    assert_eq!(merge_ticks(&[0.0, 10.0, 20.0, 50.0], MIN_GAP_PX), [vec![0, 1, 2], vec![3]]);
    assert!(merge_ticks(&[], MIN_GAP_PX).is_empty());
}

#[test]
fn stepping_goes_past_the_mark_in_view_and_wraps() {
    let tops = [100.0, 500.0, 900.0];
    let step = |top, dir, last| step_target(&tops, top, dir, last);
    assert_eq!((step(300.0, StepDir::Next, None), step(300.0, StepDir::Prev, None)), (Some(1), Some(0)));
    assert_eq!((step(500.0, StepDir::Next, None), step(500.0, StepDir::Prev, None)), (Some(2), Some(0)));
    assert_eq!((step(950.0, StepDir::Next, None), step(50.0, StepDir::Prev, None)), (Some(0), Some(2)));
    assert_eq!(step(700.0, StepDir::Next, Some(LastStep { index: 1, scroll_top: 701.0 })), Some(2));
    assert_eq!(step(700.0, StepDir::Next, Some(LastStep { index: 2, scroll_top: 700.0 })), Some(0));
    assert_eq!(step(700.0, StepDir::Prev, Some(LastStep { index: 0, scroll_top: 698.0 })), Some(2));
    assert_eq!(step(300.0, StepDir::Next, Some(LastStep { index: 2, scroll_top: 700.0 })), Some(1), "the view moved");
    assert_eq!((step(497.0, StepDir::Next, None), step(503.0, StepDir::Prev, None)), (Some(2), Some(0)), "within 4 px is reached");
    assert_eq!(step(300.0, StepDir::Next, Some(LastStep { index: 7, scroll_top: 300.0 })), Some(1), "a stale index is not carried on");
    assert_eq!(step_target(&[], 0.0, StepDir::Next, None), None);
    assert_eq!(
        (tick_fraction(250.0, 1000.0), tick_fraction(2000.0, 1000.0), tick_fraction(-5.0, 1000.0), tick_fraction(10.0, 0.0)),
        (0.25, 1.0, 0.0, 0.0)
    );
}

#[test]
fn titles_and_snippets() {
    let base = Mark { at: 0, uuid: "u".into(), target: "u".into(), forks: Vec::new(), bookmarked: false, origin: None, hidden: false };
    let two = Mark { forks: vec![sid("a"), sid("b")], ..base.clone() };
    assert_eq!(mark_title(&two, "snip", "Default"), "Forked from: snip · 2 forks");
    assert_eq!(mark_title(&Mark { bookmarked: true, ..base.clone() }, "snip", "Default"), "Bookmark: snip");
    let origin = Some(Origin { parent: sid("p"), parent_message: None });
    assert_eq!(mark_title(&Mark { origin, ..base.clone() }, "snip", "Default"), "This session was forked from its parent here: snip");
    let all = Mark { forks: vec![sid("a")], bookmarked: true, hidden: true, ..base };
    assert_eq!(mark_title(&all, "snip", "Conversation"), "Hidden in Conversation mode: Forked from · Bookmark: snip · 1 fork");

    assert_eq!(turn_snippet(&user("u", "line one\n\nline two")), "line one line two");
    assert_eq!(turn_snippet(&user("u", &"x".repeat(80))).chars().count(), 60);
    assert_eq!(turn_snippet(&assistant(&["a"], vec![call("Bash", None), text("said")])), "said");
    assert_eq!(turn_snippet(&assistant(&["a"], vec![call("Bash", None)])), "Bash");
    assert_eq!(turn_snippet(&turn(&["c"], TurnKind::Command { command: "/clear".into(), output: None })), "/clear");
    assert_eq!(turn_snippet(&turn(&["b"], TurnKind::Bash { command: "ls".into(), output: None, stderr: None })), "! ls");
}

#[test]
fn a_bookmark_toggle_clears_every_line_a_turn_holds_or_sets_its_head() {
    let lines = |ids: &[&str]| ids.iter().map(|s| (*s).to_owned()).collect::<Vec<String>>();
    assert_eq!(bookmark_toggles("a1", &lines(&["a1", "a1b"]), &lines(&["a1b"])), ["a1b"], "one toggle clears a merged reply");
    assert_eq!(bookmark_toggles("a1", &lines(&["a1", "a1b"]), &lines(&["a1", "a1b", "z"])), ["a1", "a1b"]);
    assert_eq!(bookmark_toggles("a1", &lines(&["a1", "a1b"]), &lines(&["z"])), ["a1"], "an unmarked turn marks its head");
    assert_eq!(bookmark_toggles("c", &[], &[]), ["c"], "a turn of no lines still marks its head");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn merged_ticks_partition_the_tops_in_order(gaps in prop::collection::vec(0u16..40, 0..24), min_gap in 1u16..20) {
        let tops: Vec<f32> = gaps.iter().scan(0.0, |top, &g| { *top += f32::from(g); Some(*top) }).collect();
        let min_gap = f32::from(min_gap);
        let groups = merge_ticks(&tops, min_gap);
        prop_assert_eq!(groups.concat(), (0..tops.len()).collect::<Vec<_>>());
        prop_assert!(groups.iter().all(|g| !g.is_empty()));
        for g in &groups {
            prop_assert!(g.windows(2).all(|w| tops[w[1]] - tops[w[0]] < min_gap));
        }
        for pair in groups.windows(2) {
            let (last, first) = (pair[0][pair[0].len() - 1], pair[1][0]);
            prop_assert!(tops[first] - tops[last] >= min_gap);
        }
    }

    #[test]
    fn a_step_always_lands_on_a_mark(
        n in 0usize..8,
        top in 0u16..1000,
        next in any::<bool>(),
        last in prop::option::of((0usize..10, 0u16..1000)),
    ) {
        let tops: Vec<f32> = (0..n).map(|i| (i * 120) as f32).collect();
        let dir = if next { StepDir::Next } else { StepDir::Prev };
        let last = last.map(|(index, t)| LastStep { index, scroll_top: f32::from(t) });
        let got = step_target(&tops, f32::from(top), dir, last);
        prop_assert_eq!(got.is_some(), n > 0);
        prop_assert!(got.is_none_or(|i| i < n));
    }

    #[test]
    fn each_marked_message_gets_one_mark_on_a_drawn_turn(
        drawn in prop::collection::vec(any::<bool>(), 1..12),
        picks in prop::collection::vec(0usize..12, 0..8),
    ) {
        let all: Vec<Turn> = (0..drawn.len()).map(|i| user(&format!("u{i}"), "x")).collect();
        let visible: Vec<usize> = (0..drawn.len()).filter(|&i| drawn[i]).collect();
        let bookmarks: Vec<&str> = picks.iter().map(|p| all[p % all.len()].uuid.as_str()).collect();
        let m = marks_of(&all, Some(&visible), &[], &bookmarks, None);
        let targets: BTreeSet<&str> = m.marks.iter().map(|m| m.target.as_str()).collect();
        prop_assert_eq!(targets.len(), m.marks.len());
        let marked: BTreeSet<usize> = picks.iter().map(|p| p % all.len()).filter(|&i| (0..=i).any(|j| drawn[j])).collect();
        prop_assert_eq!(m.marks.len(), marked.len(), "a mark for every marked turn with a drawn turn at or before it");
        prop_assert!(m.marks.windows(2).all(|w| w[0].at <= w[1].at));
        for mark in &m.marks {
            prop_assert!(mark.at < visible.len());
            let Some(target) = all.iter().position(|t| t.uuid == mark.target) else { panic!("{} is no turn", mark.target) };
            let nearest = visible.iter().copied().filter(|&i| i <= target).max();
            prop_assert_eq!(Some(visible[mark.at]), nearest, "the nearest drawn turn at or before");
            prop_assert_eq!(&mark.uuid, &all[visible[mark.at]].uuid);
            prop_assert_eq!(mark.hidden, mark.target != mark.uuid);
        }
    }
}
