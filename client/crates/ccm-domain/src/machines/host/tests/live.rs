use std::sync::Arc;

use super::script::{Line, render};
use crate::backend::chat::{BlockKind, ChatEvent, ChatSnapshot, HeldPrompt, HostExit, ImageAttachment, PromptId, PromptStage};
use crate::machines::host::{LiveTurn, ViewItem};

fn pid(raw: &str) -> PromptId {
    PromptId(raw.to_string())
}

/// Prompt `raw` (its text the same), with no images, as a snapshot lists it.
fn held(raw: &str, stage: PromptStage) -> HeldPrompt {
    HeldPrompt { prompt: pid(raw), text: raw.into(), images: Vec::new(), stage }
}

fn stage(prompt: &str, stage: PromptStage) -> ChatEvent {
    ChatEvent::Prompt { prompt: pid(prompt), stage }
}

fn block(live: &mut LiveTurn, message_id: &str, index: u32, text: &str, uuid: Option<&str>) {
    let m = message_id.to_string();
    live.apply(&ChatEvent::BlockStart { message_id: m.clone(), index, block: BlockKind::Text, tool_name: None, tool_id: None });
    live.apply(&ChatEvent::Delta { message_id: m.clone(), index, text: text.to_string() });
    live.apply(&ChatEvent::BlockStop { message_id: m.clone(), index });
    if let Some(uuid) = uuid {
        live.apply(&ChatEvent::Settled { message_id: m, index, uuid: uuid.to_string() });
    }
}

fn line(uuid: &str, message_id: &str, text: &str) -> Line {
    Line::Block { uuid: uuid.into(), message_id: message_id.into(), kind: BlockKind::Text, text: text.into() }
}

/// The view's live part as `(kind, ids)`: `R` a reply with its blocks' texts, `P` a prompt item with its prompts, `O` an output.
fn live_part(live: &LiveTurn, lines: &[Line]) -> Vec<(char, Vec<String>)> {
    let turns = render(lines);
    let view = live.view(&turns);
    view[turns.len()..]
        .iter()
        .map(|item| match item {
            ViewItem::Reply { blocks, .. } => ('R', blocks.iter().map(|b| b.text.clone()).collect()),
            ViewItem::Prompt(p) => ('P', p.prompts.iter().map(|q| q.prompt.0.clone()).collect()),
            ViewItem::Output(o) => ('O', vec![o.text.clone()]),
            ViewItem::Turn(t) => panic!("a settled turn after the live part began: {t:?}"),
        })
        .collect()
}

