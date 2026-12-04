//! Antigravity through the pane: an `interaction_` choice and a `qN`/`qN_other` form answered end to end (the
//! `Answer` the box sends and the wire payload the driver writes for it), a turn agy ends on `end_turn` over an
//! upstream error drawn as a failed reply, a steer counted on the activity row, background work after the turn, and an
//! agy older than 1.5 holding a mid-turn prompt in the queue until its turn ends.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_core::fake::hooks::STREAM;
use ccm_core::fake::{Beat, DriverScript, Reply};
use ccm_domain::backend::chat::{ChatCommand, TurnFailure};
use ccm_domain::backend::request::{Answer, RequestAnswer, RequestCard};
use ccm_domain::machines::request::{AnswerPayload, FormValue, payload};
use ccm_ui::State;
use rune::{Key, Mods, Runtime};

use super::{answer_sent, scenario, text_of, until};
use super::{enter, hosted, past_dwell, sends, settled, show};
use crate::session_rows::ns;
use crate::support::{SHIFT, data, elements, press, runtime_on, settle, sid, type_text};

/// The card on screen, as the driver will encode the answer against it.
fn head_card(rt: &Runtime<State>) -> RequestCard {
    let Some(card) = rt.state.chat().and_then(|c| c.lock.head().map(|(card, _)| card.clone())) else { panic!("no card") };
    card
}

fn digit(rt: &mut Runtime<State>, n: char) {
    press(rt, Key::Text(n.to_string()), Mods::default());
}

fn chose(values: &[&str]) -> Answer {
    Answer { chosen: values.iter().map(|v| (*v).to_owned()).collect(), typed: None }
}

#[test]
fn an_interaction_choice_goes_out_as_the_option_agy_selected() {
    let backend = scenario("agy-interaction-question");
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(&ns(0x601)));
    past_dwell(&backend, &mut rt);
    let card = head_card(&rt);
    press(&mut rt, Key::Down, Mods::default());
    press(&mut rt, Key::Down, Mods::default());
    enter(&mut rt);
    let solid = RequestAnswer::Answers { answers: vec![("interaction_choose_framework".to_owned(), chose(&["opt_solid"]))] };
    assert_eq!(answer_sent(&backend), Some(solid.clone()), "↓↓ then Enter from the box");
    assert_eq!(payload(&card, &solid), Ok(AnswerPayload::AgySelected { option: "opt_solid".into() }));
    assert!(sends(&backend).is_empty());
}

#[test]
fn a_form_goes_out_with_each_write_in_under_its_other_field() {
    let backend = scenario("agy-elicitation-form");
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(&ns(0x701)));
    past_dwell(&backend, &mut rt);
    let card = head_card(&rt);
    // q1 written in from the box, q2 ticked on the focused card, q10 picked by its number.
    type_text(&mut rt, "canary");
    enter(&mut rt);
    press(&mut rt, Key::Tab, SHIFT);
    digit(&mut rt, '3');
    digit(&mut rt, '1');
    enter(&mut rt);
    assert_eq!(answer_sent(&backend), None, "two parts of three");
    digit(&mut rt, '2');
    let answers = [
        ("q1".to_owned(), Answer { chosen: Vec::new(), typed: Some("canary".into()) }),
        ("q2".to_owned(), chose(&["smoke test", "lint"])),
        ("q10".to_owned(), chose(&["team lead"])),
    ];
    let Some(sent) = answer_sent(&backend) else { panic!("the form went out") };
    let RequestAnswer::Answers { answers: got } = &sent else { panic!("{sent:?}") };
    let order = |a: &Answer| {
        let mut chosen = a.chosen.clone();
        chosen.sort();
        (chosen, a.typed.clone())
    };
    let keys: Vec<_> = got.iter().map(|(k, a)| (k.clone(), order(a))).collect();
    assert_eq!(keys, answers.iter().map(|(k, a)| (k.clone(), order(a))).collect::<Vec<_>>());
    let content = vec![
        ("q1_other".to_owned(), FormValue::Text("canary".into())),
        ("q2".to_owned(), FormValue::List(vec!["lint".into(), "smoke test".into()])),
        ("q10".to_owned(), FormValue::Text("team lead".into())),
    ];
    assert_eq!(payload(&card, &sent), Ok(AnswerPayload::AgyFormAccept { content }), "ticks in option order, write-in as _other");
    assert!(sends(&backend).is_empty(), "the write-in went to the card, not out as a prompt");
}

