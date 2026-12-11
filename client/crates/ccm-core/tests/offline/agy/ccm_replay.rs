//! `AgyDriver` over `ccm-replay` playing `tests/fixtures/agy-wire/acp-elicitation.jsonl`: the settings the recording
//! made and this client does not are skipped, and its elicitation card waits for the answer. A resume plays agy
//! 1.5.27's second process (`acp-resume-1.5.27`, process `b`) as a contract (`--strict`).

use ccm_domain::backend::chat::ChatEvent;
use ccm_domain::backend::request::RequestAnswer;

use super::{RESUMED, Run};
use crate::cli::{agy_trace, edited, path};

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

#[test]
fn a_resume_writes_exactly_what_agy_1_5_27_was_sent_and_attaches_without_a_turn() {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let cwd = path(home.path());
    let trace = edited(&agy_trace("acp-resume-1.5.27"), &[("/sandbox/workspace/acp-record", &cwd)], &home.path().join("trace.jsonl"));
    let (report, log) = (path(&home.path().join("report")), path(&home.path().join("stdin.jsonl")));
    let args = vec![trace, "--strict".into(), report.clone(), "--proc".into(), "b".into(), "--log".into(), log];
    let mut run = Run::launch(home, |spec| {
        spec.resume = true;
        spec.session = crate::sid(RESUMED);
        spec.program_args = args;
    });
    let ChatEvent::Info { info } = run.until("the resumed session's info", |e| matches!(e, ChatEvent::Info { .. })) else { unreachable!() };
    assert_eq!((info.version.as_deref(), info.session.as_ref().map(|s| s.as_str())), (Some("1.5.27"), Some(RESUMED)));
    assert_eq!(run.count(|e| matches!(e, ChatEvent::TurnEnded { .. })), 0, "attached without replaying a turn");
    // The contract is kept only once the driver closes stdin and the replay exits on it.
    let exit = run.close();
    let said = std::fs::read_to_string(&report).unwrap_or_default();
    assert_eq!((exit.code, said.as_str()), (Some(0), "kept\n"), "the handshake and session/resume agy was sent, nothing more");
}