fn strs(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn prompts_taken_together_merge_and_a_mid_turn_prompt_stands_alone() {
    let mut live = LiveTurn::new();
    for p in ["a", "b", "c"] {
        live.sent(pid(p), p.into(), Vec::new(), true);
    }
    live.apply(&stage("a", PromptStage::Started));
    live.apply(&stage("b", PromptStage::Started));
    live.apply(&ChatEvent::StreamStart {
        message_id: "m1".into(),
        model: None,
        effort: None,
        prompts: vec![pid("a"), pid("b")],
        settles_each: false,
    });
    block(&mut live, "m1", 0, "one", Some("u1"));
    live.apply(&stage("c", PromptStage::Started));
    let parts = live_part(&live, &[]);
    assert_eq!(parts, vec![('P', strs(&["a", "b"])), ('R', strs(&["one"])), ('P', strs(&["c"]))]);
    let ViewItem::Prompt(item) = &live.view(&[])[0] else { panic!("a prompt first") };
    assert_eq!((item.uuid(), item.merged().collect::<Vec<_>>(), item.text()), (Some("b"), vec!["a"], "a\nb".to_string()));
}

#[test]
fn a_block_the_file_holds_before_it_settles_draws_once() {
    let mut live = LiveTurn::new();
    live.apply(&ChatEvent::StreamStart { message_id: "m1".into(), model: None, effort: None, prompts: Vec::new(), settles_each: false });
    block(&mut live, "m1", 0, "first", None);
    block(&mut live, "m1", 1, "sec", None);
    assert_eq!(live_part(&live, &[line("u1", "m1", "first")]), vec![('R', strs(&["sec"]))], "the file's first line is block 0");
    let turns = render(&[line("u1", "m1", "first")]);
    assert!(matches!(live.view(&turns)[1], ViewItem::Reply { continues: true, .. }), "it extends the settled reply");
    let file = [line("u1", "m1", "first"), line("u2", "m1", "second")];
    assert!(live_part(&live, &file).is_empty());
}

#[test]
fn a_block_of_a_message_that_settles_each_stays_live_until_its_own_line_is_shown() {
    let mut live = LiveTurn::new();
    live.apply(&ChatEvent::StreamStart { message_id: "m1".into(), model: None, effort: None, prompts: Vec::new(), settles_each: true });
    live.apply(&ChatEvent::BlockStart { message_id: "m1".into(), index: 0, block: BlockKind::ToolUse, tool_name: None, tool_id: None });
    block(&mut live, "m1", 1, "finished first", Some("u2"));
    let file = [line("u2", "m1", "finished first")];
    assert_eq!(live_part(&live, &file), vec![('R', strs(&[""]))], "the running block started first stays live");
    let before = format!("{:?}", live.view(&render(&file)));
    assert!(live.hand_over(&render(&file)), "the shown block retires");
    assert_eq!(format!("{:?}", live.view(&render(&file))), before);
    live.apply(&ChatEvent::Settled { message_id: "m1".into(), index: 0, uuid: "u1".into() });
    let file = [line("u2", "m1", "finished first"), line("u1", "m1", "")];
    assert!(live_part(&live, &file).is_empty(), "its own line retires it");
}

#[test]
fn a_later_shown_line_retires_everything_before_it_and_hand_over_keeps_the_view() {
    let mut live = LiveTurn::new();
    live.sent(pid("a"), "a".into(), Vec::new(), false);
    live.sent(pid("b"), "b".into(), Vec::new(), true);
    live.apply(&ChatEvent::StreamStart { message_id: "m1".into(), model: None, effort: None, prompts: Vec::new(), settles_each: false });
    block(&mut live, "m1", 0, "skipped by the file", Some("u-skip"));
    block(&mut live, "m2", 0, "shown", Some("u2"));
    block(&mut live, "m3", 0, "still live", Some("u3"));
    let file = [line("u2", "m2", "shown"), Line::Queued { uuid: "q".into(), source: "b".into(), text: "b".into() }];
    assert_eq!(live_part(&live, &file), vec![('R', strs(&["still live"]))]);
    let before = format!("{:?}", live.view(&render(&file)));
    assert!(live.hand_over(&render(&file)) && !live.hand_over(&render(&file)), "drops once");
    assert_eq!(format!("{:?}", live.view(&render(&file))), before);
    assert_eq!(live.blocks().len(), 1);
    assert!(live.prompts().is_empty(), "the prompt before a shown line was written too, and the file took the queued one");
}

#[test]
fn a_put_back_prompt_leaves_the_turn_and_a_stop_drops_unsettled_blocks() {
    let mut live = LiveTurn::new();
    live.sent(pid("a"), "a".into(), Vec::new(), true);
    live.apply(&stage("a", PromptStage::Started));
    live.apply(&ChatEvent::StreamStart { message_id: "m1".into(), model: None, effort: None, prompts: Vec::new(), settles_each: false });
    block(&mut live, "m1", 0, "kept", Some("u1"));
    block(&mut live, "m1", 1, "cut", None);
    live.apply(&stage("a", PromptStage::Queued));
    assert!(!live.prompts()[0].is_taken(), "a put-back prompt is a queue row again");
    live.apply(&ChatEvent::TurnEnded { ok: false, interrupted: true, local: false, text: None });
    assert_eq!(live_part(&live, &[]), vec![('R', strs(&["kept"]))]);
    assert!(!live.is_streaming());
}

#[test]
fn an_exit_keeps_what_reached_the_file_and_drops_what_never_ran() {
    let mut live = LiveTurn::new();
    live.sent(pid("a"), "a".into(), Vec::new(), false);
    live.apply(&stage("a", PromptStage::Started));
    live.sent(pid("b"), "b".into(), Vec::new(), true);
    live.apply(&ChatEvent::StreamStart { message_id: "m1".into(), model: None, effort: None, prompts: Vec::new(), settles_each: false });
    block(&mut live, "m1", 0, "done", Some("u1"));
    live.sent(pid("z"), "z".into(), Vec::new(), false);
    block(&mut live, "m1", 1, "open", None);
    let exit = HostExit { code: Some(1), stderr_tail: Vec::new(), closed: false, at_start: false, during_turn: true, spawn_failed: false };
    live.apply(&ChatEvent::Exit { exit });
    assert_eq!(live_part(&live, &[]), vec![('P', strs(&["a"])), ('R', strs(&["done"]))]);
    assert_eq!(live.prompts().len(), 1, "prompts the CLI never took (queued or unread) go back to the composer");
}

#[test]
fn a_snapshot_rebuilds_the_turn_in_stream_order() {
    let snapshot = ChatSnapshot {
        prompts: vec![held("a", PromptStage::Started), held("c", PromptStage::Started)],
        stream: vec![
            ChatEvent::StreamStart {
                message_id: "m1".into(),
                model: Some("opus".into()),
                effort: Some("high".into()),
                prompts: vec![pid("a")],
                settles_each: false,
            },
            ChatEvent::BlockStart { message_id: "m1".into(), index: 0, block: BlockKind::Text, tool_name: None, tool_id: None },
            ChatEvent::Delta { message_id: "m1".into(), index: 0, text: "hi".into() },
            stage("c", PromptStage::Started),
        ],
        ..ChatSnapshot::default()
    };
    let live = LiveTurn::from_snapshot(&snapshot);
    assert_eq!(live_part(&live, &[]), vec![('P', strs(&["a"])), ('R', strs(&["hi"])), ('P', strs(&["c"]))]);
    assert_eq!((live.blocks()[0].model.as_deref(), live.blocks()[0].effort.as_deref()), (Some("opus"), Some("high")));
    assert!(live.prompts()[1].mid_turn);
}

/// A snapshot answers what the host knew when it took it: a prompt sent after that is not in it, and the host's later
/// events about it would find nothing to fold if the snapshot dropped it.
#[test]
fn a_snapshot_keeps_the_prompts_sent_since_it_was_taken_and_drops_the_ones_the_host_spoke_of() {
    let mut live = LiveTurn::new();
    live.sent(pid("a"), "a".into(), Vec::new(), false);
    live.sent(pid("b"), "b".into(), Vec::new(), true);
    live.sent(pid("gone"), "gone".into(), Vec::new(), true);
    live.apply(&stage("gone", PromptStage::Queued));
    live.restore(&ChatSnapshot { prompts: vec![held("a", PromptStage::Started)], ..ChatSnapshot::default() });
    let kept: Vec<(&str, bool)> = live.prompts().iter().map(|p| (p.text.as_str(), p.is_taken())).collect();
    assert_eq!(kept, vec![("a", true), ("b", false)], "LiveTurn::restore must keep prompts the host has not spoken of");
    live.apply(&stage("b", PromptStage::Queued));
    assert_eq!(live.prompts()[1].stage, PromptStage::Queued, "the host's word on a kept prompt folds into it");
}

/// A window's fold is cloned for every event it folds: a prompt's images go with it shared, as they do when a snapshot
/// keeps a prompt the host had not spoken of.
#[test]
fn a_cloned_or_restored_fold_shares_its_prompts_images() {
    let mut live = LiveTurn::new();
    live.sent(pid("a"), "a".into(), vec![ImageAttachment { media_type: "image/png".into(), base64: "A".repeat(64) }], true);
    let sent = Arc::clone(&live.prompts()[0].images);
    let copy = live.clone();
    assert!(Arc::ptr_eq(&copy.prompts()[0].images, &sent), "a clone of the fold shares the images, never copies them");
    live.restore(&ChatSnapshot::default());
    assert!(Arc::ptr_eq(&live.prompts()[0].images, &sent), "LiveTurn::restore must keep an unheard prompt's images shared");
}

/// A prompt sent with images draws them from the send, through a snapshot that lists it and one taken before it, and
/// as one item with the prompt the CLI took with it.
#[test]
fn a_sent_prompts_images_ride_the_send_and_every_snapshot() {
    let shot = |n: &str| ImageAttachment { media_type: "image/png".into(), base64: n.into() };
    let mut live = LiveTurn::new();
    live.sent(pid("a"), "a".into(), vec![shot("A")], false);
    live.sent(pid("b"), "b".into(), vec![shot("B")], false);
    let images = |live: &LiveTurn| -> Vec<Vec<String>> {
        let items = live.view(&[]);
        let prompts = items.iter().filter_map(|i| if let ViewItem::Prompt(p) = i { Some(p) } else { None });
        prompts.map(|p| p.images().map(|i| i.base64.clone()).collect()).collect()
    };
    assert_eq!(images(&live), [strs(&["A", "B"])], "LiveTurn::sent must keep the images the prompts went out with");
    live.restore(&ChatSnapshot::default());
    assert_eq!(images(&live), [strs(&["A", "B"])], "a snapshot taken before the sends keeps their images");
    let listed = |raw: &str, image| HeldPrompt { images: vec![shot(image)], ..held(raw, PromptStage::Started) };
    live.restore(&ChatSnapshot { prompts: vec![listed("a", "A"), listed("b", "B")], ..ChatSnapshot::default() });
    assert_eq!(images(&live), [strs(&["A", "B"])], "LiveTurn::from_snapshot must keep the images the host holds");
}

/// Between an idle send and the CLI's word that its turn runs, the next turn is already on its way: a prompt sent then
/// waits behind it, and Claude's `queued` for it makes it a queue row even when it went out as the turn's start.
#[test]
fn a_prompt_sent_before_the_cli_says_it_runs_waits_behind_the_turn_on_its_way() {
    let mut live = LiveTurn::new();
    live.sent(pid("a"), "a".into(), Vec::new(), false);
    assert!(live.turn_pending(), "an idle send starts a turn the CLI answers next");
    live.sent(pid("b"), "b".into(), Vec::new(), false);
    live.apply(&stage("a", PromptStage::Queued));
    live.apply(&stage("b", PromptStage::Queued));
    let taken: Vec<(&str, bool)> = live.prompts().iter().map(|p| (p.text.as_str(), p.is_taken())).collect();
    assert_eq!(taken, vec![("a", true), ("b", false)], "LiveTurn::prompt_stage must un-take a prompt Claude queued behind an earlier one");
    live.apply(&stage("a", PromptStage::Started));
    live.apply(&ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None });
    assert!(!live.turn_pending(), "the turn ended, and b waits untaken");
}

