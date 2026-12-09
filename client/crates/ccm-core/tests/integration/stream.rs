//! A reply agy is still writing, on the installed CLI: agy grows the reply's planner row in its database as the reply
//! streams, so a transcript read mid-stream must leave that row to the window's live fold, or the reply draws twice.

use ccm_domain::Provider;
use ccm_domain::backend::chat::ChatEvent;
use ccm_domain::backend::transcript::TurnKind;

use crate::rig::Rig;

const LONG: &str = "Without using any tools, write about 300 words on the history of the printing press, as plain paragraphs.";

pub fn agy_reply_draws_once_while_it_streams() {
    let mut rig = Rig::new("stream once", Provider::Agy);
    let from = rig.mark();
    rig.prompt(LONG);
    rig.chat_wait(from, "the reply streaming", |e| matches!(e, ChatEvent::Delta { text, .. } if !text.trim().is_empty()));
    rig.note_group();
    let asked = |t: &ccm_domain::backend::transcript::Transcript| {
        t.turns.iter().position(|t| matches!(&t.kind, TurnKind::User { text, .. } if text.contains("printing press")))
    };
    let transcript = rig.transcript(1, "the prompt in the file", |t| asked(t).is_some());
    let ended: Vec<&ChatEvent> = rig
        .chats(from)
        .into_iter()
        .map(|env| &env.event)
        .filter(|e| matches!(e, ChatEvent::TurnEnded { .. } | ChatEvent::Failure { .. }))
        .collect();
    assert!(ended.is_empty(), "the turn ended before the transcript was read mid-stream, so nothing was checked: {ended:#?}");
    let at = asked(&transcript).unwrap_or_default();
    let replies: Vec<_> = transcript.turns[at + 1..].iter().filter(|t| matches!(t.kind, TurnKind::Assistant { .. })).collect();
    assert!(replies.is_empty(), "the reply agy is still writing is in the transcript beside the live fold: {replies:#?}");
    let end = rig.turn_end(from);
    assert!(end.ok && !end.interrupted, "the turn failed: {:#?}", rig.chats(from));
    let settled = rig.transcript(2, "the finished reply in the file", |t| {
        asked(t).is_some_and(|at| t.turns[at + 1..].iter().any(|t| matches!(t.kind, TurnKind::Assistant { .. })))
    });
    let rest = rig.live().view(&settled.turns).len() - settled.turns.len();
    assert_eq!(rest, 0, "once finished, the file holds the reply and the live fold draws nothing below it");
    rig.finish();
}
