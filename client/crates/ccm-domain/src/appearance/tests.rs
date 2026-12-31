use std::collections::BTreeSet;

use proptest::prelude::*;

use super::testkit::{assistant, call, text, turn, user};
use super::*;
use crate::backend::transcript::{Block, Turn, TurnKind};

fn real_thinking() -> Block {
    Block::Thinking { text: String::new(), summarized: false }
}

fn ids() -> Vec<&'static str> {
    MODES.iter().map(|m| m.id).collect()
}

#[test]
fn the_five_presets_are_in_cycle_order_with_unique_ids() {
    assert_eq!(ids(), ["default", "conversation", "inputs", "truncated", "everything"]);
    assert_eq!(ids().into_iter().collect::<BTreeSet<_>>().len(), MODES.len());
    assert_eq!(default_mode().id, "default");
}

#[test]
fn default_is_pinned_knob_by_knob() {
    let m = by_id("default");
    assert_eq!(m.tool_calls, Visibility::Shown);
    assert_eq!(m.tool_input, Part { show: Fold::Collapsed, height: Height::Scroll });
    assert_eq!(m.tool_output, Part { show: Fold::Collapsed, height: Height::Scroll });
    assert_eq!(m.diffs, Part { show: Fold::Collapsed, height: Height::Scroll });
    assert_eq!(m.task_notifications, Part { show: TaskFold::Collapsed, height: Height::Scroll });
    assert_eq!(m.compaction_summary, Part { show: SummaryFold::Open, height: Height::Full });
    assert_eq!(
        (m.shell_output, m.narration, m.thinking, m.system_lines),
        (Height::Scroll, Visibility::Shown, Fold::Collapsed, Visibility::Shown)
    );
    assert!(!m.hides_kinds());
}

#[test]
fn each_preset_sets_its_levels() {
    let c = by_id("conversation");
    assert_eq!(
        (c.tool_calls, c.narration, c.system_lines, c.task_notifications.show),
        (Visibility::Hidden, Visibility::Hidden, Visibility::Hidden, TaskFold::Hidden)
    );
    assert!(c.hides_kinds());

    let i = by_id("inputs");
    assert_eq!((i.tool_input.show, i.diffs.show, i.tool_output.show), (Fold::Open, Fold::Open, Fold::Collapsed));
    assert_eq!(i.tool_input.height, Height::Scroll);

    let t = by_id("truncated");
    let clamps = [
        t.tool_input.height,
        t.tool_output.height,
        t.diffs.height,
        t.task_notifications.height,
        t.compaction_summary.height,
        t.shell_output,
    ];
    assert_eq!(clamps, [12, 15, 30, 15, 20, 15].map(Height::Clamp));
    assert_eq!(t.thinking, Fold::Open);

    let e = by_id("everything");
    assert_eq!([e.tool_input.height, e.tool_output.height, e.diffs.height, e.task_notifications.height, e.shell_output], [Height::Full; 5]);
    assert_eq!(e.compaction_summary, Part { show: SummaryFold::Open, height: Height::Full });
    assert_eq!((e.thinking, e.tool_input.show), (Fold::Open, Fold::Open));
    assert_eq!(SCROLL_PX.tool_input + SCROLL_PX.diffs, 600);
}

#[test]
fn an_unknown_id_reads_as_default_and_next_wraps() {
    assert_eq!(by_id("gone").id, "default");
    assert_eq!(next("everything").id, "default");
    assert_eq!(next("default").id, "conversation");
    assert_eq!(next("gone").id, "conversation", "an unknown id steps from the default");
}

#[test]
fn conversation_keeps_the_prose() {
    let turns = vec![
        user("u1", "hi"),
        assistant(&["a1"], vec![call("Bash", Some("ok"))]),
        assistant(&["a2"], vec![text("done"), call("Bash", Some("ok"))]),
        turn(&["s1"], TurnKind::System { text: "compacting".into() }),
        turn(&["t1"], TurnKind::TaskNotification { text: "agent done".into(), status: None, summary: None }),
        assistant(&["a3"], vec![real_thinking()]),
        assistant(&["a4"], vec![Block::Narration { text: "looking".into() }]),
        assistant(&["a5"], vec![Block::thinking("Compare the caches.")]),
        assistant(&["a6"], vec![Block::thinking("Read first."), text("Read.")]),
    ];
    let kept = by_id("conversation").kept(&turns);
    assert_eq!(kept, [0, 2, 5, 8], "a reply of real thinking alone renders as in the default; one of summaries alone drops");
    assert_eq!(by_id("default").kept(&turns), (0..turns.len()).collect::<Vec<_>>());
    let applied = by_id("conversation").apply(&turns);
    assert!(std::ptr::eq(applied[1], &turns[2]), "apply borrows the original turns");
}

