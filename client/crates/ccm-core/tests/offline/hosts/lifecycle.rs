//! Hosts' lifecycle over scripted drivers: lazy spawn, one host per session, Close and its guard, generations,
//! answers in flight, links and the quit.

use std::sync::mpsc;
use std::time::Instant;

use ccm_core::driver::DriverInput;
use ccm_core::timing;
use ccm_domain::backend::chat::{Activity, ChatCommand, ChatEvent, HostPhase, PromptStage, RunState};
use ccm_domain::backend::request::{Permission, PermissionKind, PermissionOption, RequestAnswer, RequestBody, RequestCard, RequestSource};
use ccm_domain::machines::request::{ANSWER_IN_FLIGHT, ANSWER_UNKNOWN};
use ccm_domain::session::{Provider, SessionId, SessionState};
use ccm_domain::{CloseDecision, Command, Event};

use super::script::{Factory, Scripted, next};
use super::{Harness, OTHER};
use crate::{MAIN, NEVER};

pub(super) fn card(id: &str) -> RequestCard {
    let allow = PermissionOption { id: "allow".into(), label: "Allow".into(), kind: PermissionKind::AllowOnce, warning: None };
    let body = Permission {
        tool: "Bash".into(),
        summary: "ls".into(),
        input_json: "{}".into(),
        reason: None,
        default_deny: false,
        options: vec![allow],
    };
    RequestCard::new(id, RequestSource::ClaudePermission, RequestBody::Permission(body), None)
}

pub(super) fn allow() -> RequestAnswer {
    RequestAnswer::Permit { option: "allow".into(), reason: None }
}

#[test]
fn a_host_spawns_on_the_first_send_only_and_every_send_after_reaches_it() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    h.chat(&s, MAIN, ChatCommand::Snapshot);
    h.cmd(Command::WindowShows { key: MAIN.into(), session: Some(s.clone()) });
    assert!(started.try_recv().is_err(), "opening, showing or snapshotting a session starts nothing");

    h.send(&s, MAIN, "one");
    let host = next(&started);
    assert_eq!((host.spec.session.clone(), host.spec.resume, host.spec.cwd.clone()), (s.clone(), false, h.work()));
    assert_eq!(host.prompts(), [("one".to_string(), false)]);
    assert!(h.chats(&s).contains(&ChatEvent::Phase { phase: HostPhase::Starting }));

    h.steer(&s, MAIN, "two");
    assert!(started.try_recv().is_err(), "one host per session app-wide");
    assert_eq!(host.prompts().len(), 2, "a later send reaches the same host");
    let activity = h.hosts.activity();
    assert_eq!((activity.len(), activity[0].window.as_deref(), activity[0].phase), (1, Some(MAIN), HostPhase::Starting));
}

#[test]
fn close_is_refused_while_the_user_is_asked_and_force_closes() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    h.send(&s, MAIN, "go");
    let host = next(&started);
    host.say(ChatEvent::Run { run: RunState::Running });
    host.say(ChatEvent::Request { card: card("r1") });
    host.say(ChatEvent::Run { run: RunState::RequiresAction });
    assert_eq!(h.hosts.activity()[0].state, SessionState::AwaitingInput);
    assert!(matches!(h.hosts.guard(Some(MAIN)), CloseDecision::Block(_)), "the window guard sees the asking host");

    h.chat(&s, MAIN, ChatCommand::Close { force: false });
    assert!(matches!(h.chats(&s).last(), Some(ChatEvent::CloseRefused { .. })));
    host.say(ChatEvent::Run { run: RunState::Running });
    h.chat(&s, MAIN, ChatCommand::Close { force: false });
    assert!(matches!(h.chats(&s).last(), Some(ChatEvent::CloseRefused { .. })), "the card still pends while the CLI runs");
    assert!(!host.closed());
    h.chat(&s, MAIN, ChatCommand::Close { force: true });
    h.chat_until(&s, "the closed exit", |e| matches!(e, ChatEvent::Exit { exit } if exit.closed));
    assert!(host.closed());
    assert!(h.chats(&s).contains(&ChatEvent::Phase { phase: HostPhase::Closing }));
    h.until("no host left", |e| matches!(e, Event::Activity(a) if a.is_empty()));
    assert_eq!(h.hosts.guard(None), CloseDecision::Allow);
}

