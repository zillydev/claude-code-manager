//! Every scenario's every script, driven through `ChatDriver::input` with no point held: its live start's prompts (or
//! one prompt), each card answered with its first choice, until the driver idles or exits. The window's `LiveTurn`
//! then joins the fake file with nothing drawn twice and nothing left live.

use ccm_core::driver::{DriverError, DriverInput};
use ccm_core::fake::hooks::{ASK, EXITED, IDLE};
use ccm_core::fake::{DATA_SCENARIOS, FakeDriverFactory, Start, scenario_data};
use ccm_domain::backend::chat::{ChatEvent, PromptId};

use super::{Host, first_choice, last_card};

#[test]
fn every_scripted_session_plays_to_a_settled_view() {
    let mut played = 0;
    for name in DATA_SCENARIOS {
        let data = scenario_data(name).unwrap_or_else(|| panic!("no scenario {name}"));
        let factory = FakeDriverFactory::from_scenario(&data);
        for (session, script) in &data.scripts {
            let what = format!("{name}/{session}");
            let host = Host::start(&factory, script.provider, session.clone());
            let mut host = match (&script.start, host) {
                (Start::SpawnError(why), Err(err)) => {
                    assert_eq!(err, DriverError::Spawn(why.clone()), "{what}");
                    continue;
                }
                (_, Err(err)) => panic!("{what}: {err}"),
                (_, Ok(host)) => host,
            };
            let start = data.live.iter().find(|l| l.session == *session);
            let prompts = start.map(|l| l.prompts.clone()).unwrap_or_else(|| vec![(PromptId(format!("{session}-p")), "Go.".to_owned())]);
            if let Start::ExitAtStart { .. } = script.start {
                let (at, events) = host.settle();
                assert_eq!(at, EXITED, "{what}");
                assert!(matches!(events.last(), Some(ChatEvent::Exit { exit }) if exit.at_start), "{what}: {events:?}");
                continue;
            }
            for (at, (prompt, text)) in prompts.into_iter().enumerate() {
                host.send(prompt, &text, at > 0);
            }
            loop {
                let (at, _) = host.settle();
                match at.as_str() {
                    ASK => {
                        let card = last_card(&host.seen).unwrap_or_else(|| panic!("{what}: parked on no card"));
                        host.input(DriverInput::Answer { answer: first_choice(&card), card }).unwrap_or_else(|e| panic!("{what}: {e}"));
                    }
                    IDLE | EXITED => break,
                    other => panic!("{what}: parked at {other} with nothing held"),
                }
            }
            host.check_settled();
            let answered = host.seen.iter().filter(|e| matches!(e, ChatEvent::RequestSettled { ok: true, .. })).count();
            let asked = host.seen.iter().filter(|e| matches!(e, ChatEvent::Request { .. })).count();
            assert_eq!(answered, asked, "{what}: every card answered once");
            played += 1;
        }
    }
    assert!(played >= 20, "{played} sessions played");
}