#[test]
fn an_answered_question_stays_when_tool_calls_are_hidden() {
    let conv = by_id("conversation");
    let answered = assistant(&["a"], vec![call("AskUserQuestion", Some("User has answered: \"Which?\"=\"A\". You can now continue"))]);
    let agy = assistant(&["b"], vec![call("ask_question", Some("A1: Small\nA2: User Skipped"))]);
    let dismissed = assistant(&["c"], vec![call("AskUserQuestion", Some("The user doesn't want to proceed with this tool use."))]);
    let opencode = [r#"User has answered your questions: "Which?"="A". You can now continue"#, "The user dismissed this question"];
    for said in opencode {
        assert!(conv.keep_turn(&assistant(&["o"], vec![call("question", Some(said))])), "{said}");
    }
    assert!(!conv.keep_turn(&assistant(&["o"], vec![call("question", Some("Tool execution interrupted"))])));
    let pending = assistant(&["d"], vec![call("AskUserQuestion", None)]);
    let errored = assistant(&["e"], vec![call("AskUserQuestion", Some("Error: bad input"))]);
    assert!(conv.keep_turn(&answered) && conv.keep_turn(&agy) && conv.keep_turn(&dismissed));
    assert!(!conv.keep_turn(&pending) && !conv.keep_turn(&errored));
    assert!(conv.keep_turn(&assistant(&["p"], vec![call("request_user_input_async", None)])), "one Codex posted reads as its words");
    let agy_result = |r: &str| is_answered_ask("ask_question", Some(&crate::backend::transcript::ToolResult::text("x", r, false)));
    assert!(agy_result("A1: User Skipped\nA2: User Skipped"), "a dismissal");
    assert!(agy_result("A1:\nsmall\nA2:"), "an answer may start on the next line");
    assert!(!agy_result("A1:\nA2:   "), "empty answers record nothing");
    assert!(!agy_result("A1: \nA2: User Skipped"), "skipped beside an empty answer records nothing");
    let codex_result = |r: &str| is_answered_ask("request_user_input", Some(&crate::backend::transcript::ToolResult::text("x", r, false)));
    assert!(codex_result(r#"{"answers":{"language":{"answers":["Rust"]}}}"#) && codex_result(r#"{"answers":{}}"#), "answered, or closed");
    assert!(!codex_result("request_user_input is unavailable in Default mode") && !codex_result("[redacted]"));
    assert!(
        !is_answered_ask("Bash", None)
            && !is_answered_ask("Bash", Some(&crate::backend::transcript::ToolResult::text("x", "\"a\"=\"b\"", false)))
    );
}

#[test]
fn a_reply_draws_only_once_a_block_does() {
    let m = by_id("default");
    let waiting = |id: &str| id == "t-AskUserQuestion";
    assert!(!m.turn_draws(&assistant(&["a"], vec![real_thinking()]), waiting));
    let summary = assistant(&["a"], vec![Block::thinking("Read the cache first.")]);
    assert!(m.turn_draws(&summary, waiting), "a ∴ line draws");
    assert!(!by_id("conversation").turn_draws(&summary, waiting), "hidden with narration");
    assert!(!m.turn_draws(&assistant(&["a"], vec![call("AskUserQuestion", None)]), waiting));
    assert!(m.turn_draws(&assistant(&["a"], vec![call("AskUserQuestion", None), text("hi")]), waiting));
    assert!(m.turn_draws(&user("u", "hi"), waiting));
    assert!(!by_id("conversation").turn_draws(&assistant(&["a"], vec![call("Bash", None)]), |_| false));
}

#[test]
fn edits_fold_under_diffs_and_the_rest_under_tool_input() {
    let m = by_id("truncated");
    assert_ne!(m.diffs, m.tool_input, "the clamps differ, so the knob chosen shows");
    assert_eq!(m.input_part("Edit"), m.diffs);
    assert_eq!(m.input_part("replace_file_content"), m.diffs);
    assert_eq!(m.input_part("Bash"), m.tool_input);
}

#[test]
fn any_one_hiding_knob_makes_a_mode_drop_turns() {
    let base = *default_mode();
    let one_knob = [
        Mode { tool_calls: Visibility::Hidden, ..base },
        Mode { narration: Visibility::Hidden, ..base },
        Mode { system_lines: Visibility::Hidden, ..base },
        Mode { task_notifications: Part { show: TaskFold::Hidden, height: Height::Scroll }, ..base },
        Mode { compaction_summary: Part { show: SummaryFold::Hidden, height: Height::Full }, ..base },
    ];
    let turns = [
        assistant(&["a"], vec![call("Bash", Some("ok"))]),
        assistant(&["n"], vec![Block::Narration { text: "n".into() }]),
        turn(&["s"], TurnKind::System { text: "s".into() }),
        turn(&["t"], TurnKind::TaskNotification { text: "t".into(), status: None, summary: None }),
        turn(&["c"], TurnKind::Compaction { messages_before: 1, summary: None }),
    ];
    for (i, mode) in one_knob.iter().enumerate() {
        assert!(mode.hides_kinds(), "knob {i}");
        let dropped: Vec<usize> = (0..turns.len()).filter(|j| !mode.kept(&turns).contains(j)).collect();
        assert_eq!(dropped, [i], "knob {i} drops only its own kind");
    }
}

#[test]
fn summarized_thinking_follows_narration_and_real_thinking_never_draws() {
    let summary = Block::thinking("Check the callers.");
    assert_eq!(summary, Block::Thinking { text: "Check the callers.".into(), summarized: true });
    assert_eq!(Block::thinking("  \n"), Block::Thinking { text: "  \n".into(), summarized: false });
    for mode in MODES.iter() {
        let shown = mode.narration == Visibility::Shown;
        assert_eq!(mode.block_shown(&summary), Some(shown), "{}", mode.id);
        assert_eq!(mode.block_shown(&Block::Narration { text: "n".into() }), Some(shown), "{}", mode.id);
        assert_eq!(mode.block_shown(&real_thinking()), None, "{}", mode.id);
    }
}

#[test]
fn line_counts_and_clamp_labels() {
    assert_eq!((line_count(""), line_count("a"), line_count("a\nb\n")), (1, 1, 3));
    assert_eq!(clamp_label(40, 12, false), "show all 40 lines");
    assert_eq!(clamp_label(12, 12, false), "show all");
    assert_eq!(clamp_label(40, 12, true), "show less");
}

fn block() -> impl Strategy<Value = Block> {
    prop_oneof![
        Just(text("t")),
        Just(real_thinking()),
        Just(Block::thinking("th")),
        Just(Block::Narration { text: "n".into() }),
        Just(call("Bash", Some("ok"))),
        Just(call("AskUserQuestion", Some("\"q\"=\"a\""))),
        Just(call("AskUserQuestion", None)),
    ]
}

fn any_turn() -> impl Strategy<Value = Turn> {
    let kind = prop_oneof![
        Just(TurnKind::User { text: "u".into(), images: Vec::new() }),
        prop::collection::vec(block(), 0..4).prop_map(|blocks| TurnKind::Assistant {
            model: None,
            effort: None,
            fast: None,
            context_tokens: None,
            block_times: Vec::new(),
            blocks
        }),
        Just(TurnKind::System { text: "s".into() }),
        Just(TurnKind::TaskNotification { text: "t".into(), status: Some("completed".into()), summary: Some("s".into()) }),
        Just(TurnKind::Interrupted),
        Just(TurnKind::Compaction { messages_before: 3, summary: None }),
        Just(TurnKind::Command { command: "/x".into(), output: None }),
    ];
    (kind, 0u32..1000).prop_map(|(kind, n)| turn(&[&format!("m{n}")], kind))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn next_cycles_through_every_mode(start in 0usize..5, steps in 1usize..12) {
        let mut id = MODES[start].id;
        let mut seen = BTreeSet::new();
        for step in 1..=steps.max(5) {
            id = next(id).id;
            seen.insert(id);
            prop_assert_eq!(id, MODES[(start + step) % MODES.len()].id);
        }
        prop_assert_eq!(seen.len(), MODES.len());
        prop_assert_eq!(by_id(id).id, id);
    }

    #[test]
    fn apply_keeps_interrupts_and_is_idempotent(turns in prop::collection::vec(any_turn(), 0..16), at in 0usize..5) {
        let mode = &MODES[at];
        let once: Vec<Turn> = mode.apply(&turns).into_iter().cloned().collect();
        let interrupts = |ts: &[Turn]| ts.iter().filter(|t| t.kind == TurnKind::Interrupted).count();
        prop_assert_eq!(interrupts(&once), interrupts(&turns));
        let twice: Vec<Turn> = mode.apply(&once).into_iter().cloned().collect();
        prop_assert_eq!(&twice, &once);
        let kept = mode.kept(&turns);
        prop_assert_eq!(&kept, &(0..turns.len()).filter(|&i| mode.keep_turn(&turns[i])).collect::<Vec<_>>(), "kept is keep_turn, in order");
        if !mode.hides_kinds() {
            prop_assert_eq!(once.len(), turns.len());
        }
    }
}
