//! The live tail's rows over the settled ones: what draws, and the reader's folds on live blocks keyed where the file
//! will hold them, so a part opened while it streams stays open through a rename and once the file takes it over.

use ccm_domain::appearance;
use ccm_domain::backend::chat::{BlockKind, ChatEvent};
use ccm_domain::backend::transcript::{Block, TranscriptDelta, Turn};
use ccm_domain::machines::host::LiveTurn;

use super::super::live::{LiveRow, drawn};
use super::super::rows::Slot;
use super::super::{FoldKey, Part, RowKind, TranscriptView};
use super::{bash_call, opened, rebuild, reply, text, user};

const BASH: &str = r#"{"command":"cargo test"}"#;

/// `events` folded into a fresh live turn streaming message `m1`.
fn streamed(events: &[ChatEvent]) -> LiveTurn {
    let mut live = LiveTurn::new();
    live.apply(&ChatEvent::StreamStart { message_id: "m1".into(), model: None, effort: None, prompts: Vec::new(), settles_each: false });
    for e in events {
        live.apply(e);
    }
    live
}

fn start(index: u32, block: BlockKind) -> ChatEvent {
    let (tool_name, tool_id) = match block {
        BlockKind::ToolUse => (Some("Bash".into()), Some("toolu_1".into())),
        _ => (None, None),
    };
    ChatEvent::BlockStart { message_id: "m1".into(), index, block, tool_name, tool_id }
}

fn delta(index: u32, text: &str) -> ChatEvent {
    ChatEvent::Delta { message_id: "m1".into(), index, text: text.into() }
}

fn stop(index: u32) -> ChatEvent {
    ChatEvent::BlockStop { message_id: "m1".into(), index }
}

fn settled(index: u32, uuid: &str) -> ChatEvent {
    ChatEvent::Settled { message_id: "m1".into(), index, uuid: uuid.into() }
}

/// Reply `a1` as the file holds message `m1`'s lines so far: one block per line.
fn held(blocks: Vec<Block>) -> Turn {
    let lines = blocks.len();
    Turn { message_ids: vec!["m1".into(); lines], ..reply("a1", blocks) }
}

/// The file now holds `turns` from turn `from` on; the rows and the tail again.
fn written(tv: &mut TranscriptView, from: u32, turns: Vec<Turn>, live: &LiveTurn, mode: &str) {
    assert!(tv.delta(1, TranscriptDelta { from, turns, ..TranscriptDelta::default() }));
    rebuild(tv, mode, &[]);
    tv.live(Some(live), false, appearance::by_id(mode));
}

fn live_reply(tv: &TranscriptView) -> Option<(&str, &str, &[Slot])> {
    tv.live_rows().iter().find_map(|r| match &r.kind {
        RowKind::Live(LiveRow::Reply { open, .. }) => Some((r.key.as_str(), r.id.as_str(), open.as_slice())),
        _ => None,
    })
}

fn settled_open(tv: &TranscriptView, at: usize) -> Vec<Slot> {
    match tv.rows().get(at).map(|r| &r.kind) {
        Some(RowKind::Turn(tr)) => tr.open.clone(),
        _ => panic!("no turn row {at}"),
    }
}

fn bash() -> Block {
    let Block::ToolCall { id, name, result, .. } = bash_call("toolu_1") else { unreachable!() };
    Block::ToolCall { id, name, input_json: BASH.into(), summary: "cargo test".into(), result, context_tokens: None }
}