#[test]
fn close_idle_ends_only_a_host_that_rests_when_it_arrives() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    let first = h.send(&s, MAIN, "go");
    let host = next(&started);
    let takes = |prompt| {
        host.say(ChatEvent::Prompt { prompt, stage: PromptStage::Started });
        host.say(ChatEvent::Run { run: RunState::Running });
    };
    let ended = || ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None };
    let turn_over = || [ended(), ChatEvent::Run { run: RunState::Idle }].into_iter().for_each(|e| host.say(e));
    let working = |n| ChatEvent::Activity { activity: Activity { background: n, ..Activity::default() } };
    takes(first);
    turn_over();
    assert_eq!(h.hosts.activity()[0].state, SessionState::Idle, "what a window's Close idle is pressed on");

    let second = h.send(&s, MAIN, "again");
    h.chat(&s, MAIN, ChatCommand::CloseIdle);
    assert!(!host.closed(), "a prompt got there first");
    takes(second);
    host.say(ChatEvent::Request { card: card("r1") });
    h.chat(&s, MAIN, ChatCommand::CloseIdle);
    host.say(ChatEvent::RequestCancelled { request: "r1".into() });
    h.chat(&s, MAIN, ChatCommand::CloseIdle);
    host.say(working(1));
    turn_over();
    assert_eq!(h.hosts.activity()[0].state, SessionState::Background);
    h.chat(&s, MAIN, ChatCommand::CloseIdle);
    assert!(!host.closed() && !h.chats(&s).contains(&ChatEvent::Phase { phase: HostPhase::Closing }));

    host.say(working(0));
    h.chat(&s, MAIN, ChatCommand::CloseIdle);
    h.chat_until(&s, "the closed exit", |e| matches!(e, ChatEvent::Exit { exit } if exit.closed));
    assert!(host.closed());
}

#[test]
fn a_replaced_hosts_late_events_are_dropped_and_a_failed_start_hands_the_prompt_back() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory.clone());
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    h.send(&s, MAIN, "first");
    let old = next(&started);
    old.say(ChatEvent::Run { run: RunState::Running });
    old.crash();
    h.send(&s, MAIN, "second");
    let new = next(&started);
    let before = h.chats(&s).len();
    old.say(ChatEvent::Run { run: RunState::Running });
    old.say(ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None });
    assert_eq!(h.chats(&s).len(), before, "the old generation says nothing any more");
    new.say(ChatEvent::Run { run: RunState::Running });
    let chat = |e: &Event| if let Event::Chat(env) = e { Some(env.clone()) } else { None };
    let last = h.drain().iter().rev().filter_map(chat).find(|env| !matches!(env.event, ChatEvent::Activity { .. }));
    let Some(last) = last else { panic!("a chat event") };
    assert!(last.host > 1 && last.event == ChatEvent::Run { run: RunState::Running }, "{last:?}");

    let t = h.session(Provider::Claude);
    *factory.fail.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some("no such program".into());
    h.send(&t, MAIN, "never ran");
    let exit = h.chat_until(&t, "the failed start's exit", |e| matches!(e, ChatEvent::Exit { .. }));
    let ChatEvent::Exit { exit } = exit.event else { panic!() };
    assert!(exit.at_start && exit.stderr_tail.iter().any(|l| l.contains("no such program")), "{exit:?}");
    assert_eq!(h.returned_texts(&t), ["never ran"]);
}

#[test]
fn one_answer_flies_at_a_time_and_each_settles_once() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    h.send(&s, MAIN, "go");
    let host = next(&started);
    host.say(ChatEvent::Request { card: card("r1") });
    host.say(ChatEvent::Request { card: card("r2") });
    let answer = |h: &mut Harness, id: &str| h.chat(&s, MAIN, ChatCommand::Answer { request: id.into(), answer: allow() });
    answer(&mut h, "r1");
    answer(&mut h, "r1");
    answer(&mut h, "r2");
    let answers = host.inputs().into_iter().filter(|i| matches!(i, DriverInput::Answer { .. })).count();
    assert_eq!(answers, 1, "a double answer never reaches the CLI");
    assert_eq!(h.refusals(&s), [("answer".into(), ANSWER_IN_FLIGHT.into())], "the same card's second answer");
    let failed = |h: &mut Harness, id: &str| {
        h.chats(&s).iter().any(|e| matches!(e, ChatEvent::RequestSettled { request, ok: false, .. } if request == id))
    };
    assert!(failed(&mut h, "r2"), "another card's answer, refused, settles it as failed so the window's flight clears");
    host.say(ChatEvent::RequestSettled { request: "r1".into(), ok: true, error: None });
    answer(&mut h, "r1");
    let late = h.chats(&s).into_iter().rev().find(|e| matches!(e, ChatEvent::RequestSettled { request, .. } if request == "r1"));
    let unknown = Some(ANSWER_UNKNOWN.to_owned());
    assert_eq!(late, Some(ChatEvent::RequestSettled { request: "r1".into(), ok: false, error: unknown }), "answered once");

    host.refuse_answers.store(true, std::sync::atomic::Ordering::SeqCst);
    answer(&mut h, "r2");
    let settled = h.chat_until(&s, "the failed settle", |e| matches!(e, ChatEvent::RequestSettled { ok: false, .. }));
    assert!(matches!(settled.event, ChatEvent::RequestSettled { ref request, .. } if request == "r2"));
    host.refuse_answers.store(false, std::sync::atomic::Ordering::SeqCst);
    answer(&mut h, "r2");
    assert_eq!(host.inputs().into_iter().filter(|i| matches!(i, DriverInput::Answer { .. })).count(), 2, "the lock was released");
    host.crash();
    answer(&mut h, "r2");
    let last = h.chats(&s).pop();
    assert!(matches!(last, Some(ChatEvent::RequestSettled { ok: false, .. })), "the exit took every card: {last:?}");
}

