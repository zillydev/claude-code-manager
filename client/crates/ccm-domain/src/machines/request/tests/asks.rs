//! Codex's open asks: what closes one, what a second one keeps, and the prompt that answers them.

use proptest::prelude::*;

use super::*;
use crate::backend::chat::{AsyncQuestion, PromptId};
use crate::backend::request::RequestBody;

fn ask(id: &str, questions: &[(&str, &[&str])]) -> OpenAsk {
    let questions = questions
        .iter()
        .map(|(title, options)| AsyncQuestion { title: (*title).into(), options: options.iter().map(|o| (*o).into()).collect() })
        .collect();
    OpenAsk { id: id.into(), questions }
}

fn color() -> OpenAsk {
    ask("a", &[("Which color?", &["Blue", "Green"])])
}

fn prompt(id: &str) -> PromptId {
    PromptId(id.into())
}

/// The questions on the card, in order, with the one on screen.
fn card(asks: &OpenAsks) -> Option<(Vec<String>, usize)> {
    let (card, state) = asks.head()?;
    let RequestBody::Questions { questions } = &card.body else { panic!("a question card") };
    Some((questions.iter().map(|q| q.text.clone()).collect(), state.part))
}

/// ✕ on the question on screen.
fn close(asks: &mut OpenAsks) -> LockStep {
    asks.on_screen().map(str::to_owned).map(|id| asks.dismiss(&id)).unwrap_or_default()
}

/// Shows the card at `t`; the first moment it takes an answer.
fn shown(asks: &mut OpenAsks, t: u64) -> u64 {
    asks.step(LockInput::Shown { now_ms: t, box_text: String::new() });
    t + ARRIVAL_DWELL_MS
}

/// The prompt an input on the card makes, if it answers.
fn says(asks: &OpenAsks, step: &LockStep) -> Option<String> {
    let (card, _) = asks.head()?;
    step.effects.iter().find_map(|e| if let LockEffect::Answer { answer, .. } = e { ask_prompt(card, answer) } else { None })
}

#[test]
fn an_option_or_typed_words_is_the_whole_prompt() {
    let mut asks = OpenAsks::default();
    asks.follow(vec![color()]);
    let at = shown(&mut asks, 0);
    let early = asks.step(LockInput::Digit { n: 2, repeat: false, at_ms: at - 1 });
    assert_eq!(says(&asks, &early), None, "no answer inside the arrival dwell");
    let picked = asks.step(LockInput::Digit { n: 2, repeat: false, at_ms: at });
    assert_eq!(says(&asks, &picked).as_deref(), Some("Green"));
    asks.unsent();
    let ComposerEnter::Card(typed) = asks.composer_enter(" teal, please ", false, at) else { panic!("the card takes Enter") };
    assert_eq!(says(&asks, &typed).as_deref(), Some("teal, please"));
}

#[test]
fn several_questions_go_as_one_prompt_each_answer_under_its_question() {
    let mut asks = OpenAsks::default();
    asks.follow(vec![ask("a", &[("Which color?", &["Blue", "Green"]), ("Which size?\nIn em.", &[])])]);
    let at = shown(&mut asks, 0);
    let first = asks.step(LockInput::Digit { n: 1, repeat: false, at_ms: at });
    assert_eq!((says(&asks, &first), card(&asks).map(|c| c.1)), (None, Some(1)), "the second question comes up");
    let last = asks.step(LockInput::Submit { text: "2".into(), at_ms: at });
    assert_eq!(says(&asks, &last).as_deref(), Some("> Which color?\nBlue\n\n> Which size?\n> In em.\n2"));
}

#[test]
fn any_prompt_closes_it_and_one_that_comes_back_opens_it_again() {
    let mut asks = OpenAsks::default();
    asks.follow(vec![color()]);
    asks.sent(&prompt("p"));
    assert_eq!(card(&asks), None);
    asks.follow(vec![color()]);
    assert_eq!(card(&asks), None, "the transcript has yet to show the prompt");
    asks.returned(&prompt("other"));
    assert_eq!(card(&asks), None);
    asks.returned(&prompt("p"));
    assert_eq!(card(&asks), Some((vec!["Which color?".into()], 0)));
    asks.follow(Vec::new());
    assert_eq!(card(&asks), None, "a prompt followed it in the transcript");
}