#[test]
fn a_turn_agy_ends_on_end_turn_over_an_upstream_error_shows_a_failed_reply() {
    let mut d = data("error-states");
    let id = sid(&ns(0x904));
    let failure = TurnFailure {
        kind: "unknown".into(),
        status: None,
        message: "The model's API returned an error.".into(),
        resets_at: None,
        action_url: None,
        prompts: Vec::new(),
        texts: Vec::new(),
        stop_reason: Some("end_turn".into()),
        limit: None,
    };
    let reply = Reply::new(vec![Beat::thinking("Let me start on that."), Beat::Fail(failure)]);
    d.scripts.insert(id.clone(), DriverScript::agy(vec![reply]));
    let backend = Arc::new(FakeBackend::from_data(d));
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &id);
    settle(&mut rt);
    assert_eq!(elements(&rt).text_in("chat-notice", "text"), Some("This reply failed."));
    assert_eq!(text_of(&rt, "notice-detail").as_deref(), Some("The model's API returned an error."));
    assert!(elements(&rt).has("notice-retry") && elements(&rt).has("notice-dismiss"));
}

#[test]
fn a_prompt_sent_while_agy_replies_steers_in_and_the_activity_row_counts_it() {
    let backend = scenario("agy-streaming");
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = hosted(&rt);
    show(&mut rt, &id);
    assert!(rt.state.chat_steers(), "agy 1.5 takes a prompt mid-turn");
    assert_eq!(elements(&rt).label("chat-action"), Some("Stop (Esc)"));
    type_text(&mut rt, "Also cover the edge cases.");
    assert_eq!(elements(&rt).label("chat-action"), Some("Steer (Enter)"));
    enter(&mut rt);
    assert_eq!(sends(&backend), ["Also cover the edge cases."]);
    until(&mut rt, "the steer is taken", |rt| rt.state.chat_steered().is_some());
    settle(&mut rt);
    assert_eq!(text_of(&rt, "activity-steered").as_deref(), Some(" · 1 message steered in"));
    assert!(rt.state.chat_queued().is_empty(), "a steered prompt waits in no queue");
}

#[test]
fn background_work_after_an_agy_turn_shows_on_the_activity_row_until_it_ends() {
    let backend = scenario("agy-detached");
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = sid(&ns(0xe01));
    show(&mut rt, &id);
    settle(&mut rt);
    let phrase = |rt: &Runtime<State>| text_of(rt, "activity-phrase");
    assert_eq!(phrase(&rt).as_deref(), Some("Antigravity is working in the background"));
    assert!(rt.state.chat().is_some_and(|c| !c.busy()), "the turn itself has ended");
    backend.hooks().release(&id, "detached");
    settled(&backend, &mut rt, &id);
    until(&mut rt, "the background work's end", |rt| phrase(rt).as_deref() != Some("Antigravity is working in the background"));
}

#[test]
fn an_old_agy_holds_a_prompt_sent_mid_turn_in_the_queue_until_its_turn_ends() {
    let backend = scenario("agy-old");
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = sid(&ns(0xe11));
    show(&mut rt, &id);
    assert!(!rt.state.chat_steers(), "agy 1.4.9 cannot be steered");
    type_text(&mut rt, "Then update the docs.");
    assert_eq!(elements(&rt).label("chat-action"), Some("Queue (Enter)"));
    enter(&mut rt);
    settle(&mut rt);
    let queued: Vec<String> = rt.state.chat_queued().into_iter().map(|q| q.text).collect();
    assert_eq!(queued, ["Then update the docs."], "held in the tray");
    assert!(rt.state.chat_steered().is_none());
    assert_eq!(rt.state.chat().map(|c| c.withdrawable().len()), Some(1), "the held prompt is ↑'s to take back");
    backend.hooks().release(&id, STREAM);
    settled(&backend, &mut rt, &id);
    settle(&mut rt);
    assert!(rt.state.chat_queued().is_empty(), "its own turn took it");
    let prompts = rt.state.transcript().map(|t| {
        t.turns.iter().any(
            |turn| matches!(&turn.kind, ccm_domain::backend::transcript::TurnKind::User { text, .. } if text == "Then update the docs."),
        )
    });
    assert_eq!(prompts, Some(true), "its turn is in the file");
}

#[test]
fn up_in_an_empty_box_takes_back_the_prompt_an_old_agy_holds() {
    let backend = scenario("agy-old");
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = sid(&ns(0xe11));
    show(&mut rt, &id);
    type_text(&mut rt, "Then update the docs.");
    enter(&mut rt);
    settle(&mut rt);
    press(&mut rt, Key::Up, Mods::default());
    settle(&mut rt);
    let withdraws = super::count(&backend, |c| matches!(c, ChatCommand::Withdraw { .. }));
    assert_eq!(withdraws, 1, "↑ asks the held prompt back, not recall");
    assert_eq!(super::box_text(&rt), "Then update the docs.");
    assert!(rt.state.chat_queued().is_empty());
}
