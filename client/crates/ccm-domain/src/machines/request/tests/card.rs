use super::*;
use crate::backend::request::{Answer, RequestAnswer};

const T: u64 = 1_000;
const READY: u64 = T + ARRIVAL_DWELL_MS;

fn fresh(card: &RequestCard) -> CardState {
    let mut s = CardState::new(card);
    s.shown_at = Some(T);
    s
}

fn key(card: &RequestCard, s: &mut CardState, k: CardKey) -> CardStep {
    step_card(card, s, &CardInput::Key(k), READY)
}

fn boxed(text: &str) -> CardInput {
    CardInput::Box { text: text.into() }
}

fn one(key: &str, chosen: &[&str], typed: Option<&str>) -> (String, Answer) {
    (key.into(), Answer { chosen: chosen.iter().map(|c| (*c).into()).collect(), typed: typed.map(Into::into) })
}

#[test]
fn nothing_sends_before_the_dwell_ends_but_the_highlight_moves() {
    let card = claude_q("r", &[("Pick", &["A", "B"], false)]);
    let mut s = CardState::new(&card);
    assert_eq!(step_card(&card, &mut s, &CardInput::Key(CardKey::Enter), u64::MAX), CardStep::handled(), "never shown: nothing sends");
    s.shown_at = Some(T);
    for input in [CardInput::Key(CardKey::Enter), CardInput::Digit(1), CardInput::Click(0), boxed("mine")] {
        let step = step_card(&card, &mut s, &input, READY - 1);
        assert_eq!(step.answer, None, "{input:?} inside the dwell");
    }
    assert!(step_card(&card, &mut s, &CardInput::Key(CardKey::Down), T).handled);
    assert_eq!(s.highlight, 1, "arrows move during the dwell");
    let step = key(&card, &mut s, CardKey::Enter);
    assert_eq!(step.answer, Some(RequestAnswer::Answers { answers: vec![one("Pick", &["B"], None)] }));
    assert!(s.sending);
    assert_eq!(key(&card, &mut s, CardKey::Enter), CardStep::handled(), "single flight: input waits for the outcome");
}

#[test]
fn a_digit_naming_no_row_is_ignored() {
    let card = claude_q("r", &[("Pick", &["A", "B"], false)]);
    let mut s = fresh(&card);
    for n in [0, 3, 9] {
        assert_eq!(step_card(&card, &mut s, &CardInput::Digit(n), READY), CardStep::handled());
    }
    assert!(!s.sending);
    assert!(step_card(&card, &mut s, &CardInput::Digit(2), READY).answer.is_some());
    // The own-answer row has no number, even while it holds a kept answer.
    let card = claude_q("r", &[("One", &["A"], false), ("Two", &["C"], false)]);
    let mut s = fresh(&card);
    step_card(&card, &mut s, &boxed("mine"), READY);
    key(&card, &mut s, CardKey::Left);
    assert_eq!(step_card(&card, &mut s, &CardInput::Digit(2), READY), CardStep::handled());
    assert_eq!((s.part, s.answers[0].as_ref().map(|a| a.chosen.len())), (0, Some(0)), "part one keeps its typed answer");
}

#[test]
fn a_default_deny_permission_starts_on_deny_and_refuses_a_bare_one() {
    let card = claude_perm("p", true);
    let mut s = fresh(&card);
    assert_eq!(s.highlight, 1);
    assert_eq!(step_card(&card, &mut s, &CardInput::Digit(1), READY).refusal.as_deref(), Some(REFUSE_ALLOW));
    let deny = RequestAnswer::Permit { option: CLAUDE_DENY.into(), reason: None };
    assert_eq!(key(&card, &mut s.clone(), CardKey::Enter).answer, Some(deny.clone()));
    assert_eq!(step_card(&card, &mut s.clone(), &CardInput::Digit(2), READY).answer, Some(deny));
    key(&card, &mut s, CardKey::Up);
    assert_eq!(key(&card, &mut s, CardKey::Enter).answer, Some(RequestAnswer::Permit { option: CLAUDE_ALLOW.into(), reason: None }));
    let mut plain = fresh(&claude_perm("q", false));
    assert_eq!(plain.highlight, 0);
    let allowed = step_card(&claude_perm("q", false), &mut plain, &CardInput::Digit(1), READY).answer;
    assert_eq!(allowed, Some(RequestAnswer::Permit { option: CLAUDE_ALLOW.into(), reason: None }));
}

