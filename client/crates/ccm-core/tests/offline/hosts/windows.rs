//! Hosts across windows: any open window sends to or answers a session's host and becomes its home (the window
//! `session-status.json` badges it on); showing it never moves it, a closing window's hosts move home to one that stays,
//! and hosts survive the last window closing.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use ccm_domain::backend::SessionActivity;
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, RunState};
use ccm_domain::session::{Provider, SessionId, SessionState};
use ccm_domain::{CloseDecision, Command, Event};

use super::lifecycle::{allow, card};
use super::script::{Factory, next};
use super::{Harness, OTHER};
use crate::{MAIN, NEVER};

/// The home window `Event::Activity` last named for `session`, which the poller publishes as its `window_number`.
fn home(h: &mut Harness, session: &SessionId) -> Option<String> {
    let last = h.drain().iter().rev().find_map(|e| if let Event::Activity(a) = e { Some(a.clone()) } else { None });
    let of = |a: Vec<SessionActivity>| a.into_iter().find(|a| a.session == *session).and_then(|a| a.window);
    last.and_then(of)
}

#[test]
fn a_send_or_answer_from_another_window_reaches_the_host_and_moves_its_home_and_showing_it_never_does() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    h.window(OTHER);
    let s = h.session(Provider::Claude);
    h.send(&s, MAIN, "one");
    let host = next(&started);
    host.say(ChatEvent::Run { run: RunState::Running });
    assert_eq!(home(&mut h, &s).as_deref(), Some(MAIN), "the first send's window is home");

    h.cmd(Command::WindowShows { key: OTHER.into(), session: Some(s.clone()) });
    h.cmd(Command::WindowFocused { key: OTHER.into() });
    assert_eq!(home(&mut h, &s).as_deref(), Some(MAIN), "peeking from another window leaves the badge on its Space");

    h.steer(&s, OTHER, "from elsewhere");
    assert!(started.try_recv().is_err(), "one host per session app-wide");
    assert_eq!(host.prompts().len(), 2, "the other window's send reaches the host");
    assert!(h.refusals(&s).is_empty(), "{:?}", h.refusals(&s));
    assert_eq!(home(&mut h, &s).as_deref(), Some(OTHER), "a send moves home");

    host.say(ChatEvent::Request { card: card("r1") });
    host.say(ChatEvent::Run { run: RunState::RequiresAction });
    h.chat(&s, MAIN, ChatCommand::Answer { request: "r1".into(), answer: allow() });
    assert_eq!(home(&mut h, &s).as_deref(), Some(MAIN), "an answer moves home");
    host.say(ChatEvent::RequestSettled { request: "r1".into(), ok: true, error: None });
    assert!(h.chats(&s).iter().all(|e| !matches!(e, ChatEvent::RequestSettled { ok: false, .. })), "the answer went through");
}

#[test]
fn closing_a_window_while_another_stays_keeps_its_hosts_and_moves_them_home_and_the_last_window_leaves_them_running() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    h.window(OTHER);
    let (a, b) = (h.session(Provider::Claude), h.session(Provider::Claude));
    h.send(&a, MAIN, "work");
    let first = next(&started);
    first.say(ChatEvent::Run { run: RunState::Running });
    h.send(&b, MAIN, "more");
    let second = next(&started);

    assert_eq!(h.hosts.guard(Some(MAIN)), CloseDecision::Allow, "⌘W never asks while another window stays open");
    assert!(matches!(h.hosts.guard(None), CloseDecision::Block(_)), "⌘Q still asks");
    h.cmd(Command::WindowClosed { key: MAIN.into() });
    assert!(!first.closed() && !second.closed(), "no CLI ends while a window remains");
    assert_eq!((home(&mut h, &a).as_deref(), home(&mut h, &b).as_deref()), (Some(OTHER), Some(OTHER)));
    assert!(h.refusals(&a).is_empty() && h.refusals(&b).is_empty());

    let guard = h.hosts.guard(Some(OTHER));
    assert!(matches!(&guard, CloseDecision::Block(r) if r.running.contains(&a)), "the last window asks: {guard:?}");
    h.cmd(Command::WindowClosed { key: OTHER.into() });
    assert!(!first.closed() && !second.closed());
    h.hosts.shutdown();
    // Each CLI ends on its own thread, so the two exits arrive in either order.
    let exited = |h: &mut Harness, s: &SessionId| h.chats(s).iter().any(|e| matches!(e, ChatEvent::Exit { exit } if exit.closed));
    let both = ccm_core::timing::poll_until(NEVER, || exited(&mut h, &a) && exited(&mut h, &b));
    assert!(both && first.closed() && second.closed(), "explicit shutdown ended both hosts");
}

#[test]
fn an_answer_the_host_refuses_never_moves_its_home() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    h.window(OTHER);
    let s = h.session(Provider::Claude);
    h.send(&s, MAIN, "go");
    let host = next(&started);
    host.say(ChatEvent::Run { run: RunState::Running });
    let answer = |h: &mut Harness, window: &str, request: &str| {
        h.chat(&s, window, ChatCommand::Answer { request: request.into(), answer: allow() });
    };

    host.say(ChatEvent::Request { card: card("withdrawn") });
    host.say(ChatEvent::RequestCancelled { request: "withdrawn".into() });
    answer(&mut h, OTHER, "withdrawn");
    assert_eq!(home(&mut h, &s).as_deref(), Some(MAIN), "a card the CLI withdrew");

    host.say(ChatEvent::Request { card: card("answered") });
    answer(&mut h, MAIN, "answered");
    answer(&mut h, OTHER, "answered");
    assert_eq!(home(&mut h, &s).as_deref(), Some(MAIN), "a card another window's answer is already on its way to");
    host.say(ChatEvent::RequestSettled { request: "answered".into(), ok: true, error: None });

    host.refuse_answers.store(true, Ordering::SeqCst);
    host.say(ChatEvent::Request { card: card("refused") });
    answer(&mut h, OTHER, "refused");
    assert_eq!(home(&mut h, &s).as_deref(), Some(MAIN), "an answer the CLI could not take");
    host.refuse_answers.store(false, Ordering::SeqCst);
    answer(&mut h, OTHER, "refused");
    assert_eq!(home(&mut h, &s).as_deref(), Some(OTHER), "the answer that reached the CLI moves home");
}

