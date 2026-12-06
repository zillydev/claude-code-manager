//! `AgyDriver` over `ccm-replay` playing `tests/fixtures/agy-wire/acp-elicitation.jsonl`: the settings the recording
//! made and this client does not are skipped, and its elicitation card waits for the answer.

use std::path::{Path, PathBuf};

use ccm_domain::backend::chat::ChatEvent;
use ccm_domain::backend::request::RequestAnswer;

use super::Run;

#[test]
fn a_recorded_elicitation_is_a_card_the_turn_waits_on() {
    let trace = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agy-wire/acp-elicitation.jsonl");
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let mut run = Run::launch(home, |spec| {
        spec.program = PathBuf::from(env!("CARGO_BIN_EXE_ccm-replay"));
        spec.program_args = vec![trace.display().to_string()];
    });
    run.prompt("p1", "whatever the test says", false);
    let ChatEvent::Request { card } = run.until("the elicitation", |e| matches!(e, ChatEvent::Request { .. })) else { unreachable!() };
    assert_eq!(run.count(|e| matches!(e, ChatEvent::TurnEnded { .. })), 0, "the turn waits on the card");
    run.input(ccm_core::driver::DriverInput::Answer { card, answer: RequestAnswer::Dismiss { reason: None, interrupt: false } });
    let ended = run.turn_ended();
    assert!(matches!(ended, ChatEvent::TurnEnded { ok: true, .. }), "{ended:?}");
}