#[test]
fn a_messages_blocks_carry_the_effort_its_start_names() {
    let mut live = LiveTurn::new();
    let start = |id: &str, effort: Option<&str>| ChatEvent::StreamStart {
        message_id: id.into(),
        model: Some("opus".into()),
        effort: effort.map(Into::into),
        prompts: Vec::new(),
        settles_each: false,
    };
    let block =
        |id: &str| ChatEvent::BlockStart { message_id: id.into(), index: 0, block: BlockKind::Text, tool_name: None, tool_id: None };
    live.apply(&start("m1", Some("high")));
    live.apply(&block("m1"));
    assert_eq!(live.blocks()[0].effort.as_deref(), Some("high"));
    live.apply(&ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None });
    live.apply(&start("m2", None));
    live.apply(&block("m2"));
    assert_eq!(live.blocks().last().map(|b| b.effort.clone()), Some(None), "a message with no effort names none");
}

#[test]
fn a_steered_prompt_is_its_own_line_even_before_the_reply_streams() {
    let mut live = LiveTurn::new();
    live.sent(pid("a"), "a".into(), Vec::new(), false);
    live.sent(pid("b"), "b".into(), Vec::new(), true);
    live.apply(&stage("b", PromptStage::Steered));
    assert_eq!(live_part(&live, &[]), vec![('P', strs(&["a"])), ('P', strs(&["b"]))]);
}