#[test]
fn box_text_denies_with_that_reason_only_where_the_cli_takes_words() {
    let claude = claude_perm("p", false);
    let mut s = fresh(&claude);
    let step = step_card(&claude, &mut s, &boxed("  use a temp dir "), READY);
    assert_eq!(step.answer, Some(RequestAnswer::Permit { option: CLAUDE_DENY.into(), reason: Some("use a temp dir".into()) }));
    let codex = codex_permission("c", RawCodexApproval { tool: "exec_command".into(), ..RawCodexApproval::default() }, None);
    for card in [agy_perm("a"), codex] {
        let mut s = fresh(&card);
        s.early_draft = true;
        let step = step_card(&card, &mut s, &boxed("use a temp dir"), READY);
        assert_eq!(step.answer, None, "{:?}: no silent deny", card.source);
        assert!(!step.clear_box, "the words stay in the box");
        let line = step.refusal.unwrap_or_default();
        assert!(line.contains("takes no words") && !line.contains("Enter again"), "{line}");
        assert!(!s.confirming, "no early-draft confirm that would send the words next time");
        let digit = step_card(&card, &mut s, &CardInput::Digit(1), READY);
        assert!(digit.answer.is_some(), "a number still picks its row");
    }
}

#[test]
fn parts_are_answered_one_by_one_and_sent_together() {
    let card = claude_q("r", &[("One", &["A", "B"], false), ("Two", &["C", "D"], false)]);
    let mut s = fresh(&card);
    assert_eq!(step_card(&card, &mut s, &CardInput::Digit(2), READY).answer, None);
    assert_eq!((s.part, s.highlight), (1, 0));
    key(&card, &mut s, CardKey::Left);
    assert_eq!((s.part, s.highlight), (0, 1), "back on a part, its choice is highlighted");
    key(&card, &mut s, CardKey::Right);
    let step = step_card(&card, &mut s, &boxed("mine"), READY);
    assert!(!step.clear_box, "the last part's text stays in the box until the answer goes through");
    assert_eq!(step.answer, Some(RequestAnswer::Answers { answers: vec![one("One", &["B"], None), one("Two", &[], Some("mine"))] }));
}

#[test]
fn answering_the_last_part_first_goes_back_to_the_unanswered_one() {
    let card = claude_q("r", &[("One", &["A"], false), ("Two", &["C"], false)]);
    let mut s = fresh(&card);
    key(&card, &mut s, CardKey::Right);
    assert_eq!(key(&card, &mut s, CardKey::Enter).answer, None);
    assert_eq!(s.part, 0);
    assert_eq!(key(&card, &mut s, CardKey::Enter).answer, None, "answering an earlier part moves on to review");
    assert_eq!((s.part, s.highlight), (1, 0));
    assert!(key(&card, &mut s, CardKey::Enter).answer.is_some());
}

#[test]
fn an_own_answer_for_an_earlier_part_leaves_the_box_and_is_kept() {
    let card = claude_q("r", &[("One", &["A"], false), ("Two", &["C"], false)]);
    let mut s = fresh(&card);
    let step = step_card(&card, &mut s, &boxed("typed one"), READY);
    assert!(step.clear_box && step.answer.is_none());
    assert_eq!(s.kept_typed(&card), ["typed one"]);
    key(&card, &mut s, CardKey::Left);
    assert_eq!(s.highlight, 1, "the own-answer row is highlighted");
    key(&card, &mut s, CardKey::Enter);
    assert_eq!(s.part, 1, "Enter on the own-answer row takes the kept text");
    assert_eq!(s.kept_typed(&card), ["typed one"]);
}