#[test]
fn an_answer_to_a_card_the_cli_withdrew_as_it_left_settles_as_failed() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    h.send(&s, MAIN, "go");
    let host = next(&started);
    host.say(ChatEvent::Request { card: card("r1") });
    host.say(ChatEvent::RequestCancelled { request: "r1".into() });
    h.chat(&s, MAIN, ChatCommand::Answer { request: "r1".into(), answer: allow() });
    let settled = h.chat_until(&s, "the failed settle", |e| matches!(e, ChatEvent::RequestSettled { .. }));
    let unknown = Some(ANSWER_UNKNOWN.to_owned());
    assert_eq!(settled.event, ChatEvent::RequestSettled { request: "r1".into(), ok: false, error: unknown });
    assert!(h.refusals(&s).is_empty(), "{:?}", h.refusals(&s));
}

#[test]
fn a_refused_send_drops_its_row_and_hands_its_text_back_to_the_box() {
    let (factory, _started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap_or_else(|e| panic!("{e}"));
    let refused = h.send(&s, MAIN, "refactor X");
    let events = h.chats(&s);
    let at = events.iter().position(|e| *e == ChatEvent::Prompt { prompt: refused.clone(), stage: PromptStage::Cancelled });
    let back = ChatEvent::Returned { owner: None, returned: vec!["refactor X".to_owned().into()], prompts: vec![refused] };
    assert!(at.is_some_and(|at| events.get(at + 1) == Some(&back)), "the row goes, then its text comes back: {events:#?}");
    assert!(h.refusals(&s).iter().any(|(what, why)| what == "send" && why.contains("is known")), "{:?}", h.refusals(&s));
}

#[test]
fn links_open_in_the_window_showing_the_session_and_bad_ones_are_refused() {
    let (factory, _started) = Factory::new();
    let mut h = Harness::new(factory);
    let s = h.session(Provider::Claude);
    let url = format!("claude-code-manager://session/{s}");
    h.cmd(Command::OpenUrl { url: url.clone() });
    assert_eq!(h.drain().last(), Some(&Event::OpenSession { window: None, session: s.clone() }), "no window: a new one");
    h.cmd(Command::WindowOpened { key: MAIN.into(), window_number: None });
    h.cmd(Command::WindowOpened { key: OTHER.into(), window_number: None });
    h.cmd(Command::WindowShows { key: OTHER.into(), session: Some(s.clone()) });
    let t = h.session(Provider::Claude);
    h.cmd(Command::OpenUrl { url: format!("ccm://session/{t}") });
    assert!(!h.drain().iter().any(|e| matches!(e, Event::OpenSession { session, .. } if *session == t)), "it waits to listen");
    h.cmd(Command::WindowListening { key: MAIN.into() });
    assert_eq!(h.drain().last(), Some(&Event::OpenSession { window: Some(MAIN.into()), session: t }));
    h.cmd(Command::WindowListening { key: OTHER.into() });
    h.cmd(Command::OpenUrl { url: format!("claude-code-manager://session/{s}/") });
    assert_eq!(h.drain().last(), Some(&Event::OpenSession { window: Some(OTHER.into()), session: s }));
    h.cmd(Command::OpenUrl { url: "https://example.com".into() });
    assert!(matches!(h.drain().last(), Some(Event::LinkRefused { url, .. }) if url == "https://example.com"));
}

#[test]
fn the_quit_closes_every_host_and_ends_every_driver() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let (a, b) = (h.session(Provider::Claude), h.session(Provider::Agy));
    h.send(&a, MAIN, "a");
    h.send(&b, MAIN, "b");
    let hosts = [next(&started), next(&started)];
    assert_eq!(hosts.each_ref().map(|h| h.provider), [Provider::Claude, Provider::Agy], "each from its own provider's launch");
    h.hosts.shutdown();
    assert!(hosts.iter().all(|host| host.closed()), "every driver was ended before shutdown returned");
    h.until("every host released", |e| matches!(e, Event::Activity(a) if a.is_empty()));
    for s in [&a, &b] {
        assert!(h.chats(s).iter().any(|e| matches!(e, ChatEvent::Exit { exit } if exit.closed)), "{s}'s closed exit");
    }
    h.hosts.shutdown();
    h.cmd(Command::OpenUrl { url: format!("claude-code-manager://session/{a}") });
    assert!(!h.drain().iter().any(|e| matches!(e, Event::OpenSession { .. })), "no link opens during a quit");
}