/// An Agy steer agy holds is a queue row while the reply it steered streams on, and joins the turn where agy takes it
/// in: below every block streamed before, above its own reply.
#[test]
fn an_agy_steer_waits_as_a_queue_row_and_draws_where_it_is_taken_in() {
    let mut live = LiveTurn::new();
    live.sent(pid("a"), "a".into(), Vec::new(), false);
    live.apply(&stage("a", PromptStage::Started));
    live.apply(&ChatEvent::StreamStart { message_id: "m".into(), model: None, effort: None, prompts: vec![pid("a")], settles_each: false });
    live.apply(&ChatEvent::BlockStart { message_id: "m".into(), index: 0, block: BlockKind::Text, tool_name: None, tool_id: None });
    live.apply(&ChatEvent::Delta { message_id: "m".into(), index: 0, text: "1 2".into() });
    live.sent(pid("b"), "b".into(), Vec::new(), true);
    live.apply(&stage("b", PromptStage::Queued));
    live.apply(&ChatEvent::Delta { message_id: "m".into(), index: 0, text: " 3".into() });
    live.apply(&ChatEvent::BlockStop { message_id: "m".into(), index: 0 });
    assert!(!live.prompts()[1].is_taken(), "a queue row, not the transcript's");
    assert_eq!(live_part(&live, &[]), vec![('P', strs(&["a"])), ('R', strs(&["1 2 3"]))]);
    live.apply(&stage("b", PromptStage::Steered));
    live.apply(&stage("b", PromptStage::Queued));
    assert!(live.prompts()[1].is_taken() && live.prompts()[1].stage == PromptStage::Steered, "a late `Queued` never puts a steer back");
    block(&mut live, "m", 1, "steered", None);
    assert_eq!(live_part(&live, &[]), vec![('P', strs(&["a"])), ('R', strs(&["1 2 3"])), ('P', strs(&["b"])), ('R', strs(&["steered"]))]);
}

