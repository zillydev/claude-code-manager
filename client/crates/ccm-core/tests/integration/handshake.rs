//! A Stop sent before the CLI is live: Claude before it answers `initialize`, Agy before `session/new` opens the
//! session. The prompt it holds is cancelled unread, the host still goes live and stays, and the next prompt is the only
//! one the CLI ever sees.

use ccm_domain::backend::chat::{ChatCommand, ChatEvent, HostPhase, PromptStage};
use ccm_domain::{Event, Provider};

use crate::rig::Rig;
use crate::scenarios::{AFTER, SLOW, answered, asked};

pub fn stop_before_live(provider: Provider) {
    let mut rig = Rig::new("stop before live", provider);
    let from = rig.mark();
    let slow = rig.prompt(SLOW);
    let at_stop = rig.mark();
    rig.chat(ChatCommand::Stop);
    let live_phase = ChatEvent::Phase { phase: HostPhase::Live };
    let is_live = |e: &Event| matches!(e, Event::Chat(env) if env.event == live_phase);
    assert!(!rig.seen[from..at_stop].iter().any(is_live), "raced: the CLI answered initialize before the Stop: {:#?}", rig.chats(from));

    let cancelled = ChatEvent::Prompt { prompt: slow.clone(), stage: PromptStage::Cancelled };
    rig.chat_wait(from, "the held prompt cancelled", |e| *e == cancelled);
    let (live, live_env) = rig.chat_wait_at(from, "the host going live", |e| *e == live_phase);
    let started = ChatEvent::Prompt { prompt: slow, stage: PromptStage::Started };
    let chats = rig.chats(from);
    // A Started here means the CLI read the prompt: the Stop came after `initialize`'s answer after all.
    assert!(!chats.iter().any(|env| env.event == started), "the CLI took the stopped prompt: {chats:#?}");
    let early = rig.chats_in(from, live).iter().any(|env| matches!(env.event, ChatEvent::Delta { .. }));
    assert!(!early, "a reply streamed before the host was live: {chats:#?}");
    let refused: Vec<_> = chats.iter().filter(|env| matches!(env.event, ChatEvent::Refused { .. })).collect();
    assert!(refused.is_empty(), "the host refused across the Stop: {refused:#?}");

    let next = rig.mark();
    rig.prompt(AFTER);
    let after = rig.turn_end(next);
    assert!(after.ok && !after.interrupted, "the turn after the Stop failed: {:#?}", rig.chats(next));
    assert_eq!(after.host, live_env.host, "the host that went live answered the next prompt");
    let exits = rig.chats(from).iter().filter(|env| matches!(env.event, ChatEvent::Exit { .. })).count();
    assert_eq!(exits, 0, "the host exited across the Stop: {:#?}", rig.chats(from));
    rig.note_group();

    let transcript = rig.transcript(1, "the next prompt's reply in the file", |t| answered(t, AFTER, "after"));
    let counts = (asked(&transcript, SLOW), asked(&transcript, AFTER));
    assert_eq!(counts, (0, 1), "the CLI saw only the prompt after the Stop: {:#?}", transcript.turns);
    rig.finish();
}
