//! The Claude-flavoured fake: its event order, its file lines (prompt uuids, merged sends, `queued_command` lines), and
//! the queue, interrupt, withdraw, card, local-command, failure, crash and close paths, each joined by `LiveTurn`.

use ccm_core::driver::{DriverError, DriverInput};
use ccm_core::fake::hooks::{ASK, CUT, EXITED, IDLE, STREAM, TURN_END};
use ccm_core::fake::{Beat, DriverScript, FakeDriverFactory, Reply, scenario_data};
use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatEvent, PromptStage};
use ccm_domain::backend::request::RequestAnswer;
use ccm_domain::backend::transcript::TurnKind;
use ccm_domain::machines::host::LiveTurn;

use super::{Host, first_choice, kinds, last_card, session};

fn host(replies: Vec<Reply>) -> Host {
    let factory = FakeDriverFactory::new();
    let id = session(0xc1);
    factory.script(id.clone(), DriverScript::claude(replies));
    Host::start(&factory, Provider::Claude, id).unwrap_or_else(|e| panic!("{e}"))
}

fn staged(events: &[ChatEvent], stage: PromptStage) -> usize {
    events.iter().filter(|e| matches!(e, ChatEvent::Prompt { stage: s, .. } if *s == stage)).count()
}

#[test]
fn a_prompt_streams_settles_and_its_line_is_the_prompt() {
    let mut host = host(Vec::new());
    let prompt = host.prompt("hello there", false);
    let (at, events) = host.settle();
    assert_eq!(at, IDLE);
    let order = kinds(&events);
    let head = ["phase", "info", "run", "settings", "prompt", "prompt", "run", "activity", "stream_start", "block_start", "activity"];
    assert_eq!(order[..head.len()], head);
    let tail = ["block_stop", "settled", "turn_ended", "prompt", "run", "activity"];
    assert_eq!(order[order.len() - tail.len()..], tail);
    assert!(events.iter().any(|e| matches!(e, ChatEvent::StreamStart { prompts, .. } if *prompts == [prompt.clone()])));
    let text: String =
        events.iter().filter_map(|e| if let ChatEvent::Delta { text, .. } = e { Some(text.as_str()) } else { None }).collect();
    assert_eq!(text, "Echo: hello there");
    let turns = host.turns();
    assert_eq!(turns[0].uuid, prompt.0, "Claude writes the prompt line under its id");
    assert!(matches!(&turns[1].kind, TurnKind::Assistant { blocks, .. } if blocks.len() == 1));
    host.check_settled();
}

#[test]
fn three_prompts_queued_behind_a_turn_run_next_as_one_merged_line() {
    let data = scenario_data("queued-three").unwrap_or_else(|| panic!("no scenario"));
    let factory = FakeDriverFactory::from_scenario(&data);
    let start = &data.live[0];
    let mut host = Host::start(&factory, Provider::Claude, start.session.clone()).unwrap_or_else(|e| panic!("{e}"));
    host.hooks.hold(&host.session, STREAM);
    for (at, (prompt, text)) in start.prompts.iter().enumerate() {
        host.send(prompt.clone(), text, at > 0);
    }
    host.parked_at(STREAM);
    assert_eq!(staged(&host.seen, PromptStage::Queued), 4, "the first reads as queued too");
    host.check_view();
    assert!(host.live.view(&host.turns()).iter().all(|i| !format!("{i:?}").contains("Then run the linter")), "queued draw no turn");
    host.hooks.release(&host.session, STREAM);
    assert_eq!(host.settle().0, IDLE);
    let merged = host.turns().into_iter().rev().find(|t| matches!(t.kind, TurnKind::User { .. })).unwrap_or_else(|| panic!("no line"));
    let ids: Vec<&str> = start.prompts.iter().map(|(p, _)| p.0.as_str()).collect();
    assert_eq!((merged.uuid.as_str(), merged.merged_uuids.clone()), (ids[3], vec![ids[1].to_owned(), ids[2].to_owned()]));
    host.check_settled();
}

