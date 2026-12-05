//! The Agy-flavoured fake: its start, steer, wait-for-prompt cancel, detached work after the settle ended on usage, a
//! step-17-like failure and a start that never opens, each joined by `LiveTurn`.

use ccm_core::driver::{DriverError, DriverInput};
use ccm_core::fake::hooks::{ASK, CANCEL_REPLY, EXITED, IDLE, LIVE, STREAM};
use ccm_core::fake::{Beat, DriverScript, FakeDriverFactory, Reply, scenario_data};
use ccm_domain::backend::chat::{Applied, ChatEvent, HostPhase, PromptId, PromptStage};
use ccm_domain::backend::request::RequestAnswer;
use ccm_domain::backend::transcript::{Block, TurnKind};
use ccm_domain::{Provider, SessionId};

use super::{Host, first_choice, kinds, last_card, session};

fn host_with(script: DriverScript) -> Host {
    let factory = FakeDriverFactory::new();
    let id = session(0xa1);
    factory.script(id.clone(), script);
    Host::start(&factory, Provider::Agy, id).unwrap_or_else(|e| panic!("{e}"))
}

fn host(replies: Vec<Reply>) -> Host {
    host_with(DriverScript::agy(replies))
}

fn stage_of(host: &Host, prompt: &PromptId) -> Vec<PromptStage> {
    host.seen
        .iter()
        .filter_map(|e| if let ChatEvent::Prompt { prompt: p, stage } = e { (p == prompt).then_some(*stage) } else { None })
        .collect()
}

#[test]
fn a_turn_opens_the_session_streams_and_settles() {
    let mut host = host(Vec::new());
    let prompt = host.prompt("hi", false);
    assert_eq!(host.settle().0, IDLE);
    let order = kinds(&host.seen);
    assert_eq!(order[..5], ["phase", "info", "settings", "phase", "prompt"]);
    assert!(matches!(host.seen[0], ChatEvent::Phase { phase: HostPhase::Starting }));
    assert!(matches!(&host.seen[1], ChatEvent::Info { info } if info.session.as_ref() == Some(&host.session)));
    assert_eq!(stage_of(&host, &prompt), [PromptStage::Started, PromptStage::Completed], "agy never queues");
    let turns = host.turns();
    assert!(matches!(&turns[0].kind, TurnKind::User { text, .. } if text == "hi"));
    assert_ne!(turns[0].uuid, prompt.0, "an agy prompt never reaches the file under its id");
    assert!(turns[1].message_ids.is_empty(), "agy steps carry no API message ids");
    host.check_settled();
}

#[test]
fn a_prompt_mid_turn_steers_and_lands_between_the_blocks() {
    let mut host = host(vec![Reply::new(vec![Beat::text("first answer part"), Beat::text("second, after the steer")])]);
    host.hooks.hold(&host.session, STREAM);
    host.prompt("start", false);
    host.parked_at(STREAM);
    let steer = host.prompt("also mind the tests", true);
    host.parked_at(STREAM);
    assert_eq!(stage_of(&host, &steer), [PromptStage::Steered]);
    host.check_view();
    host.hooks.release(&host.session, STREAM);
    assert_eq!(host.settle().0, IDLE);
    let shape: Vec<String> =
        host.turns().iter().map(|t| format!("{:?}", t.kind).split([' ', '{']).next().unwrap_or("").to_owned()).collect();
    assert_eq!(shape, ["User", "Assistant", "User", "Assistant"]);
    let started: Vec<&ChatEvent> = host.seen.iter().filter(|e| matches!(e, ChatEvent::StreamStart { .. })).collect();
    assert!(matches!(started[..], [ChatEvent::StreamStart { prompts, .. }] if prompts.len() == 1), "one message for the turn");
    host.check_settled();
}

#[test]
fn a_tool_beat_streams_its_input_before_its_stop_as_the_file_holds_it() {
    let input_json = r#"{"Action":"list"}"#;
    let mut host = host(vec![Reply::new(vec![Beat::tool("manage_task", input_json, "No tasks.")])]);
    host.prompt("any tasks?", false);
    assert_eq!(host.settle().0, IDLE);
    let start = host.seen.iter().position(|e| matches!(e, ChatEvent::BlockStart { tool_name: Some(n), .. } if n == "manage_task"));
    let tail = &host.seen[start.unwrap_or_else(|| panic!("no tool block"))..];
    let delta = tail.iter().position(|e| matches!(e, ChatEvent::Delta { text, .. } if text == input_json));
    let stop = tail.iter().position(|e| matches!(e, ChatEvent::BlockStop { .. }));
    assert!(delta.is_some() && delta < stop, "{tail:?}");
    let summaries: Vec<String> = host
        .turns()
        .iter()
        .flat_map(|t| if let TurnKind::Assistant { blocks, .. } = &t.kind { blocks.clone() } else { Vec::new() })
        .filter_map(|b| if let Block::ToolCall { summary, .. } = b { Some(summary) } else { None })
        .collect();
    assert_eq!(summaries, [ccm_core::store::tool_summary("manage_task", input_json)]);
    assert_eq!(summaries, ["list"]);
    host.check_settled();
}

