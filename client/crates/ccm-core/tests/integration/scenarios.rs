//! What every real-lane test walks, for either provider: a new session's first turn and its round trip through the
//! file, a Stop mid-reply, a resume in a new host generation, and a quit mid-turn. Each ends with `Rig::finish`, which
//! checks no process of the test outlived its quit.

use std::collections::HashSet;

use ccm_core::process::wait_group_gone;
use ccm_core::timing;
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, HostPhase, PromptStage};
use ccm_domain::backend::transcript::{Block, Transcript, TurnKind};
use ccm_domain::machines::host::ViewItem;
use ccm_domain::{Event, Provider};

use crate::rig::Rig;

const OK: &str = "Reply with exactly: ok";
const AFTER: &str = "Reply with exactly: after";
const AGAIN: &str = "Reply with exactly: again";
const SLOW: &str = "Count slowly from 1 to 200, one number per line.";

/// Whether `transcript` holds `prompt` as a user turn and, after it, a reply whose text holds `reply`.
fn answered(transcript: &Transcript, prompt: &str, reply: &str) -> bool {
    let Some(asked) = transcript.turns.iter().position(|t| matches!(&t.kind, TurnKind::User { text, .. } if text.contains(prompt))) else {
        return false;
    };
    transcript.turns[asked..].iter().any(|t| matches!(&t.kind, TurnKind::Assistant { blocks, .. } if blocks.iter().any(|b| says(b, reply))))
}

fn says(block: &Block, reply: &str) -> bool {
    matches!(block, Block::Text { text } if text.to_lowercase().contains(reply))
}

/// How many user turns hold `prompt`.
fn asked(transcript: &Transcript, prompt: &str) -> usize {
    transcript.turns.iter().filter(|t| matches!(&t.kind, TurnKind::User { text, .. } if text.contains(prompt))).count()
}

fn is_delta(e: &ChatEvent) -> bool {
    matches!(e, ChatEvent::Delta { .. })
}

/// NewSession, one prompt, the host live and the turn ended well; the file exists, the transcript holds the prompt (for
/// Claude under the uuid sent) and the reply, and a window's live fold over it draws nothing twice and nothing below.
pub fn create(provider: Provider) {
    let mut rig = Rig::new("create", provider);
    let from = rig.mark();
    let prompt = rig.prompt(OK);
    rig.chat_wait(from, "the host going live", |e| *e == ChatEvent::Phase { phase: HostPhase::Live });
    let end = rig.turn_end(from);
    assert!(end.ok && !end.interrupted, "the turn failed: {:#?}", rig.chats(from));
    let streamed = rig.streamed(from, end.at);
    assert!(streamed.to_lowercase().contains("ok"), "streamed {streamed:?} before the turn ended");
    rig.note_group();
    assert_eq!(rig.session_files().len(), 1, "one session file for {}", rig.session());

    let transcript = rig.transcript(1, "the reply in the file", |t| answered(t, OK, "ok"));
    assert_eq!(asked(&transcript, OK), 1, "the prompt once: {:#?}", transcript.turns);
    if provider == Provider::Claude {
        let ours = |t: &&ccm_domain::backend::transcript::Turn| t.uuid == prompt.0 || t.uuids.contains(&prompt.0);
        assert!(transcript.turns.iter().any(|t| ours(&t)), "the prompt's line is the uuid sent: {:#?}", transcript.turns);
    }
    let mut uuids = HashSet::new();
    for turn in &transcript.turns {
        assert!(uuids.insert(turn.uuid.as_str()), "turn {} twice: {:#?}", turn.uuid, transcript.turns);
    }
    let live = rig.live();
    let drawn = live.view(&[]).len();
    assert!(drawn >= 2, "the live fold holds the prompt and the reply, so the join below is no empty check: {drawn} items");
    let view = live.view(&transcript.turns);
    let rest: Vec<&ViewItem<'_>> = view.iter().skip(transcript.turns.len()).collect();
    assert!(rest.is_empty(), "the live fold draws below the settled transcript: {rest:#?}");
    rig.finish();
}