#[test]
fn a_prompt_taken_mid_turn_is_a_queued_command_line() {
    let mut host =
        host(vec![Reply::new(vec![Beat::text("first part"), Beat::point("between"), Beat::TakeQueued, Beat::text("second part")])]);
    host.hooks.hold(&host.session, "between");
    host.prompt("start", false);
    host.parked_at("between");
    let late = host.prompt("also this", true);
    host.parked_at("between");
    host.check_view();
    host.hooks.release(&host.session, "between");
    assert_eq!(host.settle().0, IDLE);
    let turns = host.turns();
    assert!(turns.iter().any(|t| t.sent_as.as_ref() == Some(&late.0)), "a queued_command line names it");
    let users = turns.iter().filter(|t| matches!(t.kind, TurnKind::User { .. })).count();
    assert_eq!(users, 2);
    host.check_settled();
}

#[test]
fn interrupt_cuts_the_open_block_and_send_now_runs_the_waiting_prompt() {
    let mut host = host(vec![Reply::new(vec![Beat::text("one two three four five six seven eight nine ten")])]);
    host.hooks.hold(&host.session, STREAM);
    host.prompt("long one", false);
    host.parked_at(STREAM);
    let waiting = host.prompt("next", true);
    host.input(DriverInput::SendNow).unwrap_or_else(|e| panic!("{e}"));
    // The next turn's block parks at the still-held point: by then the stop was taken.
    host.parked_at(STREAM);
    host.hooks.release(&host.session, STREAM);
    assert_eq!(host.settle().0, IDLE);
    let ended: Vec<&ChatEvent> = host.seen.iter().filter(|e| matches!(e, ChatEvent::TurnEnded { .. })).collect();
    assert!(matches!(
        ended[..],
        [ChatEvent::TurnEnded { interrupted: true, .. }, ChatEvent::TurnEnded { interrupted: false, ok: true, .. }]
    ));
    assert!(host.seen.iter().any(|e| matches!(e, ChatEvent::Prompt { prompt, stage: PromptStage::Started } if *prompt == waiting)));
    assert_eq!(host.seen.iter().filter(|e| matches!(e, ChatEvent::Settled { .. })).count(), 1, "the cut block never settles");
    assert!(host.turns().iter().any(|t| matches!(t.kind, TurnKind::Interrupted)));
    host.check_settled();
}

#[test]
fn withdraw_takes_back_only_a_waiting_prompt() {
    let mut host = host(Vec::new());
    host.hooks.hold(&host.session, STREAM);
    let running = host.prompt("run", false);
    host.parked_at(STREAM);
    let waiting = host.prompt("wait", true);
    host.input(DriverInput::Withdraw { prompt: waiting.clone() }).unwrap_or_else(|e| panic!("{e}"));
    host.input(DriverInput::Withdraw { prompt: running }).unwrap_or_else(|e| panic!("{e}"));
    host.parked_at(STREAM);
    assert!(host.seen.iter().any(|e| matches!(e, ChatEvent::Prompt { prompt, stage: PromptStage::Cancelled } if *prompt == waiting)));
    assert!(host.seen.iter().any(|e| matches!(e, ChatEvent::Refused { what, .. } if what == "withdraw")));
    host.hooks.release(&host.session, STREAM);
    assert_eq!(host.settle().0, IDLE);
    assert!(!host.seen.iter().any(|e| matches!(e, ChatEvent::Prompt { prompt, stage: PromptStage::Started } if *prompt == waiting)));
    host.check_settled();
}

#[test]
fn a_question_parks_until_its_own_card_is_answered() {
    let data = scenario_data("claude-question").unwrap_or_else(|| panic!("no scenario"));
    let factory = FakeDriverFactory::from_scenario(&data);
    let mut host = Host::start(&factory, Provider::Claude, data.live[0].session.clone()).unwrap_or_else(|e| panic!("{e}"));
    host.prompt("Go ahead.", false);
    assert_eq!(host.settle().0, ASK);
    assert!(matches!(host.seen.last(), Some(ChatEvent::Run { .. })), "RequiresAction follows the card");
    let card = last_card(&host.seen).unwrap_or_else(|| panic!("no card"));
    let stray = ccm_domain::backend::request::RequestCard { id: "other".into(), ..card.clone() };
    let refused = host.input(DriverInput::Answer { answer: first_choice(&stray), card: stray });
    assert!(matches!(refused, Err(DriverError::Unsupported(_))));
    host.input(DriverInput::Answer { answer: first_choice(&card), card: card.clone() }).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(host.settle().0, IDLE);
    assert!(host.seen.iter().any(|e| matches!(e, ChatEvent::RequestSettled { request, ok: true, .. } if *request == card.id)));
    host.check_settled();
}

