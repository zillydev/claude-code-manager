//! A steer into a running Agy turn, on the installed CLI: agy hands the turn over at once but answers the steer only at
//! its next model call (after the rest of a streaming reply, or after a running tool), writing its user step first. The
//! steer, sent with ⌘Enter, waits as agy's (`Steering`) until that step is read, is taken in there (`Steered`, named by its own step), and
//! a window draws it below everything the steered reply streamed and above its own reply, as the file holds them.

use ccm_domain::Provider;
use ccm_domain::backend::chat::{BlockKind, ChatEvent, PromptId, PromptStage, SendMode};
use ccm_domain::backend::transcript::{Transcript, TurnKind};
use ccm_domain::machines::host::ViewItem;

use crate::rig::Rig;

const COUNT: &str = "Write the numbers from 1 to 120, one per line, no other text.";
const STEER: &str = "Stop counting and reply with exactly: steered";
const SLEEP: &str = "Use your run_command tool to run exactly this command: sleep 6. Then reply with exactly: slept";
const STEER_TOOL: &str = "Also reply with exactly: steered-tool";

fn staged(prompt: &PromptId, stage: PromptStage) -> impl Fn(&ChatEvent) -> bool {
    move |e| matches!(e, ChatEvent::Prompt { prompt: p, stage: s } if p == prompt && *s == stage)
}

/// What a window's live fold draws, in order: `prompt <text>` and `<kind> <text>` per live block.
fn drawn(rig: &Rig) -> Vec<String> {
    let live = rig.live();
    let item = |i: &ViewItem<'_>| match i {
        ViewItem::Prompt(p) => vec![format!("prompt {}", p.text())],
        ViewItem::Reply { blocks, .. } => blocks.iter().map(|b| format!("{:?} {}", b.kind, b.text)).collect(),
        other => vec![format!("{other:?}")],
    };
    live.view(&[]).iter().flat_map(item).collect()
}

fn users(t: &Transcript) -> Vec<String> {
    t.turns.iter().filter_map(|t| if let TurnKind::User { text, .. } = &t.kind { Some(text.clone()) } else { None }).collect()
}

/// Sends `steer` once `ready` saw the turn underway, then checks the steer's whole life: agy's while it runs, taken in
/// by its own step, drawn between the steered reply and its own (`answer`), and the file holding both prompts in order.
fn steer_into(name: &'static str, first: &str, ready: impl Fn(&ChatEvent) -> bool, steer: &str, answer: &str) {
    let mut rig = Rig::new(name, Provider::Agy);
    let from = rig.mark();
    rig.prompt(first);
    rig.chat_wait(from, "the turn underway", ready);
    rig.note_group();
    let sent = rig.mark();
    let steered = rig.prompt_as(steer, SendMode::Steer);
    let (queued, _) = rig.chat_wait_at(sent, "the steer agy holds", staged(&steered, PromptStage::Steering));
    let end = rig.turn_end(from);
    assert!(end.ok && !end.interrupted, "the turn failed: {:#?}", rig.chats(from));
    let (taken, _) = rig.chat_wait_at(sent, "the steer taken in", staged(&steered, PromptStage::Steered));
    assert!(queued < taken && taken < end.at, "agy's, then taken in before the turn ended");
    let named = |e: &ChatEvent| matches!(e, ChatEvent::PromptSettled { prompt, .. } if *prompt == steered);
    assert!(rig.chats(sent).iter().any(|env| named(&env.event)), "named by its own user step: {:#?}", rig.chats(sent));
    let streamed_after = rig.streamed(taken, end.at);
    assert!(streamed_after.contains(answer), "the steer's reply streams after it is taken in: {streamed_after:?}");
    assert!(!rig.streamed(sent, taken).contains(answer), "nothing of the steer's reply streams before it is taken in");

    let drawn = drawn(&rig);
    let at = drawn.iter().position(|d| *d == format!("prompt {steer}")).unwrap_or_else(|| panic!("the steer drawn: {drawn:#?}"));
    assert_eq!(drawn[0], format!("prompt {first}"), "{drawn:#?}");
    assert!(drawn[1..at].iter().all(|d| !d.contains(answer)) && at > 1, "the steered reply above the steer: {drawn:#?}");
    let below = &drawn[at + 1..];
    assert!(below.iter().any(|d| d.starts_with(&format!("{:?}", BlockKind::Text)) && d.contains(answer)), "{drawn:#?}");
    eprintln!("live: agy took the steer in {} ms after it was sent; drawn {drawn:?}", rig.ms_after(&steered, taken));

    let answered = |t: &Transcript| matches!(t.turns.last().map(|t| &t.kind), Some(TurnKind::Assistant { .. }));
    let transcript = rig.transcript(1, "both prompts and the steer's reply in the file", |t| users(t).len() == 2 && answered(t));
    assert_eq!(users(&transcript), [first, steer]);
    let live = rig.live();
    let view = live.view(&transcript.turns);
    let rest: Vec<_> = view.iter().skip(transcript.turns.len()).collect();
    assert!(rest.is_empty(), "the file holds all the window drew, nothing twice: {rest:#?}");
    rig.finish();
}

pub fn while_streaming() {
    let counting = |e: &ChatEvent| matches!(e, ChatEvent::Delta { text, .. } if text.contains('\n'));
    steer_into("steer while streaming", COUNT, counting, STEER, "steered");
}

pub fn during_a_tool() {
    let running = |e: &ChatEvent| matches!(e, ChatEvent::BlockStart { block: BlockKind::ToolUse, .. });
    steer_into("steer during a tool", SLEEP, running, STEER_TOOL, "steered-tool");
}