/// What the poller publishes as a host's `window` while its home window closes, read from another thread throughout:
/// it goes from the closing window's number straight to the remaining one's, never to none in between.
#[test]
fn a_closing_windows_host_moves_straight_to_the_number_of_the_window_that_took_it() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    for (key, number) in [(MAIN, 11), (OTHER, 22)] {
        h.cmd(Command::WindowOpened { key: key.into(), window_number: Some(number) });
    }
    let s = h.session(Provider::Claude);
    h.send(&s, MAIN, "go");
    let host = next(&started);
    host.say(ChatEvent::Run { run: RunState::Running });
    let number = {
        let s = s.clone();
        move |hosts: &ccm_core::hosts::Hosts| hosts.activity_numbered().into_iter().find(|(a, _)| a.session == s).map(|(_, n)| n)
    };
    assert_eq!(number(&h.hosts), Some(Some(11)));

    let (seen, stop) = (Arc::new(Mutex::new(BTreeSet::new())), Arc::new(AtomicBool::new(false)));
    let reader = {
        let (hosts, seen, stop, number) = (h.hosts.clone(), Arc::clone(&seen), Arc::clone(&stop), number.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                seen.lock().unwrap_or_else(PoisonError::into_inner).insert(number(&hosts));
            }
        })
    };
    while seen.lock().unwrap_or_else(PoisonError::into_inner).is_empty() {
        std::thread::yield_now();
    }
    h.cmd(Command::WindowClosed { key: MAIN.into() });
    while !seen.lock().unwrap_or_else(PoisonError::into_inner).contains(&Some(Some(22))) {
        std::thread::yield_now();
    }
    stop.store(true, Ordering::SeqCst);
    reader.join().unwrap_or_else(|_| panic!("the reader panicked"));
    let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
    assert_eq!(seen, BTreeSet::from([Some(Some(11)), Some(Some(22))]), "never without a number in between");
    assert!(!host.closed(), "the CLI outlived its home window");
}

/// A send queued just before its window's ⌘W reaches the core after the close did (the close skips the worker's queue):
/// the window that stays takes the host. Once no window is open, a send is refused.
#[test]
fn a_send_arriving_after_its_windows_close_goes_to_the_window_that_stays() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    h.window(OTHER);
    let s = h.session(Provider::Claude);
    h.cmd(Command::WindowClosed { key: OTHER.into() });
    h.send(&s, OTHER, "typed just before ⌘W");
    let host = next(&started);
    assert_eq!(host.prompts(), [("typed just before ⌘W".to_string(), false)]);
    assert!(h.refusals(&s).is_empty(), "{:?}", h.refusals(&s));
    assert_eq!(home(&mut h, &s).as_deref(), Some(MAIN));
    h.cmd(Command::WindowClosed { key: MAIN.into() });
    h.send(&s, MAIN, "after the last window");
    assert!(h.refusals(&s).iter().any(|(what, why)| what == "send" && why.contains("not open")), "{:?}", h.refusals(&s));
}

#[test]
fn claiming_hosts_rehomes_live_sessions_to_restored_windows_and_ignores_dead_ones() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    for (key, number) in [(MAIN, 11), (OTHER, 22)] {
        h.cmd(Command::WindowOpened { key: key.into(), window_number: Some(number) });
    }
    let a = h.session(Provider::Claude);
    let b = h.session(Provider::Agy);
    let unhosted = h.session(Provider::Claude);
    h.send(&a, MAIN, "go a");
    let ha = next(&started);
    ha.say(ChatEvent::Run { run: RunState::Running });
    h.send(&b, OTHER, "go b");
    let hb = next(&started);
    hb.say(ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None });
    hb.say(ChatEvent::Run { run: RunState::Idle });

    // Simulates the old app detaching: every old window closes while hosts stay live in the daemon.
    h.cmd(Command::WindowClosed { key: MAIN.into() });
    h.cmd(Command::WindowClosed { key: OTHER.into() });
    assert_eq!(home(&mut h, &a), None);
    assert_eq!(home(&mut h, &b), None);

    // The relaunched app opens new windows on their restored Spaces and re-claims each window's hosts.
    let new_main = "main#10";
    let new_other = "window#11";
    h.cmd(Command::WindowOpened { key: new_main.into(), window_number: Some(101) });
    h.cmd(Command::WindowOpened { key: new_other.into(), window_number: Some(202) });
    h.cmd(Command::ClaimHosts { key: new_main.into(), sessions: vec![a.clone(), unhosted.clone()] });
    h.cmd(Command::ClaimHosts { key: new_other.into(), sessions: vec![b.clone()] });

    let numbered: std::collections::BTreeMap<_, _> =
        h.hosts.activity_numbered().into_iter().map(|(act, num)| (act.session, (act.state, num))).collect();
    assert_eq!(numbered.get(&a), Some(&(SessionState::Running, Some(101))));
    assert_eq!(numbered.get(&b), Some(&(SessionState::Idle, Some(202))));
    assert!(!numbered.contains_key(&unhosted));
    assert_eq!((home(&mut h, &a).as_deref(), home(&mut h, &b).as_deref()), (Some(new_main), Some(new_other)));
}