#[test]
fn a_local_command_prints_with_no_model_turn() {
    let mut host = host(vec![Reply::new(vec![Beat::Command { output: "Total cost: $0.12".into() }])]);
    let prompt = host.prompt("/cost", false);
    assert_eq!(host.settle().0, IDLE);
    assert!(host.seen.iter().any(|e| matches!(e, ChatEvent::CommandOutput { text, .. } if text == "Total cost: $0.12")));
    assert!(host.seen.iter().any(|e| matches!(e, ChatEvent::TurnEnded { local: true, .. })));
    let turns = host.turns();
    assert!(matches!((&turns[0].kind, turns[0].uuid == prompt.0), (TurnKind::Command { .. }, true)));
    host.check_settled();
}

#[test]
fn failures_crashes_and_closes_end_as_the_contract_says() {
    let data = scenario_data("error-states").unwrap_or_else(|| panic!("no scenario"));
    let factory = FakeDriverFactory::from_scenario(&data);
    let row = |title: &str| data.rows.iter().find(|r| r.title == title).map(|r| r.id.clone()).unwrap_or_else(|| panic!("{title}"));

    let mut limited = Host::start(&factory, Provider::Claude, row("Hit the rate limit")).unwrap_or_else(|e| panic!("{e}"));
    let prompt = limited.prompt("go", false);
    assert_eq!(limited.settle().0, IDLE);
    let failure = limited.seen.iter().find_map(|e| if let ChatEvent::Failure { failure } = e { Some(failure.clone()) } else { None });
    assert!(failure.is_some_and(|f| f.resets_at.is_some() && f.prompts == [prompt]));
    assert!(limited.seen.iter().any(|e| matches!(e, ChatEvent::TurnEnded { ok: false, interrupted: false, .. })));
    assert!(limited.turns().iter().any(|t| matches!(t.kind, TurnKind::ApiError { .. })));
    limited.check_settled();

    let mut crashed = Host::start(&factory, Provider::Claude, row("Crashed mid-turn")).unwrap_or_else(|e| panic!("{e}"));
    crashed.prompt("go", false);
    assert_eq!(crashed.settle().0, EXITED);
    assert!(matches!(crashed.seen.last(), Some(ChatEvent::Exit { exit }) if exit.code == Some(134) && exit.during_turn && !exit.closed));
    assert!(matches!(crashed.input(DriverInput::SendNow), Err(DriverError::Gone)));
    crashed.check_settled();

    let mut closed = host(Vec::new());
    closed.hooks.hold(&closed.session, STREAM);
    closed.prompt("go", false);
    closed.parked_at(STREAM);
    closed.driver.close();
    assert_eq!(closed.settle().0, EXITED);
    assert!(matches!(closed.seen.last(), Some(ChatEvent::Exit { exit }) if exit.closed && exit.during_turn));
    closed.driver.close();
    assert_eq!(closed.drain(), Vec::new(), "close is idempotent");
}

#[test]
fn a_stop_naming_another_turn_spares_the_running_one() {
    let mut host = host(vec![Reply::new(vec![Beat::text("one two three four five six")])]);
    host.hooks.hold(&host.session, STREAM);
    let running = host.prompt("run", false);
    host.parked_at(STREAM);
    let stale = ccm_domain::backend::chat::PromptId("an-earlier-turn".into());
    host.input(DriverInput::Interrupt { for_prompts: vec![stale] }).unwrap_or_else(|e| panic!("{e}"));
    host.parked_at(STREAM);
    host.input(DriverInput::Interrupt { for_prompts: vec![running] }).unwrap_or_else(|e| panic!("{e}"));
    host.hooks.release(&host.session, STREAM);
    assert_eq!(host.settle().0, IDLE);
    let ended: Vec<bool> =
        host.seen.iter().filter_map(|e| if let ChatEvent::TurnEnded { interrupted, .. } = e { Some(*interrupted) } else { None }).collect();
    assert_eq!(ended, [true], "only the Stop naming the turn's prompt cut it");
    host.check_settled();
}

