use super::*;
use crate::backend::request::RequestAnswer;

fn settled(lock: &mut RequestLock, id: &str, ok: bool) -> LockStep {
    lock.step(LockInput::Settled { request: id.into(), ok, error: (!ok).then(|| "boom".into()) })
}

#[test]
fn the_composers_enter_never_becomes_a_prompt_while_a_card_pends_or_an_answer_flies() {
    let mut lock = RequestLock::new();
    assert_eq!(lock.composer_enter("hi", false, 0), ComposerEnter::Prompt);
    lock.step(LockInput::Arrived(claude_perm("p", false)));
    assert!(matches!(lock.composer_enter("hi", false, 0), ComposerEnter::Card(LockStep { ref effects, .. }) if effects.is_empty()));
    let ready = shown(&mut lock, 10);
    let ComposerEnter::Card(first) = lock.composer_enter("", false, ready) else { panic!("the card takes Enter") };
    assert_eq!(answers(&first).len(), 1, "Enter on an empty box takes the highlighted row");
    assert_eq!(lock.composer_enter("", false, ready + 1), ComposerEnter::Swallowed, "the second Enter of a double Enter");
    assert_eq!(lock.composer_enter("x", true, ready + 2), ComposerEnter::Swallowed);
    settled(&mut lock, "p", true);
    assert_eq!(lock.composer_enter("", false, ready + 3), ComposerEnter::Prompt);
}

#[test]
fn a_held_enter_is_swallowed() {
    let mut lock = RequestLock::new();
    lock.step(LockInput::Arrived(claude_perm("p", false)));
    let ready = shown(&mut lock, 0);
    let held = lock.step(LockInput::Key { key: CardKey::Enter, repeat: true, at_ms: ready });
    assert!(held.handled && held.effects.is_empty());
    assert_eq!(lock.composer_enter("", true, ready), ComposerEnter::Swallowed);
    assert_eq!(answers(&lock.step(LockInput::Key { key: CardKey::Enter, repeat: false, at_ms: ready })).len(), 1);
}

#[test]
fn a_held_number_picks_once_and_never_answers_the_next_part_too() {
    let mut lock = RequestLock::new();
    lock.step(LockInput::Arrived(claude_q("q", &[("One", &["A", "B"], false), ("Two", &["C", "D"], false)])));
    let ready = shown(&mut lock, 0);
    assert!(answers(&lock.step(LockInput::Digit { n: 1, repeat: false, at_ms: ready })).is_empty(), "the first part, picked");
    let held = lock.step(LockInput::Digit { n: 1, repeat: true, at_ms: ready + 30 });
    assert!(held.handled && answers(&held).is_empty(), "the held 1 picks nothing on the second part");
    assert_eq!(lock.head().map(|(_, s)| (s.part, s.answers[1].is_none())), Some((1, true)));
    assert_eq!(answers(&lock.step(LockInput::Digit { n: 2, repeat: false, at_ms: ready + 60 })).len(), 1);
}

#[test]
fn cards_queue_and_each_waits_out_its_own_dwell() {
    let mut lock = RequestLock::new();
    lock.step(LockInput::Arrived(claude_perm("a", false)));
    lock.step(LockInput::Arrived(claude_perm("b", false)));
    lock.step(LockInput::Arrived(claude_perm("a", false)));
    assert_eq!(lock.cards().count(), 2, "a repeated id is one card");
    let ready = shown(&mut lock, 0);
    lock.step(LockInput::Digit { n: 1, repeat: false, at_ms: ready });
    settled(&mut lock, "a", true);
    lock.step(LockInput::Arrived(claude_perm("a", false)));
    assert_eq!(lock.cards().map(|(c, _)| c.id.as_str()).collect::<Vec<_>>(), ["b"], "an answered id never comes back");
    assert!(answers(&lock.step(LockInput::Digit { n: 1, repeat: false, at_ms: ready })).is_empty(), "b is not shown yet");
    let ready = shown(&mut lock, ready + 5);
    assert!(answers(&lock.step(LockInput::Digit { n: 1, repeat: false, at_ms: ready - 1 })).is_empty());
    assert_eq!(answers(&lock.step(LockInput::Digit { n: 1, repeat: false, at_ms: ready })).len(), 1);
}