#[test]
fn a_multi_select_ticks_then_sends_its_ticks_in_option_order() {
    let card = claude_q("r", &[("Pick", &["A", "B", "C"], true)]);
    let mut s = fresh(&card);
    key(&card, &mut s, CardKey::Down);
    key(&card, &mut s, CardKey::Down);
    key(&card, &mut s, CardKey::Space);
    step_card(&card, &mut s, &CardInput::Click(0), READY);
    assert_eq!(s.picks[0], [0, 2]);
    assert_eq!(
        key(&card, &mut s.clone(), CardKey::Enter).answer,
        Some(RequestAnswer::Answers { answers: vec![one("Pick", &["A", "C"], None)] })
    );
    let with_text = step_card(&card, &mut s, &boxed("D"), READY).answer;
    assert_eq!(with_text, Some(RequestAnswer::Answers { answers: vec![one("Pick", &["A", "C"], Some("D"))] }));
    let mut none = fresh(&card);
    key(&card, &mut none, CardKey::Down);
    let single = key(&card, &mut none, CardKey::Enter).answer;
    assert_eq!(single, Some(RequestAnswer::Answers { answers: vec![one("Pick", &["B"], None)] }), "no ticks: Enter takes the highlight");
}

#[test]
fn a_multi_selects_kept_own_answer_goes_with_its_ticks() {
    let card = claude_q("r", &[("One", &["A", "B"], true), ("Two", &["C"], false)]);
    let mut s = fresh(&card);
    step_card(&card, &mut s, &boxed("mine"), READY);
    key(&card, &mut s, CardKey::Left);
    assert_eq!(s.highlight, 2, "back on the own-answer row");
    key(&card, &mut s, CardKey::Up);
    key(&card, &mut s, CardKey::Space);
    assert_eq!(key(&card, &mut s, CardKey::Enter).answer, None);
    let sent = key(&card, &mut s, CardKey::Enter).answer;
    let expected = vec![one("One", &["B"], Some("mine")), one("Two", &["C"], None)];
    assert_eq!(sent, Some(RequestAnswer::Answers { answers: expected }));
}

#[test]
fn an_early_draft_is_refused_once_then_confirmed() {
    let card = claude_q("r", &[("Pick", &["A"], false)]);
    let mut s = fresh(&card);
    s.early_draft = true;
    let step = step_card(&card, &mut s, &boxed("half typed"), READY);
    assert_eq!(step.refusal, Some(early_draft_line(&card)));
    assert!(step.answer.is_none() && s.confirming);
    assert!(step_card(&card, &mut s, &boxed("half typed"), READY).answer.is_some());
    let mut emptied = fresh(&card);
    emptied.early_draft = true;
    emptied.box_edited("  ");
    assert!(step_card(&card, &mut emptied, &boxed("new"), READY).answer.is_some(), "emptying the box ends the early draft");
}

#[test]
fn an_interaction_takes_only_its_options() {
    let card = agy_interaction("i", &["yes", "no"]);
    let mut s = fresh(&card);
    assert_eq!(step_card(&card, &mut s, &boxed("maybe"), READY).refusal.as_deref(), Some(REFUSE_TYPED));
    key(&card, &mut s, CardKey::Down);
    key(&card, &mut s, CardKey::Down);
    assert_eq!(s.highlight, 1, "no own-answer row");
    assert_eq!(key(&card, &mut s, CardKey::Left), CardStep::passed(), "one question: ← is not the card's");
    let step = key(&card, &mut s, CardKey::Enter);
    assert_eq!(step.answer, Some(RequestAnswer::Answers { answers: vec![one("interaction_7", &["no"], None)] }));
}

#[test]
fn the_early_draft_and_failure_lines_say_tauris_words_with_the_askers_name() {
    assert_eq!(
        early_draft_line(&claude_perm("p", false)),
        "Claude asked for permission while you were typing. Enter again denies the call with your text, or Shift+Tab to choose on the card and keep it."
    );
    assert_eq!(
        early_draft_line(&claude_q("q", &[("One", &["A"], false)])),
        "Claude asked while you were typing. Enter again answers with your text, or Shift+Tab to choose on the card and keep it."
    );
    assert!(early_draft_line(&agy_perm("a")).starts_with("Antigravity asked for permission while you were typing."));
    assert_eq!(
        send_failure_line("Antigravity", Some("Not waiting on request 7")),
        "Your answer wasn't sent: Antigravity is no longer waiting for it. It's still in the box."
    );
    assert_eq!(send_failure_line("Claude", Some("boom")), "Your answer wasn't sent. It's still in the box.");
}