/// A Stop once the reply streams ends the turn as interrupted (Agy: on the prompt RPC's `cancelled` reply), the host
/// stays up, and the next prompt is answered in the same host by its own turn, with nothing of the stopped one in it.
pub fn interrupt(provider: Provider) {
    let mut rig = Rig::new("interrupt", provider);
    let from = rig.mark();
    let slow = rig.prompt(SLOW);
    let first = rig.chat_wait(from, "the first delta", is_delta);
    rig.note_group();
    rig.chat(ChatCommand::Stop);
    let end = rig.turn_end(from);
    assert!(end.interrupted, "the Stop did not end the turn as interrupted: {:#?}", rig.chats(from));
    assert_eq!(end.host, first.host, "the same host ended the turn");
    if provider == Provider::Agy {
        // agy's started prompt settles as Cancelled only on its prompt RPC's `cancelled` reply: the turn waited for it.
        let cancelled = ChatEvent::Prompt { prompt: slow, stage: PromptStage::Cancelled };
        rig.chat_wait(from, "the stopped prompt settled as cancelled", |e| *e == cancelled);
    }
    let pgid = rig.note_group();

    let next = rig.mark();
    rig.prompt(AFTER);
    let after = rig.turn_end(next);
    assert!(after.ok && !after.interrupted, "the turn after the Stop failed: {:#?}", rig.chats(next));
    assert_eq!(after.host, first.host, "the turn after the Stop ran in the same host");
    let streamed = rig.streamed(next, after.at);
    assert!(streamed.to_lowercase().contains("after"), "streamed {streamed:?} before the turn ended");
    // A late chunk of the stopped count, or its reply ending this turn, would show here (the failure wait-for-prompt stops).
    assert!(!streamed.chars().any(|c| c.is_ascii_digit()), "the stopped count leaked into the next turn: {streamed:?}");
    let ends = rig.chats_in(from, after.at + 1).iter().filter(|env| matches!(env.event, ChatEvent::TurnEnded { .. })).count();
    assert_eq!(ends, 2, "one TurnEnded per prompt: {:#?}", rig.chats(from));
    let exits = rig.chats(from).iter().filter(|env| matches!(env.event, ChatEvent::Exit { .. })).count();
    assert_eq!(exits, 0, "the host exited across the Stop: {:#?}", rig.chats(from));
    assert_eq!(rig.note_group(), pgid, "the same CLI answered");
    rig.finish();
}

/// A closed host leaves no process; the next prompt starts a new host generation that resumes the same file, and the
/// transcript holds both exchanges.
pub fn resume(provider: Provider) {
    let mut rig = Rig::new("resume", provider);
    let from = rig.mark();
    rig.prompt(OK);
    let first = rig.turn_end(from);
    assert!(first.ok, "the first turn failed: {:#?}", rig.chats(from));
    let pgid = rig.note_group();
    let (session, files) = (rig.session(), rig.session_files());

    let closing = rig.mark();
    rig.chat(ChatCommand::Close { force: false });
    let exit = rig.chat_wait(closing, "the host's exit", |e| matches!(e, ChatEvent::Exit { .. }));
    assert!(matches!(&exit.event, ChatEvent::Exit { exit } if exit.closed), "the host did not end as closed: {exit:#?}");
    assert!(wait_group_gone(pgid, timing::HOST_END), "process group {pgid} outlived the Close");

    let again = rig.mark();
    rig.prompt(AGAIN);
    let second = rig.turn_end(again);
    assert!(second.ok, "the resumed turn failed: {:#?}", rig.chats(again));
    assert!(second.host > first.host, "a new host generation: {} after {}", second.host, first.host);
    let rekeyed = rig.seen[again..].iter().any(|e| matches!(e, Event::SessionRekeyed { .. }));
    assert!(!rekeyed && rig.session() == session, "the resume kept the session id {session}");
    assert_ne!(rig.note_group(), pgid, "a new CLI answered");
    assert_eq!(rig.session_files(), files, "the resume wrote the same file");

    let transcript = rig.transcript(1, "both exchanges in the file", |t| answered(t, OK, "ok") && answered(t, AGAIN, "again"));
    assert_eq!((asked(&transcript, OK), asked(&transcript, AGAIN)), (1, 1), "each prompt once: {:#?}", transcript.turns);
    rig.finish();
}

/// The quit while a reply streams: `finish` checks the group is empty and nothing names the session.
pub fn quit_mid_turn(provider: Provider) {
    let mut rig = Rig::new("quit mid-turn", provider);
    let from = rig.mark();
    rig.prompt(SLOW);
    rig.chat_wait(from, "the first delta", is_delta);
    rig.note_group();
    let ended = rig.chats(from).iter().any(|env| matches!(env.event, ChatEvent::TurnEnded { .. }));
    assert!(!ended, "the turn ended before the quit, so the quit stopped nothing: {:#?}", rig.chats(from));
    rig.finish();
}