#[test]
fn a_failed_answer_reenables_its_card_and_keeps_the_box() {
    let mut lock = RequestLock::new();
    lock.step(LockInput::Arrived(claude_perm("p", false)));
    let ready = shown(&mut lock, 0);
    let ComposerEnter::Card(step) = lock.composer_enter("not that", false, ready) else { panic!("to the card") };
    assert_eq!(answers(&step).len(), 1);
    assert!(lock.head().is_some_and(|(_, s)| s.sending));
    let failed = settled(&mut lock, "p", false);
    assert_eq!(failed.effects, [LockEffect::Refuse(send_failure_line("Claude", Some("boom")))]);
    assert!(lock.head().is_some_and(|(_, s)| !s.sending));
    assert!(!lock.may_close_idle());
    let ComposerEnter::Card(again) = lock.composer_enter("not that", false, ready) else { panic!("to the card") };
    assert_eq!(answers(&again).len(), 1);
    assert_eq!(settled(&mut lock, "p", true).effects, [LockEffect::ClearBoxIf("not that".into())]);
    assert!(lock.may_close_idle());
    assert!(settled(&mut lock, "p", false).effects.is_empty(), "a stale outcome is ignored");
}

#[test]
fn a_card_cancelled_mid_answer_waits_for_the_outcome_before_returning_its_text() {
    let two = || claude_q("q", &[("One", &["A"], false), ("Two", &["B"], false)]);
    let failed = vec![LockEffect::Refuse(send_failure_line("Claude", Some("boom"))), LockEffect::ReturnToComposer(vec!["first".into()])];
    for (ok, back) in [(false, failed), (true, vec![])] {
        let mut lock = RequestLock::new();
        lock.step(LockInput::Arrived(two()));
        let ready = shown(&mut lock, 0);
        let taken = lock.step(LockInput::Submit { text: "first".into(), at_ms: ready });
        assert_eq!(taken.effects, [LockEffect::ClearBox]);
        assert_eq!(answers(&lock.step(LockInput::Key { key: CardKey::Enter, repeat: false, at_ms: ready })).len(), 1);
        assert!(lock.step(LockInput::Cancelled { request: "q".into() }).effects.is_empty(), "nothing returns before the outcome");
        assert!(lock.head().is_none() && !lock.may_close_idle(), "the answer is still in flight");
        assert_eq!(lock.composer_enter("", false, ready), ComposerEnter::Swallowed);
        lock.step(LockInput::Arrived(claude_perm("next", false)));
        let next_ready = shown(&mut lock, ready);
        assert!(
            answers(&lock.step(LockInput::Digit { n: 1, repeat: false, at_ms: next_ready })).is_empty(),
            "the next card waits for the outcome"
        );
        assert_eq!(lock.composer_enter("", false, next_ready), ComposerEnter::Swallowed);
        assert_eq!(settled(&mut lock, "q", ok).effects, back);
        assert_eq!(answers(&lock.step(LockInput::Digit { n: 1, repeat: false, at_ms: next_ready })).len(), 1);
        settled(&mut lock, "next", true);
        assert!(lock.may_close_idle());
    }
}

#[test]
fn a_cancelled_card_and_an_exited_host_return_their_kept_text() {
    let mut lock = RequestLock::new();
    lock.step(LockInput::Arrived(claude_q("q", &[("One", &["A"], false), ("Two", &["B"], false)])));
    lock.step(LockInput::Arrived(claude_perm("p", false)));
    let ready = shown(&mut lock, 0);
    lock.step(LockInput::Submit { text: "kept".into(), at_ms: ready });
    assert_eq!(lock.step(LockInput::Cancelled { request: "q".into() }).effects, [LockEffect::ReturnToComposer(vec!["kept".into()])]);
    assert!(lock.step(LockInput::Cancelled { request: "nope".into() }).effects.is_empty());
    lock.step(LockInput::Arrived(claude_q("r", &[("One", &["A"], false), ("Two", &["B"], false)])));
    let ready = shown(&mut lock, ready);
    lock.step(LockInput::Digit { n: 1, repeat: false, at_ms: ready });
    settled(&mut lock, "p", true);
    let ready = shown(&mut lock, ready);
    lock.step(LockInput::Submit { text: "again".into(), at_ms: ready });
    assert_eq!(lock.step(LockInput::HostExited).effects, [LockEffect::ReturnToComposer(vec!["again".into()])]);
    assert!(lock.may_close_idle());
}