#[test]
fn a_reply_after_a_live_prompt_starts_a_turn_rather_than_continuing_the_settled_one() {
    let mut live = LiveTurn::new();
    live.sent(pid("a"), "a".into(), Vec::new(), false);
    block(&mut live, "m2", 0, "answer", None);
    let turns = render(&[line("u1", "m1", "earlier")]);
    let view = live.view(&turns);
    assert!(matches!(view[2], ViewItem::Reply { continues: false, .. }), "{view:?}");
}

#[test]
fn a_turn_with_no_message_ids_retires_blocks_by_any_of_its_uuids() {
    let mut live = LiveTurn::new();
    for (i, uuid) in ["s1", "s2", "s3"].into_iter().enumerate() {
        block(&mut live, &format!("step{i}"), 0, uuid, Some(uuid));
    }
    let mut turns = render(&[line("s1", "x", "s1"), line("s2", "x", "s2")]);
    turns[0].message_ids.clear();
    let view = live.view(&turns);
    let ViewItem::Reply { blocks, .. } = &view[1] else { panic!("a live reply: {view:?}") };
    assert_eq!(blocks.iter().map(|b| b.text.as_str()).collect::<Vec<_>>(), vec!["s3"], "Agy's steps name no API message");
}

#[test]
fn a_queued_prompt_the_file_merged_before_its_start_arrived_leaves_the_queue() {
    let mut live = LiveTurn::new();
    live.sent(pid("a"), "a".into(), Vec::new(), true);
    live.sent(pid("b"), "b".into(), Vec::new(), true);
    let file = [Line::Prompt { uuid: "b".into(), merged: vec!["a".into()], text: "a\nb".into() }];
    assert!(live.hand_over(&render(&file)));
    assert!(live.prompts().is_empty(), "both prompts are in the file's merged line");
}