#[test]
fn an_agy_before_steering_refuses_a_prompt_mid_turn_and_agy_has_no_queue() {
    let mut old = host_with(DriverScript { version: "1.4.9".into(), ..DriverScript::agy(Vec::new()) });
    let input = |behind| DriverInput::Prompt { prompt: PromptId("p".into()), text: "x".into(), images: Vec::new(), behind };
    assert!(matches!(old.input(input(true)), Err(DriverError::Unsupported(_))));
    assert!(matches!(old.input(DriverInput::SendNow), Err(DriverError::Unsupported(_))));
    assert!(matches!(old.input(DriverInput::Withdraw { prompt: PromptId("p".into()) }), Err(DriverError::Unsupported(_))));
    assert!(old.input(input(false)).is_ok());
}

#[test]
fn a_cancel_ends_the_turn_only_when_the_prompt_replies() {
    let mut host = host(vec![Reply::new(vec![Beat::thinking("plan it out first"), Beat::text("a b c d e f g h i j k l")])]);
    host.hooks.hold(&host.session, &format!("{STREAM}-1"));
    host.hooks.hold(&host.session, CANCEL_REPLY);
    let prompt = host.prompt("go", false);
    host.parked_at(&format!("{STREAM}-1"));
    host.input(DriverInput::Interrupt { for_prompts: vec![prompt.clone()] }).unwrap_or_else(|e| panic!("{e}"));
    let waiting = host.parked_at(CANCEL_REPLY);
    assert!(!waiting.iter().any(|e| matches!(e, ChatEvent::TurnEnded { .. })), "the turn runs until the prompt replies");
    host.hooks.release(&host.session, CANCEL_REPLY);
    assert_eq!(host.settle().0, IDLE);
    assert!(host.seen.iter().any(|e| matches!(e, ChatEvent::TurnEnded { ok: true, interrupted: true, .. })));
    assert_eq!(stage_of(&host, &prompt), [PromptStage::Started, PromptStage::Cancelled]);
    assert_eq!(host.seen.iter().filter(|e| matches!(e, ChatEvent::Settled { .. })).count(), 1, "the cut text never settles");
    host.check_settled();
}

#[test]
fn detached_work_after_the_settle_ends_on_usage() {
    let mut host = host(vec![Reply::new(vec![Beat::text("started the build"), Beat::Detached(vec![Beat::text("build finished: ok")])])]);
    host.prompt("build it in the background", false);
    assert_eq!(host.settle().0, IDLE);
    let ended = host.seen.iter().position(|e| matches!(e, ChatEvent::TurnEnded { .. })).unwrap_or_else(|| panic!("no end"));
    let after = &host.seen[ended..];
    let on = after.iter().position(|e| matches!(e, ChatEvent::Detached { active: true })).unwrap_or_else(|| panic!("never detached"));
    let off = after.iter().position(|e| matches!(e, ChatEvent::Detached { active: false })).unwrap_or_else(|| panic!("never ended"));
    let between = &after[on..off];
    assert!(between.iter().any(|e| matches!(e, ChatEvent::StreamStart { prompts, .. } if prompts.is_empty())));
    assert!(between.iter().any(|e| matches!(e, ChatEvent::Settled { .. })));
    host.check_settled();
}

