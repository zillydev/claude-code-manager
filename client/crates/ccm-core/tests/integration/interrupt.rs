//! Interrupt & send (⌃Enter) on the installed CLIs: the running turn stops at once and the prompt runs next as a turn of
//! its own, ahead of a prompt queued before it, which runs after it. On Claude a steer taken in at a tool's end as the
//! stop lands is never lost nor run after the stop: put back unread it comes back to the box (`cancel_queued`), read by
//! the model it stays the stopped turn's; on Codex the queue the stop paused drains once the prompt's turn ends.

use ccm_domain::Provider;
use ccm_domain::backend::chat::{BlockKind, ChatEvent, PromptId, PromptStage, SendMode};
use ccm_domain::backend::transcript::{Transcript, TurnKind};

use crate::rig::Rig;

/// A shell call, at whose end Claude takes a steer in.
const SLEEP: &str = "Run the bash command `sleep 3`, then reply with exactly: done";
const LONG: &str = "Run the shell command `sleep 30`, then reply with exactly: slept";
const QUEUED: &str = "Reply with exactly: queued";
const STEER: &str = "Also reply with exactly: steered";
const URGENT: &str = "Reply with exactly: urgent";

fn staged(prompt: &PromptId, stage: PromptStage) -> impl Fn(&ChatEvent) -> bool {
    move |e| matches!(e, ChatEvent::Prompt { prompt: p, stage: s } if p == prompt && *s == stage)
}

fn tool(e: &ChatEvent) -> bool {
    matches!(e, ChatEvent::BlockStart { block: BlockKind::ToolUse, .. })
}

/// Where in `rig`'s events from `from` `prompt` first reached `stage`, if it has.
fn seen(rig: &Rig, from: usize, prompt: &PromptId, stage: PromptStage) -> Option<usize> {
    let hit = staged(prompt, stage);
    rig.chats(from).iter().position(|env| hit(&env.event)).map(|at| from + at)
}

pub fn claude() {
    let mut rig = Rig::new("claude interrupt and send", Provider::Claude);
    let from = rig.mark();
    let first = rig.prompt(SLEEP);
    rig.chat_wait(from, "the sleep", tool);
    let queued = rig.prompt(QUEUED);
    rig.chat_wait(from, "the queued prompt held", staged(&queued, PromptStage::Queued));
    let steer = rig.prompt_as(STEER, SendMode::Steer);
    rig.chat_wait(from, "the steer Claude holds", staged(&steer, PromptStage::Steering));
    // The stop lands as Claude takes the steer in at the sleep's end, before the model reads it if it can.
    rig.chat_wait(from, "the steer taken in", staged(&steer, PromptStage::Started));
    let sent = rig.mark();
    let urgent = rig.prompt_as(URGENT, SendMode::Interrupt);
    let end = rig.turn_end(sent);
    assert!(end.interrupted, "the first turn stopped at once: {:#?}", rig.chats(sent));
    let (began, _) = rig.chat_wait_at(sent, "the Interrupt's prompt running", staged(&urgent, PromptStage::Started));
    assert_eq!(seen(&rig, sent, &steer, PromptStage::Started), None, "the steer never ran after the stop: {:#?}", rig.chats(sent));
    assert_eq!(seen(&rig, sent, &queued, PromptStage::Started), None, "nothing queued ran ahead of it");
    let done = rig.turn_end(began);
    assert!(done.ok && !done.interrupted, "the Interrupt's turn: {:#?}", rig.chats(began));
    let (next, _) = rig.chat_wait_at(done.at, "the queued prompt after it", staged(&queued, PromptStage::Started));
    let last = rig.turn_end(next);
    assert!(last.ok, "the queued turn: {:#?}", rig.chats(next));

    // Put back unread, the steer is the box's again; read by the model first, the stopped turn's file line holds it.
    let back = rig
        .chats(sent)
        .iter()
        .any(|env| matches!(&env.event, ChatEvent::Returned { returned, .. } if returned.iter().any(|r| r.text == STEER)));
    let held = |t: &Transcript| users(t).iter().any(|u| u == URGENT) && users(t).iter().any(|u| u == QUEUED);
    let transcript = rig.transcript(1, "every turn in the file", held);
    let filed = users(&transcript).iter().filter(|u| *u == STEER).count();
    assert_eq!(
        (back, filed),
        if back { (true, 0) } else { (false, 1) },
        "the steer once, in the box or the file: {:#?}",
        users(&transcript)
    );
    let order: Vec<String> = users(&transcript).into_iter().filter(|u| *u != STEER).collect();
    assert_eq!(order, [SLEEP, URGENT, QUEUED], "the Interrupt's prompt ran ahead of the queued one");
    let path = if back { "put it back and gave it to the box" } else { "had read it into the stopped turn" };
    eprintln!("live: claude stopped {first:?} for {urgent:?}; of the taken steer it {path}; then ran the queued prompt");
    rig.finish();
}

fn users(t: &Transcript) -> Vec<String> {
    t.turns.iter().filter_map(|t| if let TurnKind::User { text, .. } = &t.kind { Some(text.clone()) } else { None }).collect()
}

pub fn codex() {
    let mut rig = Rig::new("codex interrupt and send", Provider::Codex);
    let from = rig.mark();
    let first = rig.prompt(LONG);
    rig.chat_wait(from, "the shell call", tool);
    let queued = rig.prompt(QUEUED);
    rig.chat_wait(from, "the row on Codex's queue", staged(&queued, PromptStage::Queued));

    let sent = rig.mark();
    let urgent = rig.prompt_as(URGENT, SendMode::Interrupt);
    let end = rig.turn_end(sent);
    assert!(end.interrupted, "the first turn stopped at once: {:#?}", rig.chats(sent));
    let (began, _) = rig.chat_wait_at(sent, "the Interrupt's prompt running", staged(&urgent, PromptStage::Started));
    assert_eq!(seen(&rig, sent, &queued, PromptStage::Started), None, "the paused queue never ran ahead of it");
    let done = rig.turn_end(began);
    assert!(done.ok && !done.interrupted, "the Interrupt's turn: {:#?}", rig.chats(began));
    let (next, _) = rig.chat_wait_at(done.at, "the queue drained after it", staged(&queued, PromptStage::Started));
    let last = rig.turn_end(next);
    assert!(last.ok, "the drained turn: {:#?}", rig.chats(next));
    eprintln!("live: codex stopped {first:?} for {urgent:?}, then drained {queued:?} from its queue");
    rig.finish();
}