#[test]
fn a_repeated_start_or_a_late_delta_never_changes_a_stopped_block() {
    let mut live = LiveTurn::new();
    block(&mut live, "m1", 0, "x", Some("u1"));
    live.apply(&ChatEvent::BlockStart { message_id: "m1".into(), index: 0, block: BlockKind::Thinking, tool_name: None, tool_id: None });
    live.apply(&ChatEvent::Delta { message_id: "m1".into(), index: 0, text: "late".into() });
    let b = &live.blocks()[0];
    assert_eq!((live.blocks().len(), b.kind, b.text.as_str(), b.uuid.as_deref()), (1, BlockKind::Text, "x", Some("u1")));
}

#[test]
fn an_agy_prompt_retires_once_its_settled_step_shows() {
    let mut live = LiveTurn::new();
    live.sent(pid("a"), "a".into(), Vec::new(), false);
    live.apply(&stage("a", PromptStage::Started));
    live.apply(&ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None });
    let step = [Line::Prompt { uuid: "step-0".into(), merged: Vec::new(), text: "a".into() }];
    assert_eq!(live_part(&live, &step), vec![('P', strs(&["a"]))], "unaliased, the step and the prompt both draw");
    live.apply(&ChatEvent::PromptSettled { prompt: pid("a"), uuid: "step-0".into() });
    assert!(live_part(&live, &step).is_empty(), "the shown step is the prompt");
    assert_eq!(live_part(&live, &[]), vec![('P', strs(&["a"]))], "until the file shows it, it draws live");
    assert!(live.hand_over(&render(&step)) && live.prompts().is_empty());
}

#[test]
fn an_agy_follow_up_named_mid_turn_draws_once_while_only_its_step_shows() {
    let mut live = LiveTurn::new();
    live.sent(pid("b"), "go ahead".into(), Vec::new(), false);
    live.apply(&stage("b", PromptStage::Started));
    live.apply(&ChatEvent::StreamStart {
        message_id: "m1".into(),
        model: None,
        effort: None,
        prompts: vec![pid("b")],
        settles_each: false,
    });
    let m1 = "m1".to_string();
    live.apply(&ChatEvent::BlockStart { message_id: m1.clone(), index: 0, block: BlockKind::Text, tool_name: None, tool_id: None });
    live.apply(&ChatEvent::Delta { message_id: m1, index: 0, text: "on it".into() });
    let prompt = |uuid: &str| Line::Prompt { uuid: uuid.into(), merged: Vec::new(), text: "go ahead".into() };
    // An earlier turn with the same text: only the step's own uuid may retire the prompt.
    let file = [prompt("step-1"), line("step-2", "m0", "done"), prompt("step-3")];
    assert_eq!(live_part(&live, &file), vec![('P', strs(&["b"])), ('R', strs(&["on it"]))], "unnamed, both draw");
    live.apply(&ChatEvent::PromptSettled { prompt: pid("b"), uuid: "step-3".into() });
    assert_eq!(live_part(&live, &file), vec![('R', strs(&["on it"]))], "named, the step is the prompt");
    assert!(live.hand_over(&render(&file)) && live.prompts().is_empty());
    assert_eq!(live_part(&live, &file), vec![('R', strs(&["on it"]))], "the streaming block stays live");
}

#[test]
fn a_command_output_draws_after_its_prompt_until_the_file_holds_its_line() {
    let mut live = LiveTurn::new();
    live.sent(pid("c"), "/context".into(), Vec::new(), false);
    let output = |uuid: Option<&str>, text: &str| ChatEvent::CommandOutput { uuid: uuid.map(str::to_string), text: text.into() };
    live.apply(&output(Some("o1"), "tokens: 3k"));
    live.apply(&output(Some("o1"), "tokens: 3k"));
    live.apply(&output(None, "no line"));
    assert_eq!(live_part(&live, &[]), vec![('P', strs(&["c"])), ('O', strs(&["tokens: 3k"])), ('O', strs(&["no line"]))]);
    live.apply(&ChatEvent::TurnEnded { ok: true, interrupted: false, local: true, text: None });
    assert_eq!(live_part(&live, &[]), vec![('P', strs(&["c"])), ('O', strs(&["tokens: 3k"]))], "a line-less output leaves at the end");
    let file = [Line::Prompt { uuid: "c".into(), merged: Vec::new(), text: "/context".into() }, line("o1", "x", "tokens: 3k")];
    assert!(live_part(&live, &file).is_empty());
    assert!(live.hand_over(&render(&file)) && live.outputs().is_empty());
}

