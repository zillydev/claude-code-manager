//! `AgyDriver` over `ccm-replay` playing `tests/fixtures/agy-wire/acp-elicitation.jsonl`: the settings the recording
//! made and this client does not are skipped, and its elicitation card waits for the answer.

use ccm_domain::backend::chat::ChatEvent;
use ccm_domain::backend::request::RequestAnswer;

use super::Run;

#[test]
fn a_recorded_elicitation_is_a_card_the_turn_waits_on() {
    let mut run = Run::replay("acp-elicitation", &[]);
    run.prompt("p1", "whatever the test says", false);
    let ChatEvent::Request { card } = run.until("the elicitation", |e| matches!(e, ChatEvent::Request { .. })) else { unreachable!() };
    assert_eq!(run.count(|e| matches!(e, ChatEvent::TurnEnded { .. })), 0, "the turn waits on the card");
    run.input(ccm_core::driver::DriverInput::Answer { card, answer: RequestAnswer::Dismiss { reason: None, interrupt: false } });
    let ended = run.turn_ended();
    assert!(matches!(ended, ChatEvent::TurnEnded { ok: true, .. }), "{ended:?}");
}
