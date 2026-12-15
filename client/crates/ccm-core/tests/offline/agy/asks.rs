//! Permissions and forms agy recorded, through the driver over `ccm-replay`: the card each becomes and the reply each
//! answer writes to agy's stdin. The shapes no recording holds (an `interaction_` question, a ten-question form) are
//! the translator's (`translate.rs`) and the domain builders'.

use ccm_core::driver::DriverInput;
use ccm_domain::backend::chat::{ChatEvent, RunState};
use ccm_domain::backend::request::{Answer, RequestAnswer, RequestBody, RequestCard, RequestSource};
use serde_json::{Value, json};

use super::Run;

fn card(run: &mut Run) -> RequestCard {
    let ChatEvent::Request { card } = run.until("a card", |e| matches!(e, ChatEvent::Request { .. })) else { panic!() };
    run.until("RequiresAction", |e| matches!(e, ChatEvent::Run { run: RunState::RequiresAction }));
    card
}

/// The reply the driver wrote to agy's request `id` (agy numbers its own as strings).
fn reply(run: &Run, id: &str) -> Value {
    let is_reply = |l: &Value| l["id"] == id && l.get("method").is_none();
    let written = run.written_until("the reply", is_reply);
    written.into_iter().find(is_reply).unwrap_or_default()
}

/// The recorded `run_command` permission, asked in `acp-session`'s second turn.
fn permission(run: &mut Run) -> RequestCard {
    run.prompt("p1", "reply ok", false);
    run.turn_ended();
    run.prompt("p2", "echo hi", false);
    card(run)
}

#[test]
fn a_permission_is_answered_with_the_option_picked_and_a_dismissal_with_reject_once() {
    for (answer, option) in [
        (RequestAnswer::Permit { option: "allow".into(), reason: None }, "allow"),
        (RequestAnswer::Dismiss { reason: None, interrupt: false }, "deny"),
    ] {
        let mut run = Run::start();
        let card = permission(&mut run);
        assert_eq!((card.source, card.id.as_str()), (RequestSource::AgyPermission, "1"));
        let RequestBody::Permission(permission) = &card.body else { panic!("{card:?}") };
        assert_eq!((permission.tool.as_str(), permission.summary.as_str()), ("run_command", "echo hi"));
        run.input(DriverInput::Answer { card, answer });
        assert_eq!(reply(&run, "1")["result"], json!({"outcome": {"outcome": "selected", "optionId": option}}));
        run.close();
    }
}

#[test]
fn a_forms_answers_reach_their_keys() {
    let mut run = Run::replay("acp-elicitation", &[]);
    run.prompt("p1", "ask two questions", false);
    let card = card(&mut run);
    assert_eq!(card.source, RequestSource::AgyForm);
    let RequestBody::Questions { questions } = &card.body else { panic!("{card:?}") };
    assert_eq!(questions.iter().map(|q| q.key.as_str()).collect::<Vec<_>>(), ["q1", "q2"]);
    let id = card.id.clone();
    let answers = vec![
        ("q1".to_string(), Answer { chosen: vec!["2".into()], typed: None }),
        ("q2".to_string(), Answer { chosen: Vec::new(), typed: Some("mango".into()) }),
    ];
    run.input(DriverInput::Answer { card, answer: RequestAnswer::Answers { answers } });
    run.until("settled", |e| matches!(e, ChatEvent::RequestSettled { request, ok: true, .. } if *request == id));
    run.turn_ended();
    assert_eq!(reply(&run, "1")["result"], json!({"action": "accept", "content": {"q1": "2", "q2_other": "mango"}}));
    run.close();
}

#[test]
fn stop_over_an_open_card_cancels_it_before_the_turn_ends() {
    let mut run = Run::replay("acp-elicitation", &[]);
    run.prompt("p1", "ask two questions", false);
    let card = card(&mut run);
    run.input(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false });
    run.until("RequestCancelled", |e| matches!(e, ChatEvent::RequestCancelled { request } if *request == card.id));
    run.turn_ended();
    run.written_until("the cancel", |l| l["method"] == "session/cancel" && l.get("id").is_none());
    assert_eq!(reply(&run, "1")["result"], json!({"action": "cancel"}), "the form is answered as cancelled");
    run.close();
}
