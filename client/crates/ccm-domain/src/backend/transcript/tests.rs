//! Folding a delta: turns replace from `from`, late results settle their calls (the later of two for one call), the
//! heading moves as one, and a delta folded twice changes nothing.

use proptest::prelude::*;

use super::{Block, ToolResult, Transcript, TranscriptDelta, Turn, TurnKind, TurnStats};
use crate::appearance::testkit::{assistant, call, sid, text, user};
use crate::session::Provider;

fn transcript(turns: Vec<Turn>) -> Transcript {
    Transcript {
        machine: Default::default(),
        session: sid("00000001-5e55-4000-8000-000000000001"),
        provider: Some(Provider::Claude),
        title: "Title".into(),
        latest_prompt: Some("first".into()),
        turns,
        branch: None,
        stats: TurnStats::default(),
    }
}

fn result_of(t: &Turn, id: &str) -> Option<String> {
    let TurnKind::Assistant { blocks, .. } = &t.kind else { return None };
    blocks.iter().find_map(|b| match b {
        Block::ToolCall { id: own, result, .. } if own == id => result.as_ref().map(|r| r.text.clone()),
        _ => None,
    })
}

#[test]
fn turns_replace_from_the_delta_and_a_late_result_settles_its_call() {
    let mut t = transcript(vec![user("u1", "go"), assistant(&["a1"], vec![call("Bash", None)]), user("u2", "and")]);
    let late = ToolResult::text("t-Bash", "done", false);
    let delta = TranscriptDelta { from: 2, turns: vec![user("u2", "and then")], results: vec![late], ..TranscriptDelta::default() };
    let changed = delta.apply_turns(&mut t.turns.clone());
    assert_eq!(changed, [1, 2], "the settled call's turn and every replaced one");
    t.apply(delta);
    assert_eq!(result_of(&t.turns[1], "t-Bash").as_deref(), Some("done"));
    assert_eq!(t.turns[2], user("u2", "and then"));
    assert_eq!(t.turns.len(), 3);
}

#[test]
fn a_heading_carries_title_and_latest_prompt_together() {
    let mut t = transcript(vec![user("u1", "go")]);
    t.apply(TranscriptDelta { from: 1, stats: Some(TurnStats { messages: 4, ..TurnStats::default() }), ..TranscriptDelta::default() });
    assert_eq!((t.title.as_str(), t.latest_prompt.as_deref(), t.stats.messages), ("Title", Some("first"), 4), "no heading keeps both");
    t.apply(TranscriptDelta { from: 1, title: Some("Renamed".into()), latest_prompt: None, ..TranscriptDelta::default() });
    assert_eq!((t.title.as_str(), t.latest_prompt), ("Renamed", None), "a heading with no prompt clears it");
}

#[test]
fn a_result_for_a_call_already_settled_the_same_way_changes_nothing() {
    let mut turns = vec![assistant(&["a1"], vec![call("Read", Some("x")), text("ok")])];
    let same = ToolResult::text("t-Read", "x", false);
    let delta = TranscriptDelta { from: 1, results: vec![same], ..TranscriptDelta::default() };
    assert!(delta.apply_turns(&mut turns).is_empty());
}

#[test]
fn a_result_sent_twice_in_one_delta_keeps_the_later_one() {
    let mut turns = vec![assistant(&["a1"], vec![call("Bash", None)])];
    let (first, later) = (ToolResult::text("t-Bash", "running", false), ToolResult::text("t-Bash", "done", false));
    let delta = TranscriptDelta { from: 1, results: vec![first.clone(), later.clone()], ..TranscriptDelta::default() };
    assert_eq!(delta.apply_turns(&mut turns), [0]);
    assert_eq!(result_of(&turns[0], "t-Bash").as_deref(), Some("done"));
    let again = TranscriptDelta { from: 1, results: vec![first, later], ..TranscriptDelta::default() };
    assert!(again.apply_turns(&mut turns).is_empty(), "folded again, the later one already stands");
}

fn any_turn() -> impl Strategy<Value = Turn> {
    let calls = prop::collection::vec((0u8..4, prop::option::of("[a-z]{0,3}")), 0..3);
    (0u8..3, "[a-z]{1,4}", calls).prop_map(|(kind, uuid, calls)| match kind {
        0 => user(&uuid, &uuid),
        _ => {
            let blocks = calls
                .into_iter()
                .map(|(n, r)| Block::ToolCall {
                    id: format!("t{n}"),
                    name: "Bash".into(),
                    input_json: "{}".into(),
                    summary: String::new(),
                    result: r.map(|r| ToolResult::text(format!("t{n}"), r, false)),
                    context_tokens: None,
                })
                .collect();
            assistant(&[uuid.as_str()], blocks)
        }
    })
}

fn any_delta() -> impl Strategy<Value = TranscriptDelta> {
    let results = prop::collection::vec((0u8..4, "[a-z]{0,3}"), 0..3);
    (0u32..8, prop::collection::vec(any_turn(), 0..4), results, prop::option::of("[A-Z][a-z]{0,4}")).prop_map(
        |(from, turns, results, title)| {
            let results = results.into_iter().map(|(n, r)| ToolResult::text(format!("t{n}"), r, false)).collect();
            TranscriptDelta { from, turns, results, title, latest_prompt: None, stats: None }
        },
    )
}

proptest! {
    #[test]
    fn a_fresh_view_caught_up_is_the_render(turns in prop::collection::vec(any_turn(), 0..6), messages in 0u32..9, prompt in prop::option::of("[a-z]{1,5}")) {
        let mut rendered = transcript(turns);
        rendered.latest_prompt = prompt;
        rendered.stats = TurnStats { messages, output_tokens: u64::from(messages) * 7, ..TurnStats::default() };
        let mut view = Transcript::fresh(rendered.session.clone(), rendered.provider);
        view.apply(rendered.catch_up());
        prop_assert_eq!(view, rendered);
    }

    #[test]
    fn folding_the_same_delta_twice_changes_nothing(turns in prop::collection::vec(any_turn(), 0..6), delta in any_delta()) {
        let mut once = transcript(turns);
        once.apply(delta.clone());
        let mut twice = once.clone();
        twice.apply(delta.clone());
        prop_assert_eq!(&once, &twice);
        let mut again = once.turns.clone();
        prop_assert!(delta.apply_turns(&mut again).iter().all(|&at| at >= delta.from as usize), "only replaced turns change on a refold");
    }

    #[test]
    fn a_delta_never_touches_turns_before_it_but_by_settling(turns in prop::collection::vec(any_turn(), 0..6), delta in any_delta()) {
        let mut t = transcript(turns.clone());
        let changed = delta.apply_turns(&mut t.turns);
        let from = (delta.from as usize).min(turns.len());
        let len = if delta.from as usize > turns.len() { turns.len() } else { from + delta.turns.len() };
        prop_assert_eq!(t.turns.len(), len, "a delta past the end leaves the turns as they were");
        for (at, before) in turns.iter().enumerate().take(from) {
            prop_assert_eq!(changed.contains(&at), &t.turns[at] != before);
        }
    }
}
