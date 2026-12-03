//! A whole chat cycle through the backend, as a window folds it: the transcript it opened, each `TranscriptDelta` the
//! settled lines send, and the live stream in `LiveTurn`. After every event the view draws nothing twice, and once the
//! turn settles nothing is left live.

use ccm_core::Event;
use ccm_core::fake::disk::apply_delta;
use ccm_core::fake::hooks::IDLE;
use ccm_domain::SessionId;
use ccm_domain::backend::chat::ChatEvent;
use ccm_domain::backend::transcript::{Turn, TurnKind};
use ccm_domain::machines::host::LiveTurn;

use super::{Fb, sid};
use crate::fake::check_view;

/// A window's view of `session` in `view`: `seen` folded in order, chat events only after index `chats_from`.
struct Folded {
    turns: Vec<Turn>,
    deltas: usize,
}

fn fold(seen: &[Event], view: u64, session: &SessionId, chats_from: usize, live: &mut LiveTurn) -> Folded {
    let mut folded = Folded { turns: Vec::new(), deltas: 0 };
    for (at, event) in seen.iter().enumerate() {
        match event {
            Event::Transcript { view: v, transcript } if *v == view => folded.turns = transcript.turns.clone(),
            Event::TranscriptDelta { view: v, delta } if *v == view => {
                apply_delta(&mut folded.turns, delta);
                folded.deltas += 1;
            }
            Event::Chat(env) if env.session == *session && at >= chats_from => live.apply(&env.event),
            _ => continue,
        }
        check_view(live, &folded.turns);
    }
    folded
}

/// The turn settled: nothing left live, and the view is the transcript alone.
fn settled(live: &mut LiveTurn, turns: &[Turn]) {
    live.hand_over(turns);
    check_view(live, turns);
    let view = live.view(turns);
    assert_eq!(view.len(), turns.len(), "live remainder after the settle: {view:#?}");
}

#[test]
fn a_sent_prompt_streams_settles_and_reaches_the_open_view_as_deltas() {
    let mut fb = Fb::new("claude-streaming");
    let s = sid(0x202);
    let before = fb.open(1, &s, None).turns.len();
    let mut live = LiveTurn::new();
    let text = "Summarize it again, shorter.";
    let prompt = fb.prompt(&s, text);
    live.sent(prompt.clone(), text.to_owned(), false);
    assert_eq!(fb.settle(&s), IDLE);
    let folded = fold(&fb.seen, 1, &s, 0, &mut live);
    assert!(folded.deltas >= 2, "the prompt's line and the reply's each reach the view");
    assert_eq!(folded.turns.len(), before + 2);
    assert_eq!(folded.turns[before].uuid, prompt.0, "Claude writes the prompt under its id");
    assert!(matches!(&folded.turns[before + 1].kind, TurnKind::Assistant { .. }));
    assert_eq!(folded.turns, fb.open(2, &s, None).turns, "a view built from deltas matches one opened now");
    settled(&mut live, &folded.turns);
}

/// Attaches to a session held mid-turn in `scenario` from its snapshot, releases it, and folds the rest of the turn.
fn attach_and_release(scenario: &str, s: SessionId, point: &str) {
    let mut fb = Fb::new(scenario);
    fb.open(1, &s, None);
    let snapshot = fb.snapshot(&s);
    let mut live = LiveTurn::from_snapshot(&snapshot);
    assert!(live.is_streaming() || !live.blocks().is_empty(), "{scenario}: the snapshot holds the turn so far");
    let from = fb.seen.len();
    fb.hooks.release(&s, point);
    assert_eq!(fb.settle(&s), IDLE, "{scenario}");
    let folded = fold(&fb.seen, 1, &s, from, &mut live);
    assert!(folded.deltas > 0, "{scenario}: the settled turn reached the view");
    assert!(fb.chats(&s).iter().any(|e| matches!(e, ChatEvent::TurnEnded { ok: true, .. })), "{scenario}");
    settled(&mut live, &folded.turns);
}

#[test]
fn a_window_attaching_mid_turn_settles_a_claude_turn_with_nothing_drawn_twice() {
    attach_and_release("claude-streaming", sid(0x201), "stream-2");
}

#[test]
fn a_window_attaching_mid_turn_settles_an_agy_turn_with_nothing_drawn_twice() {
    attach_and_release("agy-streaming", sid(0x301), "stream-1");
}