#[test]
fn an_early_draft_is_read_at_the_first_showing_and_ended_by_emptying_the_box() {
    let mut lock = RequestLock::new();
    lock.step(LockInput::Arrived(claude_q("q", &[("One", &["A"], false)])));
    lock.step(LockInput::Shown { now_ms: 0, box_text: "typing".into() });
    lock.step(LockInput::Shown { now_ms: 0, box_text: String::new() });
    assert!(lock.head().is_some_and(|(_, s)| s.early_draft), "a later showing keeps it");
    let first = lock.step(LockInput::Submit { text: "typing".into(), at_ms: ARRIVAL_DWELL_MS });
    assert!(matches!(&first.effects[..], [LockEffect::Refuse(_)]));
    lock.step(LockInput::BoxEdited { text: String::new() });
    assert!(lock.head().is_some_and(|(_, s)| !s.early_draft));
    assert_eq!(answers(&lock.step(LockInput::Submit { text: "new".into(), at_ms: ARRIVAL_DWELL_MS })).len(), 1);
}

#[test]
fn a_new_host_may_reuse_an_answered_id() {
    let mut lock = RequestLock::new();
    lock.step(LockInput::Arrived(agy_perm("0")));
    let ready = shown(&mut lock, 0);
    assert_eq!(answers(&lock.step(LockInput::Digit { n: 1, repeat: false, at_ms: ready })).len(), 1);
    settled(&mut lock, "0", true);
    lock.step(LockInput::Arrived(agy_perm("0")));
    assert!(lock.head().is_none(), "the same host never asks an answered id again");
    lock.step(LockInput::HostExited);
    lock.step(LockInput::Arrived(agy_perm("0")));
    assert_eq!(lock.head().map(|(c, _)| c.id.as_str()), Some("0"), "the next host's JSON-RPC ids start over");
}

#[test]
fn a_hosts_answer_is_single_flight_and_needs_a_pending_card() {
    let mut lock = RequestLock::new();
    let allow = || RequestAnswer::Permit { option: "allow".into(), reason: None };
    let refused = |step: &LockStep, why: &str| step.effects == [LockEffect::Refuse(why.to_string())];
    assert!(refused(&lock.step(LockInput::Answer { request: "p".into(), answer: allow() }), ANSWER_UNKNOWN));
    lock.step(LockInput::Arrived(claude_perm("p", false)));
    lock.step(LockInput::Arrived(claude_perm("q", false)));
    assert_eq!(answers(&lock.step(LockInput::Answer { request: "p".into(), answer: allow() })).len(), 1, "no dwell at the host");
    assert_eq!(lock.in_flight(), Some("p"));
    assert!(refused(&lock.step(LockInput::Answer { request: "p".into(), answer: allow() }), ANSWER_IN_FLIGHT));
    assert!(refused(&lock.step(LockInput::Answer { request: "q".into(), answer: allow() }), ANSWER_IN_FLIGHT));
    settled(&mut lock, "p", false);
    assert_eq!(answers(&lock.step(LockInput::Answer { request: "p".into(), answer: allow() })).len(), 1, "a failed answer may retry");
    settled(&mut lock, "p", true);
    assert!(refused(&lock.step(LockInput::Answer { request: "p".into(), answer: allow() }), ANSWER_UNKNOWN), "answered once");
    assert!(!lock.may_close_idle(), "q still pends");
}