#[test]
fn an_answer_takes_its_card_at_once_and_settles_exactly_once() {
    let data = scenario_data("permission-warning").unwrap_or_else(|| panic!("no scenario"));
    let factory = FakeDriverFactory::from_scenario(&data);
    let id = data.rows.iter().find(|r| r.provider == Provider::Claude).map(|r| r.id.clone()).unwrap_or_else(|| panic!("no claude"));
    let mut host = Host::start(&factory, Provider::Claude, id).unwrap_or_else(|e| panic!("{e}"));
    host.prompt("Yes, reset it.", false);
    assert_eq!(host.settle().0, ASK);
    let card = last_card(&host.seen).unwrap_or_else(|| panic!("no card"));
    let answer = |answer| DriverInput::Answer { card: card.clone(), answer };
    let refused = |r: Result<(), DriverError>| matches!(r, Err(DriverError::Unsupported(_)));
    use ccm_domain::backend::request::RequestAnswer::{Answers, Permit};
    assert!(refused(host.input(answer(Permit { option: "allow_always".into(), reason: None }))), "Claude offers allow and deny");
    assert!(refused(host.input(answer(Answers { answers: Vec::new() }))), "a permission is not a question");
    host.input(answer(Permit { option: "allow".into(), reason: None })).unwrap_or_else(|e| panic!("{e}"));
    assert!(refused(host.input(answer(Permit { option: "deny".into(), reason: None }))), "answered already");
    assert_eq!(host.settle().0, IDLE);
    let settled: Vec<bool> =
        host.seen.iter().filter_map(|e| if let ChatEvent::RequestSettled { ok, .. } = e { Some(*ok) } else { None }).collect();
    assert_eq!(settled, [true]);
    host.check_settled();
}

#[test]
fn a_card_stopped_while_its_answer_is_in_flight_ends_once() {
    let data = scenario_data("claude-question").unwrap_or_else(|| panic!("no scenario"));
    let factory = FakeDriverFactory::from_scenario(&data);
    let mut host = Host::start(&factory, Provider::Claude, data.live[0].session.clone()).unwrap_or_else(|e| panic!("{e}"));
    host.hooks.hold(&host.session, CUT);
    host.prompt("Go ahead.", false);
    assert_eq!(host.settle().0, ASK);
    let card = last_card(&host.seen).unwrap_or_else(|| panic!("no card"));
    let mut stray = first_choice(&card);
    if let RequestAnswer::Answers { answers } = &mut stray {
        answers[0].0 = "a question nobody asked".into();
    }
    let refused = host.input(DriverInput::Answer { answer: stray, card: card.clone() });
    assert!(matches!(refused, Err(DriverError::Unsupported(_))), "an answer to a question the card does not ask");
    host.input(DriverInput::Interrupt { for_prompts: Vec::new() }).unwrap_or_else(|e| panic!("{e}"));
    host.parked_at(CUT);
    // Claude took the Stop first; the answer was already on its way and is refused when read.
    host.input(DriverInput::Answer { answer: first_choice(&card), card: card.clone() }).unwrap_or_else(|e| panic!("{e}"));
    let read = host.parked_at(CUT);
    assert!(matches!(&read[..], [ChatEvent::RequestSettled { ok: false, .. }]), "{read:?}");
    host.hooks.release(&host.session, CUT);
    assert_eq!(host.settle().0, IDLE);
    assert!(!host.seen.iter().any(|e| matches!(e, ChatEvent::RequestCancelled { .. })), "the answer settled it; nothing cancels it too");
    host.check_settled();
}

#[test]
fn a_window_that_missed_settled_still_retires_each_block_by_its_message() {
    let reply = vec![Beat::thinking("think it through"), Beat::tool("Read", "{}", "file text"), Beat::text("here is the answer")];
    let mut host = host(vec![Reply::new(reply)]);
    host.hooks.hold(&host.session, TURN_END);
    let prompt = host.prompt("go", false);
    host.parked_at(TURN_END);
    let mut blind = LiveTurn::new();
    blind.sent(prompt, "go".into(), false);
    host.seen.iter().filter(|e| !matches!(e, ChatEvent::Settled { .. })).for_each(|e| blind.apply(e));
    let turns = host.turns();
    assert_eq!(blind.blocks().len(), 3);
    assert_eq!(blind.view(&turns).len(), turns.len(), "the file's API message ids retire every block");
    host.hooks.release(&host.session, TURN_END);
    assert_eq!(host.settle().0, IDLE);
    host.check_settled();
}
