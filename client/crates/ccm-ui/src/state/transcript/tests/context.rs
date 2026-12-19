//! A settled reply's context footer: its window and the move since the last reply drawn with one, none while the
//! running turn's reply may still grow, and a delta that settles a reply's usage draws its figure.

use ccm_domain::backend::transcript::{TranscriptDelta, Turn, TurnKind};

use super::{opened, rebuild, rebuild_opening, rebuild_running, text, turn, user};
use crate::state::transcript::{RowKind, TranscriptView};

fn reply(uuid: &str, context_tokens: Option<u64>) -> Turn {
    let kind = TurnKind::Assistant {
        model: Some("claude-opus-5-5".into()),
        effort: None,
        fast: None,
        context_tokens,
        block_times: Vec::new(),
        blocks: vec![text("ok")],
    };
    turn(uuid, kind)
}

/// Each reply row's footer, in order.
fn footers(tv: &TranscriptView) -> Vec<Option<String>> {
    let replies = tv.rows().iter().filter(|r| matches!(tv.turns()[r.turn].kind, TurnKind::Assistant { .. }));
    replies
        .filter_map(|r| match &r.kind {
            RowKind::Turn(tr) => Some(tr.context.clone()),
            _ => None,
        })
        .collect()
}

fn says(s: &str) -> Option<String> {
    Some(s.to_owned())
}

#[test]
fn each_reply_reads_its_window_and_its_move_since_the_last_one_with_usage() {
    let tv = opened(vec![
        user("u1", "a"),
        reply("a1", Some(14_303)),
        user("u2", "b"),
        reply("a2", Some(142_805)),
        user("u3", "c"),
        reply("a3", Some(142_805)),
        user("u4", "d"),
        reply("a4", None),
        user("u5", "e"),
        reply("a5", Some(0)),
        turn("", TurnKind::Compaction { messages_before: 10, summary: None }),
        user("u6", "f"),
        reply("a6", Some(15_200)),
    ]);
    assert_eq!(
        footers(&tv),
        [says("14k context"), says("142k context (+128k)"), says("142k context"), None, None, says("15k context (\u{2212}127k)"),],
        "no move reads as none, no usage draws nothing and is no baseline, and a compaction's drop reads as one"
    );
}

/// The running turn's reply may still grow: its footer waits until the turn ends, and its row redraws then.
#[test]
fn the_running_turns_reply_draws_its_footer_once_the_turn_ends() {
    let mut tv = opened(vec![user("u1", "a"), reply("a1", Some(14_000)), user("u2", "b"), reply("a2", Some(20_500))]);
    rebuild_running(&mut tv, "default", &[], true);
    assert_eq!(footers(&tv), [says("14k context"), None]);
    let rev = tv.rows().last().map(|r| r.rev);
    rebuild_running(&mut tv, "default", &[], false);
    assert_eq!(footers(&tv), [says("14k context"), says("20k context (+6k)")]);
    assert_ne!(tv.rows().last().map(|r| r.rev), rev, "the memo redraws the settled row");
}

/// A sent prompt opens a turn the file does not hold yet: the reply before it is the ended turn's and keeps its footer
/// (its row neither shrinks nor grows); once the file holds the prompt and the new reply, that reply waits for the end.
#[test]
fn a_sent_prompt_leaves_the_ended_turns_footer_until_the_file_holds_the_new_turn() {
    let mut tv = opened(vec![user("u1", "a"), reply("a1", Some(14_000))]);
    let settled = tv.rows().to_vec();
    rebuild_opening(&mut tv);
    assert_eq!(footers(&tv), [says("14k context")], "the turn on its way wrote nothing");
    assert_eq!(tv.rows(), &settled[..], "the ended reply's row is unchanged");
    let landed = TranscriptDelta { from: 2, turns: vec![user("u2", "b"), reply("a2", Some(20_500))], ..TranscriptDelta::default() };
    assert!(tv.delta(1, landed));
    rebuild_running(&mut tv, "default", &[], true);
    assert_eq!(footers(&tv), [says("14k context"), None], "the running turn's own reply waits");
}

/// A delta that replaces the last reply with its usage settled (Agy's planner step finishing) draws its new figure.
#[test]
fn a_delta_settling_a_replys_usage_redraws_its_footer() {
    let mut tv = opened(vec![user("u1", "a"), reply("a1", Some(9_000)), user("u2", "b"), reply("a2", None)]);
    assert_eq!(footers(&tv), [says("9k context"), None]);
    assert!(tv.delta(1, TranscriptDelta { from: 3, turns: vec![reply("a2", Some(12_400))], ..TranscriptDelta::default() }));
    rebuild(&mut tv, "default", &[]);
    assert_eq!(footers(&tv), [says("9k context"), says("12k context (+3k)")]);
}