#[test]
fn a_later_ask_comes_first_and_the_earlier_one_keeps_what_was_given() {
    let mut asks = OpenAsks::default();
    let two = ask("a", &[("One?", &["x"]), ("Two?", &["y"])]);
    asks.follow(vec![two.clone()]);
    let at = shown(&mut asks, 0);
    asks.step(LockInput::Submit { text: "mine".into(), at_ms: at });
    asks.follow(vec![ask("b", &[("Three?", &["z"])]), two]);
    assert_eq!(card(&asks), Some((vec!["Three?".into(), "One?".into(), "Two?".into()], 0)));
    assert!(asks.head().is_some_and(|(_, s)| s.typed[1].as_deref() == Some("mine") && s.shown_at.is_none()), "shown afresh");

    assert_eq!(close(&mut asks), LockStep::default(), "nothing was typed for the ask on screen");
    assert_eq!(card(&asks), Some((vec!["One?".into(), "Two?".into()], 0)));
    assert_eq!(close(&mut asks).effects, [LockEffect::ReturnToComposer(vec!["mine".into()])], "typed words are never lost");
    assert_eq!(card(&asks), None);
}

#[test]
fn an_answer_on_its_way_gives_none_of_its_words_back() {
    let mut asks = OpenAsks::default();
    asks.follow(vec![ask("a", &[("One?", &["x"]), ("Two?", &["y"])])]);
    let at = shown(&mut asks, 0);
    asks.step(LockInput::Submit { text: "mine".into(), at_ms: at });
    let last = asks.step(LockInput::Digit { n: 1, repeat: false, at_ms: at });
    assert!(says(&asks, &last).is_some());
    assert_eq!(asks.sent(&prompt("p")), LockStep::default());
}

#[test]
fn an_ask_of_blank_questions_opens_no_card() {
    let mut asks = OpenAsks::default();
    asks.follow(vec![ask("a", &[(" ", &["x"])]), ask("b", &[])]);
    assert_eq!(card(&asks), None);
}

#[derive(Clone, Debug)]
enum Op {
    Ask,
    /// A prompt sent, by number.
    Send(u8),
    Return(u8),
    Dismiss,
    /// The transcript shows a prompt after every ask so far.
    Land,
    Submit,
}

fn ops() -> impl Strategy<Value = Vec<Op>> {
    let op = prop_oneof![
        3 => Just(Op::Ask),
        2 => (0u8..3).prop_map(Op::Send),
        1 => (0u8..3).prop_map(Op::Return),
        1 => Just(Op::Dismiss),
        1 => Just(Op::Land),
        2 => Just(Op::Submit),
    ];
    prop::collection::vec(op, 0..30)
}

proptest! {
    /// An ask is on the card exactly while no prompt answered it, the user has not closed it and none followed it.
    #[test]
    fn an_ask_is_shown_exactly_while_it_is_open(ops in ops()) {
        let mut asks = OpenAsks::default();
        // Newest first: each ask's id and what closed it (a prompt's number, or 255 for the user).
        let mut model: Vec<(String, Option<u8>)> = Vec::new();
        let made = |m: &[(String, Option<u8>)]| m.iter().map(|(id, _)| ask(id, &[(id.as_str(), &["x", "y"])])).collect::<Vec<_>>();
        for (n, op) in ops.into_iter().enumerate() {
            match op {
                Op::Ask => {
                    model.insert(0, (format!("ask{n}"), None));
                    asks.follow(made(&model));
                }
                Op::Send(p) => {
                    model.iter_mut().for_each(|(_, by)| *by = by.or(Some(p)));
                    asks.sent(&prompt(&p.to_string()));
                }
                Op::Return(p) => {
                    model.iter_mut().for_each(|(_, by)| *by = by.filter(|by| *by != p));
                    asks.returned(&prompt(&p.to_string()));
                }
                Op::Dismiss => {
                    let on = card(&asks).map(|(all, part)| all[part].clone());
                    model.iter_mut().filter(|(id, _)| Some(id) == on.as_ref()).for_each(|(_, by)| *by = Some(255));
                    close(&mut asks);
                }
                Op::Land => {
                    model.clear();
                    asks.follow(Vec::new());
                }
                Op::Submit => {
                    let at = shown(&mut asks, n as u64 * 10_000);
                    asks.step(LockInput::Submit { text: "words".into(), at_ms: at });
                    asks.unsent();
                }
            }
            let open: Vec<String> = model.iter().filter(|(_, by)| by.is_none()).map(|(id, _)| id.clone()).collect();
            prop_assert!(model.iter().all(|(id, by)| asks.is_closed(id) == by.is_some()));
            prop_assert_eq!(card(&asks).map(|c| c.0).unwrap_or_default(), open);
            prop_assert!(asks.head().is_none_or(|(_, s)| !s.sending), "an unsent answer never strands the card");
        }
    }
}