/// Two hosts, `a` Closed by the user with its driver's close blocked in `hold` until the test returns, and `b` running.
fn a_close_in_flight(hold: impl FnOnce() + Send + 'static) -> (Harness, Scripted, Scripted) {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let (a, b) = (h.session(Provider::Claude), h.session(Provider::Claude));
    h.send(&a, MAIN, "a");
    let slow = next(&started);
    h.send(&b, MAIN, "b");
    let live = next(&started);
    let (entered_tx, entered) = mpsc::channel();
    slow.on_close(move || {
        entered_tx.send(()).ok();
        hold();
    });
    h.chat(&a, MAIN, ChatCommand::Close { force: false });
    entered.recv_timeout(NEVER).unwrap_or_else(|e| panic!("the Close never reached the driver: {e}"));
    (h, slow, live)
}

#[test]
fn the_quit_waits_for_a_close_already_in_flight_until_its_deadline() {
    let (release, released) = mpsc::channel::<()>();
    let (h, slow, _live) = a_close_in_flight(move || {
        released.recv_timeout(NEVER).ok();
    });
    let began = Instant::now();
    h.hosts.shutdown();
    let waited = began.elapsed();
    // Before the release: once released, the close may finish before an assert after it reads `closed`.
    assert!(!slow.closed(), "the close stayed blocked through the quit");
    release.send(()).ok();
    assert!(waited >= timing::EXIT_AFTER_FLUSH, "shutdown returned after {waited:?}, before the in-flight close or its deadline");
}

#[test]
fn the_quit_returns_once_a_close_in_flight_ends() {
    let (release, released) = mpsc::channel::<()>();
    let (h, slow, live) = a_close_in_flight(move || {
        released.recv_timeout(NEVER).ok();
    });
    // The quit's own close lets the slow one finish.
    live.on_close(move || {
        release.send(()).ok();
    });
    h.hosts.shutdown();
    assert!(slow.closed() && live.closed(), "shutdown returned before the Close it found in flight ended its CLI");
}

#[test]
fn a_link_waiting_for_a_window_opens_nothing_once_the_quit_closes_them() {
    let (factory, _started) = Factory::new();
    let mut h = Harness::new(factory);
    h.cmd(Command::WindowOpened { key: MAIN.into(), window_number: None });
    let s = h.session(Provider::Claude);
    h.cmd(Command::OpenUrl { url: format!("claude-code-manager://session/{s}") });
    assert!(!h.drain().iter().any(|e| matches!(e, Event::OpenSession { .. })), "it waits for a window to listen");
    h.hosts.shutdown();
    h.cmd(Command::WindowClosed { key: MAIN.into() });
    assert!(!h.drain().iter().any(|e| matches!(e, Event::OpenSession { .. })), "the last window closing mid-quit opens none");
}

#[test]
fn a_host_whose_first_prompt_is_on_its_way_guards_its_window_and_the_app() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Agy);
    h.send(&s, MAIN, "first");
    let host = next(&started);
    assert_eq!(host.prompts().len(), 1);
    assert_eq!(h.hosts.activity()[0].state, SessionState::Running, "the CLI has not said Running yet");
    assert!(matches!(h.hosts.guard(Some(MAIN)), CloseDecision::Block(_)), "the window guard");
    assert!(matches!(h.hosts.guard(None), CloseDecision::Block(_)), "the quit guard");
    host.say(ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None });
    host.say(ChatEvent::Run { run: RunState::Idle });
    assert_eq!(h.hosts.guard(Some(MAIN)), CloseDecision::Allow, "answered");
}