#[test]
fn an_agy_detached_stretch_ends_like_a_turn_keeping_only_its_settled_blocks() {
    let mut live = LiveTurn::new();
    live.apply(&ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None });
    live.apply(&ChatEvent::Detached { active: true });
    live.apply(&ChatEvent::StreamStart { message_id: "agy-2".into(), model: None, effort: None, prompts: Vec::new(), settles_each: false });
    block(&mut live, "agy-2", 0, "build finished", Some("step-3"));
    block(&mut live, "agy-2", 1, "never written", None);
    assert!(live.is_streaming());
    live.apply(&ChatEvent::Detached { active: false });
    assert!(!live.is_streaming(), "the next prompt is not taken mid-stream");
    assert_eq!(live_part(&live, &[]), vec![('R', strs(&["build finished"]))], "the unsettled block never reaches the file");
    assert!(live_part(&live, &[line("step-3", "x", "build finished")]).is_empty(), "nothing draws twice");
}

#[test]
fn a_session_no_window_draws_lets_go_of_ended_turns_but_never_of_the_running_one() {
    let mut live = LiveTurn::new();
    live.sent(pid("p1"), "first".into(), Vec::new(), false);
    live.apply(&stage("p1", PromptStage::Started));
    live.apply(&ChatEvent::StreamStart {
        message_id: "m1".into(),
        model: None,
        effort: None,
        prompts: vec![pid("p1")],
        settles_each: false,
    });
    block(&mut live, "m1", 0, "a reply", Some("u1"));
    assert!(!live.has_ended(), "the turn still streams");
    live.retire_ended();
    assert_eq!((live.blocks().len(), live.prompts().len()), (1, 1), "nothing of a streaming turn goes");
    live.apply(&ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None });
    live.sent(pid("p2"), "queued".into(), Vec::new(), true);
    assert!(live.has_ended());
    live.retire_ended();
    assert!(live.blocks().is_empty() && !live.has_ended());
    assert_eq!(live.prompts().iter().map(|p| p.prompt.0.as_str()).collect::<Vec<_>>(), ["p2"], "a waiting prompt stays");
}

/// A sent prompt opens a turn the file does not hold yet, so the file's last reply is the turn's before; once the file
/// holds it, that turn's replies are its own. A steer into the running reply leaves that reply the running turn's.
#[test]
fn an_opening_prompt_stays_unheld_until_the_file_holds_it_and_a_steer_never_is() {
    let mut live = LiveTurn::new();
    let earlier = [line("u0", "m0", "the turn before")];
    assert!(!live.opening_unheld(&render(&earlier)), "nothing sent");
    live.sent(pid("a"), "a".into(), Vec::new(), true);
    assert!(!live.opening_unheld(&render(&earlier)), "a queue row opens nothing yet");
    live.apply(&stage("a", PromptStage::Started));
    assert!(live.opening_unheld(&render(&earlier)));
    let held = [line("u0", "m0", "the turn before"), Line::Prompt { uuid: "a".into(), merged: Vec::new(), text: "a".into() }];
    assert!(!live.opening_unheld(&render(&held)), "the file holds it");

    live.apply(&ChatEvent::StreamStart {
        message_id: "m1".into(),
        model: None,
        effort: None,
        prompts: vec![pid("a")],
        settles_each: false,
    });
    block(&mut live, "m1", 0, "growing", Some("u1"));
    live.sent(pid("b"), "b".into(), Vec::new(), true);
    live.apply(&stage("b", PromptStage::Steered));
    let mut growing = held.to_vec();
    growing.push(line("u1", "m1", "growing"));
    assert!(!live.opening_unheld(&render(&growing)), "a steer into the running reply");
}
