//! Which turns count as unread replies, whichever time their lines carry and whatever the mode draws, and that a view
//! reopened by a reconnect stays where its reader is.

use ccm_domain::backend::transcript::PeerKind;

use super::*;
use crate::state::transcript::unread::{Move, Read};

fn at(ms: i64, turn: Turn) -> Turn {
    Turn { at_ms: Some(ms), ..turn }
}

/// A reply whose blocks were written at `times`.
fn written(uuid: &str, times: &[i64]) -> Turn {
    let mut turn = at(times[0], reply(uuid, times.iter().map(|_| text("x")).collect()));
    if let TurnKind::Assistant { block_times, .. } = &mut turn.kind {
        *block_times = times.iter().copied().map(Some).collect();
    }
    turn
}

fn read(seen_ms: i64, turn: Move) -> Option<Read> {
    Some(Read { seen_ms, seen_call: None, unread: true, turn })
}

/// The count over `tv` and the uuid of the first unread reply.
fn count(tv: &mut TranscriptView, read: Option<Read>) -> (usize, Option<String>) {
    tv.place_unread(read);
    let first = tv.unread().first.as_ref().map(|(_, key)| key.trim_start_matches("turn:").to_owned());
    (tv.unread().count, first)
}

fn first(uuid: &str) -> Option<String> {
    Some(uuid.to_owned())
}

#[test]
fn a_reply_read_from_its_start_is_unread_while_its_last_block_is_newer() {
    let mut tv = opened(vec![at(1, user("u1", "go")), written("a1", &[2, 3]), at(4, user("u2", "on")), written("a2", &[5, 9])]);
    assert_eq!(count(&mut tv, read(6, Move::Ended)), (1, first("a2")), "its first block was read, its last was not");
    assert_eq!(count(&mut tv, read(2, Move::Ended)), (2, first("a1")));
    assert_eq!(count(&mut tv, None), (0, None), "a session never shown has nothing unread");
    let all_read = Some(Read { seen_ms: 6, seen_call: None, unread: false, turn: Move::Ended });
    assert_eq!(count(&mut tv, all_read), (0, None), "the badge follows the list's word");
}

#[test]
fn what_ends_a_reply_is_not_a_second_one_and_what_opens_a_turn_is_none() {
    let peer = TurnKind::PeerMessage { kind: PeerKind::Session, from: "x".into(), color: None, tag: None, text: "hi".into() };
    let mut tv = opened(vec![
        at(1, user("u1", "go")),
        written("a1", &[2]),
        at(3, turn("i1", TurnKind::Interrupted)),
        at(4, turn("n1", TurnKind::TaskNotification { text: "done".into(), status: None, summary: None })),
        written("a2", &[5]),
        at(6, turn("c1", TurnKind::Compaction { messages_before: 3, summary: None })),
        written("a3", &[7]),
        at(8, turn("p1", peer)),
        at(9, turn("e1", TurnKind::ApiError { text: "overloaded".into() })),
    ]);
    assert_eq!(count(&mut tv, read(1, Move::Ended)), (3, first("a1")), "a1 as stopped, a2 across its compaction, the error");
}

#[test]
fn the_running_turns_reply_waits_for_its_end_and_the_one_before_it_does_not() {
    let turns = vec![at(1, user("u1", "go")), written("a1", &[2]), at(3, user("u2", "on")), written("a2", &[4])];
    let mut tv = opened(turns);
    rebuild_running(&mut tv, "default", &[], true);
    assert_eq!(count(&mut tv, read(1, Move::Running)), (1, first("a1")));
    assert_eq!(count(&mut tv, read(2, Move::Running)), (0, None));
    rebuild_opening(&mut tv);
    assert_eq!(count(&mut tv, read(1, Move::Running)), (2, first("a1")), "the running turn's prompt is not in the file: a2 ended");
}

#[test]
fn a_task_notification_the_mode_hides_still_parts_the_replies_either_side() {
    let notified = TurnKind::TaskNotification { text: "done".into(), status: None, summary: None };
    let mut tv = opened(vec![at(1, user("u1", "go")), written("a1", &[2]), at(3, turn("n1", notified)), written("a2", &[4])]);
    let sources = |tv: &mut TranscriptView, running| rebuild_with(tv, "conversation", &[], None, (running, false), None);
    sources(&mut tv, true);
    assert_eq!(keys(&tv), ["turn:u1", "turn:a1", "turn:a2"], "Conversation draws no notification");
    assert_eq!(count(&mut tv, read(1, Move::Running)), (1, first("a1")), "the ended reply stays counted while the next runs");
    sources(&mut tv, false);
    assert_eq!(count(&mut tv, read(1, Move::Ended)), (2, first("a1")));
    assert_eq!(count(&mut tv, read(2, Move::Ended)), (1, first("a2")));
}

#[test]
fn an_unread_session_whose_new_turn_the_mode_hides_still_counts_one() {
    let mut tv = opened(vec![
        at(1, user("u1", "go")),
        written("a1", &[2]),
        at(3, user("u2", "on")),
        at(4, turn("s1", TurnKind::System { text: "Context low.".into() })),
    ]);
    rebuild(&mut tv, "conversation", &[]);
    assert_eq!(count(&mut tv, read(2, Move::Ended)), (1, first("a1")), "the badge agrees with the sidebar's dot");
    assert_eq!(count(&mut tv, read(2, Move::Running)), (0, None));
}

#[test]
fn a_view_is_at_its_end_only_once_its_own_landing_settles() {
    let mut tv = opened(vec![user("u1", "go"), reply("a1", vec![text("x")])]);
    let before = tv.landing();
    assert!(tv.scroll.at_bottom() && !tv.at_end(), "the scroll's last word is the session's before");
    assert!(!tv.settle(before), "a view that has not landed settles on nothing");
    tv.take_landing();
    assert!(!tv.at_end(), "landed, and Rune has not said where");
    assert!(!tv.settle(before), "the last landing's mark says nothing of this one");
    tv.scroll.bottom(false);
    assert!(tv.settle(tv.landing()) && !tv.at_end(), "scrolled up");
    tv.scroll.bottom(true);
    assert!(tv.at_end());
    assert!(!tv.settle(tv.landing()), "once");
    let last = tv.landing();
    tv.jump_to("u1".into());
    tv.take_landing();
    assert!(!tv.at_end() && !tv.settle(last), "a jump lands anew");
    assert!(tv.settle(tv.landing()) && tv.at_end());
    let last = tv.landing();
    tv.opening(2, sid(1), true);
    assert!(!tv.at_end() && !tv.settle(last), "a new view starts over");
}

#[test]
fn a_reconnect_reopening_the_view_keeps_the_readers_place() {
    let mut tv = TranscriptView::default();
    switch_to(&mut tv, 1, 1, long("a"));
    scrolled_to(&mut tv, 5, 12.0);
    assert!(tv.opened(1, transcript(1, long("a"))));
    assert_eq!(tv.land, Some(Land::Keep { key: "turn:aa2".into(), turn: 5, at: 12.0 }));
    rebuild(&mut tv, "default", &[]);
    tv.take_landing();
    tv.scroll.bottom(true);
    assert!(tv.opened(1, transcript(1, long("a"))));
    assert_eq!(tv.land, Some(Land::Bottom), "at the bottom it stays pinned there");
}