#[test]
fn expanded_bash_streams_its_input_and_only_heads_by_the_completed_command() {
    use serde_json::json;

    let mut tv = opened(vec![user("u1", "go")]);
    let mut live = LiveTurn::new();
    let mut translator = ccm_core::claude::Translator::new(&super::sid(1), None);
    let stream = |event| json!({"type": "stream_event", "event": event});
    let part = |text: &str| {
        stream(json!({"type": "content_block_delta", "index": 0,
        "delta": {"type": "input_json_delta", "partial_json": text}}))
    };
    let mut feed = |line: serde_json::Value| {
        for event in translator.feed(&line.to_string(), 0).events {
            live.apply(&event);
            tv.live(Some(&live), false, appearance::by_id("truncated"));
        }
        tv.live_rows().iter().find_map(|row| match &row.kind {
            RowKind::Live(LiveRow::Reply { open, cards, .. }) if open.contains(&(Some(0), Part::Input)) => {
                let card = &cards[0].1;
                Some((card.input.drawn().source().to_owned(), card.summary.clone()))
            }
            _ => None,
        })
    };
    feed(stream(json!({"type": "message_start", "message": {"id": "m1"}})));
    let mut call = json!({"type": "tool_use", "id": "toolu_1", "name": "Bash", "input": {}});
    feed(stream(json!({"type": "content_block_start", "index": 0, "content_block": call})));
    let first = r#"{"command":"cd /work"#;
    assert_eq!(feed(part(first)), Some((first.into(), String::new())), "keep partial JSON visible in the expanded input");
    assert_eq!(feed(part(r#" && wc -l notes.txt"}"#)), Some(("cd /work && wc -l notes.txt".into(), String::new())));
    call["input"] = json!({"command": "wc -l notes.txt"});
    feed(json!({"type": "assistant", "uuid": "a1", "message": {"id": "m1", "content": [call]}}));
    let done = feed(stream(json!({"type": "content_block_stop", "index": 0})));
    assert_eq!(done, Some(("wc -l notes.txt".into(), "wc -l notes.txt".into())));
}

#[test]
fn a_live_call_opens_where_the_file_will_hold_it_and_stays_open_once_it_does() {
    let mut tv = opened(vec![user("u1", "go"), held(vec![text("Running.")])]);
    let live = streamed(&[
        start(0, BlockKind::Text),
        delta(0, "Running."),
        stop(0),
        settled(0, "a1"),
        start(1, BlockKind::ToolUse),
        delta(1, BASH),
    ]);
    tv.live(Some(&live), false, appearance::by_id("default"));
    let Some(ext) = tv.extension("turn:a1").cloned() else { panic!("the call continues a1: {:?}", tv.live_rows()) };
    assert_eq!((ext.id.as_str(), ext.base, ext.open.as_slice()), ("a1", 1, &[][..]), "block 1 of a1, closed by default");

    tv.folds.set(FoldKey::new("a1", Some(1), Part::Input), true);
    tv.folds.set(FoldKey::new("a1", Some(1), Part::Output), true);
    tv.live(Some(&live), false, appearance::by_id("default"));
    let Some(open) = tv.extension("turn:a1").cloned() else { panic!("still live") };
    assert_eq!(open.open, [(Some(1), Part::Input), (Some(1), Part::Output)]);
    assert_ne!(open.rev, ext.rev, "the press rebuilds what draws it");

    written(&mut tv, 1, vec![held(vec![text("Running."), bash()])], &live, "default");
    assert!(tv.extension("turn:a1").is_none() && tv.live_rows().is_empty(), "the file holds it all");
    assert_eq!(settled_open(&tv, 1), [(Some(1), Part::Input), (Some(1), Part::Output)], "the settled card stays open");
}

#[test]
fn a_fresh_replys_folds_follow_it_to_its_uuid_and_into_the_file() {
    let mut tv = opened(vec![user("u1", "go")]);
    let mut live = streamed(&[start(0, BlockKind::Thinking), delta(0, "Plan it."), stop(0), start(1, BlockKind::ToolUse), delta(1, BASH)]);
    tv.live(Some(&live), false, appearance::by_id("default"));
    assert_eq!(live_reply(&tv), Some(("live:m1", "live:m1", &[][..])), "keyed by its message until a block settles");
    tv.folds.set(FoldKey::new("live:m1", Some(0), Part::Thinking), true);
    tv.folds.set(FoldKey::new("live:m1", Some(1), Part::Input), true);
    tv.live(Some(&live), false, appearance::by_id("default"));
    let both = [(Some(0), Part::Thinking), (Some(1), Part::Input)];
    assert_eq!(live_reply(&tv).map(|r| r.2), Some(&both[..]));

    live.apply(&settled(0, "a1"));
    tv.live(Some(&live), false, appearance::by_id("default"));
    assert_eq!(live_reply(&tv), Some(("turn:a1", "a1", &both[..])), "its folds go with it to its uuid");

    written(&mut tv, 1, vec![held(vec![Block::thinking("Plan it.")])], &live, "default");
    assert_eq!(settled_open(&tv, 1), [(Some(0), Part::Thinking)], "the settled ∴ line stays open");
    let Some(ext) = tv.extension("turn:a1") else { panic!("the call continues a1") };
    assert_eq!((ext.base, ext.open.as_slice()), (1, &[(Some(1), Part::Input)][..]));

    written(&mut tv, 1, vec![held(vec![Block::thinking("Plan it."), bash()])], &live, "default");
    assert_eq!(settled_open(&tv, 1), both, "and so does the settled card");
}

#[test]
fn a_reply_the_file_holds_before_its_uuid_is_named_carries_its_folds_to_the_settled_row() {
    let mut tv = opened(vec![user("u1", "go")]);
    let live = streamed(&[start(0, BlockKind::Thinking), delta(0, "Plan it."), stop(0)]);
    tv.live(Some(&live), false, appearance::by_id("default"));
    tv.folds.set(FoldKey::new("live:m1", Some(0), Part::Thinking), true);
    written(&mut tv, 1, vec![held(vec![Block::thinking("Plan it.")])], &live, "default");
    assert!(tv.live_rows().is_empty(), "{:?}", tv.live_rows());
    assert_eq!(settled_open(&tv, 1), [(Some(0), Part::Thinking)]);
}

#[test]
fn live_parts_open_as_the_mode_says_until_the_reader_says_otherwise() {
    let mut tv = opened(vec![user("u1", "go")]);
    rebuild(&mut tv, "truncated", &[]);
    let live = streamed(&[start(0, BlockKind::Thinking), delta(0, "Plan it."), stop(0), start(1, BlockKind::ToolUse), delta(1, BASH)]);
    tv.live(Some(&live), false, appearance::by_id("truncated"));
    let all = [(Some(0), Part::Thinking), (Some(1), Part::Input), (Some(1), Part::Output)];
    assert_eq!(live_reply(&tv).map(|r| r.2), Some(&all[..]), "Truncated opens every live part");
    tv.folds.set(FoldKey::new("live:m1", Some(0), Part::Thinking), false);
    tv.live(Some(&live), false, appearance::by_id("truncated"));
    assert_eq!(live_reply(&tv).map(|r| r.2), Some(&all[1..]), "the reader's close wins");
    tv.mode_changed();
    rebuild(&mut tv, "default", &[]);
    tv.live(Some(&live), false, appearance::by_id("default"));
    assert_eq!(live_reply(&tv).map(|r| r.2), Some(&[][..]), "Default closes them all");
}

/// Headless Claude streams real thinking as an empty block: like a settled reply, a live one draws no `∴` for it and
/// has no row (so no head) until something the mode draws streams, while a Stop that cut it still says so.
#[test]
fn a_live_reply_of_real_thinking_alone_has_no_row_until_a_summary_or_text_does() {
    let mut tv = opened(vec![user("u1", "go")]);
    let mut live = LiveTurn::new();
    let start = ChatEvent::StreamStart {
        message_id: "m1".into(),
        model: None,
        effort: Some("high".into()),
        prompts: Vec::new(),
        settles_each: false,
    };
    live.apply(&start);
    live.apply(&ChatEvent::BlockStart { message_id: "m1".into(), index: 0, block: BlockKind::Thinking, tool_name: None, tool_id: None });
    live.apply(&ChatEvent::BlockStop { message_id: "m1".into(), index: 0 });
    let reply_rows =
        |tv: &TranscriptView| tv.live_rows().iter().filter(|r| matches!(&r.kind, RowKind::Live(LiveRow::Reply { .. }))).count();
    tv.live(Some(&live), false, appearance::by_id("default"));
    assert_eq!(reply_rows(&tv), 0, "real thinking alone: {:?}", tv.live_rows());
    tv.live(Some(&live), true, appearance::by_id("default"));
    assert!(tv.live_rows().iter().any(|r| r.kind == RowKind::Live(LiveRow::Stopped)), "the Stop still shows");

    let mut summarized = live.clone();
    summarized.apply(&ChatEvent::BlockStart {
        message_id: "m1".into(),
        index: 1,
        block: BlockKind::Thinking,
        tool_name: None,
        tool_id: None,
    });
    summarized.apply(&ChatEvent::Delta { message_id: "m1".into(), index: 1, text: "Weigh the cache.".into() });
    tv.live(Some(&summarized), false, appearance::by_id("default"));
    assert_eq!(reply_rows(&tv), 1, "a summary draws");
    let Some(RowKind::Live(LiveRow::Reply { blocks, .. })) = tv.live_rows().first().map(|r| &r.kind) else { panic!() };
    let (_, drawn) = drawn(appearance::by_id("default"), blocks);
    assert_eq!(drawn, [1], "only the summary, never the empty block");
    assert_eq!(blocks[1].effort.as_deref(), Some("high"));
    tv.live(Some(&summarized), false, appearance::by_id("conversation"));
    assert_eq!(reply_rows(&tv), 0, "a mode hiding summaries hides it again");
}

/// Summaries off, the file holds a reply's real thinking (a turn with no row) while its next block streams: the live
/// row is already that turn's row, keyed and indexed as the file will draw it.
#[test]
fn a_reply_continuing_real_thinking_draws_as_the_row_its_turn_becomes() {
    let mut tv = opened(vec![user("u1", "go")]);
    let live = streamed(&[start(0, BlockKind::Thinking), stop(0), settled(0, "a1"), start(1, BlockKind::ToolUse), delta(1, BASH)]);
    written(&mut tv, 1, vec![held(vec![Block::thinking("")])], &live, "default");
    assert_eq!(tv.rows().len(), 1, "real thinking alone draws no row");
    let base = |tv: &TranscriptView| match tv.live_rows().first().map(|r| &r.kind) {
        Some(RowKind::Live(LiveRow::Reply { base, .. })) => Some(*base),
        _ => None,
    };
    assert_eq!((live_reply(&tv), base(&tv)), (Some(("turn:a1", "a1", &[][..])), Some(1)), "a1's key, the call at block 1");

    tv.folds.set(FoldKey::new("a1", Some(1), Part::Input), true);
    tv.live(Some(&live), false, appearance::by_id("default"));
    assert_eq!(live_reply(&tv).map(|r| r.2), Some(&[(Some(1), Part::Input)][..]));

    written(&mut tv, 1, vec![held(vec![Block::thinking(""), bash()])], &live, "default");
    assert!(tv.live_rows().is_empty(), "the file holds it all");
    assert_eq!(tv.rows().last().map(|r| r.key.as_str()), Some("turn:a1"), "the same key, so the row stays mounted");
    assert_eq!(settled_open(&tv, 1), [(Some(1), Part::Input)], "the settled card is the one the reader opened");
}

/// A live call that names a background task heads by the task's name, as its settled card will: the live cards read
/// the session's names, not none.
#[test]
fn a_live_call_reads_the_sessions_names_as_its_settled_card_will() {
    let launch = Block::ToolCall {
        id: "toolu_0".into(),
        name: "Bash".into(),
        input_json: r#"{"command":"cargo build","description":"Build and test"}"#.into(),
        summary: "cargo build".into(),
        result: Some(ccm_domain::backend::transcript::ToolResult::text("toolu_0", "Command running in background with ID: b7k2", false)),
        context_tokens: None,
    };
    let mut tv = opened(vec![user("u1", "go"), held(vec![launch.clone()])]);
    let stop_input = r#"{"task_id":"b7k2"}"#;
    let live = streamed(&[
        ChatEvent::BlockStart {
            message_id: "m1".into(),
            index: 1,
            block: BlockKind::ToolUse,
            tool_name: Some("TaskStop".into()),
            tool_id: Some("toolu_1".into()),
        },
        delta(1, stop_input),
        stop(1),
    ]);
    tv.live(Some(&live), false, appearance::by_id("default"));
    let Some(ext) = tv.extension("turn:a1") else { panic!("the call continues a1: {:?}", tv.live_rows()) };
    let live_card = ext.cards.first().map(|(_, c)| (*c.0).clone());
    let summary = ccm_core::store::tool_summary("TaskStop", stop_input);
    let names = crate::transcript::cards::Names::of(tv.turns());
    let settled = crate::transcript::cards::card("TaskStop", stop_input, &summary, None, None, &names);
    assert_eq!(live_card, Some(settled), "the live card heads as the settled one will");
}

/// `show all` under a live command's clamped terminal output lifts it while it is live, under the key its settled row
/// keeps (the prompt's), as it does once settled.
#[test]
fn a_live_commands_output_lifts_when_the_reader_asks() {
    let mut tv = opened(vec![user("u1", "go"), held(vec![text("Done.")])]);
    let mut live = LiveTurn::new();
    live.sent(ccm_domain::backend::chat::PromptId("p1".into()), "/context".into(), Vec::new(), false);
    live.apply(&ChatEvent::CommandOutput { uuid: Some("o1".into()), text: "\u{1b}[1mContext\u{1b}[0m\n".repeat(40) });
    tv.live(Some(&live), false, appearance::by_id("truncated"));
    let lifted = |tv: &TranscriptView| {
        tv.live_rows().iter().find_map(|r| match &r.kind {
            RowKind::Live(LiveRow::Command { lifted, .. }) => Some((r.id.clone(), lifted.clone())),
            _ => None,
        })
    };
    assert_eq!(lifted(&tv), Some(("p1".to_owned(), Vec::new())), "a live command row, clamped: {:?}", tv.live_rows());
    tv.folds.toggle_lift(FoldKey::new("p1", None, Part::Body));
    tv.live(Some(&live), false, appearance::by_id("truncated"));
    assert_eq!(lifted(&tv), Some(("p1".to_owned(), vec![(None, Part::Body)])), "the press lifts it now");
}

/// A command's output that reaches the tail with no prompt of its own lifts like a command's, under its own key.
#[test]
fn a_live_standalone_output_lifts_when_the_reader_asks() {
    let mut tv = opened(vec![user("u1", "go"), held(vec![text("Done.")])]);
    let mut live = LiveTurn::new();
    live.apply(&ChatEvent::CommandOutput { uuid: Some("o1".into()), text: "\u{1b}]0;t\u{7}Context\n".repeat(40) });
    let mode = appearance::by_id("truncated");
    tv.live(Some(&live), false, mode);
    let lifted = |tv: &TranscriptView| {
        tv.live_rows().iter().find_map(|r| match &r.kind {
            RowKind::Live(LiveRow::Output { lifted, .. }) => Some((r.id.clone(), lifted.clone())),
            _ => None,
        })
    };
    assert_eq!(lifted(&tv), Some(("live:out:o1".to_owned(), Vec::new())), "a standalone output row, clamped: {:?}", tv.live_rows());
    tv.folds.toggle_lift(FoldKey::new("live:out:o1", None, Part::Body));
    tv.live(Some(&live), false, mode);
    assert_eq!(lifted(&tv), Some(("live:out:o1".to_owned(), vec![(None, Part::Body)])), "the press lifts it now");
}

#[test]
fn a_live_call_keeps_its_folds_when_the_next_call_settles_first() {
    let mut tv = opened(vec![user("u1", "go")]);
    let mut live = LiveTurn::new();
    live.apply(&ChatEvent::StreamStart { message_id: "m1".into(), model: None, effort: None, prompts: Vec::new(), settles_each: true });
    for (index, id) in [(0, "slow"), (1, "fast")] {
        live.apply(&ChatEvent::BlockStart {
            message_id: "m1".into(),
            index,
            block: BlockKind::ToolUse,
            tool_name: Some("Bash".into()),
            tool_id: Some(id.into()),
        });
        live.apply(&delta(index, BASH));
        live.apply(&stop(index));
    }
    tv.live(Some(&live), false, appearance::by_id("default"));
    tv.folds.set(FoldKey::new("live:m1", Some(0), Part::Output), true);
    live.apply(&settled(1, "fast"));
    let mut partial = reply("a1", vec![bash_call("fast")]);
    partial.uuids = vec!["fast".into()];
    written(&mut tv, 1, vec![partial], &live, "default");
    assert!(settled_open(&tv, 1).is_empty(), "the first call to finish must not inherit another call's choice");
    assert_eq!(tv.extension("turn:a1").unwrap().open, [(Some(1), Part::Output)]);
    live.apply(&settled(0, "slow"));
    let mut full = reply("a1", vec![bash_call("fast"), bash_call("slow")]);
    full.uuids = vec!["fast".into(), "slow".into()];
    written(&mut tv, 1, vec![full], &live, "default");
    assert_eq!(settled_open(&tv, 1), [(Some(1), Part::Output)]);
}

/// Reply `t` with its last request's context window `n`.
fn sized(mut t: Turn, n: u64) -> Turn {
    if let ccm_domain::backend::transcript::TurnKind::Assistant { context_tokens, .. } = &mut t.kind {
        *context_tokens = Some(n);
    }
    t
}

/// A settled reply's footer waits while live blocks continue it (the host idle before the file's last delta), so it
/// never draws between them; once the file holds the whole reply it draws once, below it, with the final figure.
#[test]
fn a_replys_footer_waits_below_the_live_blocks_continuing_it() {
    let mut tv = opened(vec![user("u1", "go"), sized(held(vec![text("Running.")]), 9_000)]);
    let footer = |tv: &TranscriptView| match tv.rows().get(1).map(|r| &r.kind) {
        Some(RowKind::Turn(tr)) => tr.footer().map(str::to_owned),
        _ => panic!("no reply row"),
    };
    assert_eq!(footer(&tv).as_deref(), Some("9k context"));
    let live = streamed(&[
        start(0, BlockKind::Text),
        delta(0, "Running."),
        stop(0),
        settled(0, "a1"),
        start(1, BlockKind::Text),
        delta(1, "Done."),
    ]);
    let (rev, version) = (tv.rows()[1].rev, tv.version());
    tv.live(Some(&live), false, appearance::by_id("default"));
    assert!(tv.extension("turn:a1").is_some(), "the text continues a1");
    assert_eq!(footer(&tv), None, "no footer between the reply and its live text");
    assert!(tv.rows()[1].rev != rev && tv.version() > version, "the row draws again");
    rebuild(&mut tv, "default", &[]);
    assert_eq!(footer(&tv), None, "a rebuild keeps it waiting");

    written(&mut tv, 1, vec![sized(held(vec![text("Running."), text("Done.")]), 12_000)], &live, "default");
    assert!(tv.extension("turn:a1").is_none(), "the file holds it all");
    assert_eq!(footer(&tv).as_deref(), Some("12k context"), "once, with the final figure");
}