#[test]
fn a_step_17_failure_and_a_start_that_never_opens() {
    let data = scenario_data("error-states").unwrap_or_else(|| panic!("no scenario"));
    let factory = FakeDriverFactory::from_scenario(&data);
    let row = |title: &str| -> SessionId {
        data.rows.iter().find(|r| r.title == title).map(|r| r.id.clone()).unwrap_or_else(|| panic!("{title}"))
    };

    let mut validate = Host::start(&factory, Provider::Agy, row("Validate the account")).unwrap_or_else(|e| panic!("{e}"));
    validate.prompt("go", false);
    assert_eq!(validate.settle().0, IDLE);
    let failure = validate.seen.iter().find_map(|e| if let ChatEvent::Failure { failure } = e { Some(failure.clone()) } else { None });
    assert!(failure.is_some_and(|f| f.kind == "validation_required" && f.action_url.is_some() && f.prompts.len() == 1));
    validate.check_settled();

    let mut never = Host::start(&factory, Provider::Agy, row("Agy will not start")).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(never.settle().0, EXITED);
    assert!(
        matches!(&never.seen[..], [_, ChatEvent::Failure { failure }, ChatEvent::Exit { exit }] if failure.kind == "session_start" && exit.at_start)
    );
}

#[test]
fn a_stop_before_the_session_opens_cancels_the_prompts_it_holds() {
    let factory = FakeDriverFactory::new();
    let id = session(0xa2);
    factory.hooks().hold(&id, LIVE);
    let mut host = Host::start(&factory, Provider::Agy, id.clone()).unwrap_or_else(|e| panic!("{e}"));
    host.parked_at(LIVE);
    let held = host.prompt("sent while opening", false);
    host.input(DriverInput::SetMode { mode: "plan".into() }).unwrap_or_else(|e| panic!("{e}"));
    host.input(DriverInput::Interrupt { for_prompts: Vec::new() }).unwrap_or_else(|e| panic!("{e}"));
    let stopped = host.parked_at(LIVE);
    assert!(matches!(&stopped[..], [ChatEvent::Prompt { prompt, stage: PromptStage::Cancelled }] if *prompt == held), "{stopped:?}");
    factory.hooks().release(&id, LIVE);
    assert_eq!(host.settle().0, IDLE);
    assert!(!kinds(&host.seen).contains(&"turn_ended".to_owned()), "the cancelled prompt never runs");
    assert!(
        host.seen.iter().any(|e| matches!(e, ChatEvent::Settings(Applied { mode: Some(m), .. }) if m == "plan")),
        "other inputs still run"
    );
    host.check_settled();
}

#[test]
fn a_stop_cancels_the_open_ask_at_once() {
    let data = scenario_data("agy-elicitation-form").unwrap_or_else(|| panic!("no scenario"));
    let factory = FakeDriverFactory::from_scenario(&data);
    let mut host = Host::start(&factory, Provider::Agy, data.live[0].session.clone()).unwrap_or_else(|e| panic!("{e}"));
    host.hooks.hold(&host.session, CANCEL_REPLY);
    host.prompt("Go.", false);
    assert_eq!(host.settle().0, ASK);
    let card = last_card(&host.seen).unwrap_or_else(|| panic!("no card"));
    let permit = RequestAnswer::Permit { option: "q1".into(), reason: None };
    assert!(matches!(host.input(DriverInput::Answer { card: card.clone(), answer: permit }), Err(DriverError::Unsupported(_))));
    host.input(DriverInput::Interrupt { for_prompts: Vec::new() }).unwrap_or_else(|e| panic!("{e}"));
    let late = host.input(DriverInput::Answer { answer: first_choice(&card), card: card.clone() });
    assert!(matches!(late, Err(DriverError::Unsupported(_))), "the stop took the card before it returned");
    let cut = host.parked_at(CANCEL_REPLY);
    assert!(cut.iter().any(|e| matches!(e, ChatEvent::RequestCancelled { request } if *request == card.id)), "{cut:?}");
    host.hooks.release(&host.session, CANCEL_REPLY);
    assert_eq!(host.settle().0, IDLE);
    assert!(!host.seen.iter().any(|e| matches!(e, ChatEvent::RequestSettled { .. })));
    host.check_settled();
}

#[test]
fn a_stop_during_detached_work_ends_it() {
    let detached = Beat::Detached(vec![Beat::text("still building"), Beat::point("mid-build"), Beat::text("never said")]);
    let mut host = host(vec![Reply::new(vec![Beat::text("started the build"), detached])]);
    host.hooks.hold(&host.session, "mid-build");
    host.prompt("build it", false);
    host.parked_at("mid-build");
    host.input(DriverInput::Interrupt { for_prompts: Vec::new() }).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(host.settle().0, IDLE);
    let tail: Vec<String> = kinds(&host.seen).into_iter().rev().take(2).collect();
    assert_eq!(tail, ["activity", "detached"]);
    assert!(!host.seen.iter().any(|e| matches!(e, ChatEvent::Delta { text, .. } if text.contains("never"))));
    host.check_settled();
}
