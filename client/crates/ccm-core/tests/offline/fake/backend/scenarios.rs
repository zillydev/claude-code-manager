//! Every scenario through the backend: it lists its rows, opens each file (and each rewound branch), and its mid-turn
//! sessions sit where the scenario says, reached through the hosts with held drivers: the activity, the list's state,
//! a snapshot and the close guard all agree.

use std::collections::BTreeSet;

use ccm_core::fake::hooks::{ASK, EXITED, IDLE, STREAM};
use ccm_core::fake::{SCENARIOS, SESSION_IDS};
use ccm_core::{Backend, Command};
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, HostPhase, PromptStage, RunState};
use ccm_domain::backend::request::RequestBody;
use ccm_domain::{CloseDecision, SessionId, SessionState};

use super::{Fb, MAIN, data, sid};

/// Where each scenario's mid-turn sessions park (`None`: no CLI ever started).
fn parks() -> Vec<(&'static str, SessionId, Option<&'static str>)> {
    let shell = SessionId::new(SESSION_IDS[0]).unwrap_or_else(|e| panic!("{e}"));
    let mut parks = vec![
        ("busy", shell, Some(STREAM)),
        ("inbox", sid(0x101), Some(STREAM)),
        ("inbox", sid(0x103), Some(ASK)),
        ("inbox", sid(0x105), Some(STREAM)),
        ("inbox", sid(0x109), Some(ASK)),
        ("claude-streaming", sid(0x201), Some("stream-2")),
        ("agy-streaming", sid(0x301), Some("stream-1")),
        ("queued-three", sid(0x401), Some(STREAM)),
        ("claude-question", sid(0x501), Some(ASK)),
        ("agy-interaction-question", sid(0x601), Some(ASK)),
        ("agy-elicitation-form", sid(0x701), Some(ASK)),
        ("permission-warning", sid(0x801), Some(ASK)),
        ("permission-warning", sid(0x802), Some(ASK)),
        ("error-states", sid(0x906), Some(EXITED)),
        ("error-states", sid(0x907), None),
        ("error-states", sid(0x908), Some(EXITED)),
    ];
    parks.extend((0x901..=0x905).map(|ns| ("error-states", sid(ns), Some(IDLE))));
    parks.extend([
        ("slash-output", sid(0xc01), Some(IDLE)),
        ("agy-detached", sid(0xe01), Some("detached")),
        ("agy-old", sid(0xe11), Some(STREAM)),
        ("activity-retry", sid(0xa01), Some("retry")),
        ("activity-retry", sid(0xa02), Some("tokens")),
    ]);
    parks
}

#[test]
fn every_scenario_lists_opens_and_parks_its_live_sessions_where_it_says() {
    let parks = parks();
    for name in SCENARIOS {
        let data = data(name);
        let mut fb = Fb::new(name);
        let rows = fb.rows();
        let listed: BTreeSet<&SessionId> = rows.iter().map(|r| &r.id).collect();
        assert_eq!(listed, data.rows.iter().map(|r| &r.id).collect(), "{name}");
        for (view, row) in (1..).zip(&data.rows) {
            let opened = fb.open(view, &row.id, None);
            let file = &data.transcripts[&row.id];
            assert_eq!((&opened.title, opened.provider), (&file.title, file.provider), "{name}/{}", row.id);
            assert!(opened.turns.starts_with(&file.turns), "{name}/{}: the file only grows", row.id);
        }
        for branch in &data.branches {
            assert_eq!(fb.open(999, &branch.session, branch.branch.as_deref()), *branch, "{name}: a rewound branch reads as built");
        }
        let activity = fb.activity();
        assert_eq!(data.live.len(), parks.iter().filter(|(n, ..)| *n == name).count(), "{name}: every live start is listed above");
        for start in &data.live {
            let s = &start.session;
            let want = parks.iter().find(|(n, id, _)| *n == name && id == s).map(|(.., at)| *at);
            let Some(want) = want else { panic!("{name}: {s} starts live but parks nowhere above") };
            let parked = fb.hooks.parked(s);
            assert_eq!(parked.as_deref(), want, "{name}/{s}");
            let host = activity.iter().find(|a| a.session == *s);
            let row = rows.iter().find(|r| r.id == *s).map(|r| r.state);
            let snapshot = fb.snapshot(s);
            let (state, run) = match want {
                Some(ASK) => (Some(SessionState::AwaitingInput), RunState::RequiresAction),
                Some(IDLE) => (Some(SessionState::Idle), RunState::Idle),
                // Detached work runs on with no turn, and dies with the CLI.
                Some("detached") => (Some(SessionState::Running), RunState::Idle),
                Some(EXITED) | None => (None, RunState::Idle),
                Some(_) => (Some(SessionState::Running), RunState::Running),
            };
            assert_eq!(host.map(|h| h.state), state, "{name}/{s}: activity");
            assert_eq!(row, Some(state.unwrap_or(SessionState::Idle)), "{name}/{s}: the list's state is the host's");
            assert_eq!(snapshot.run, run, "{name}/{s}: snapshot");
            let live = if state.is_some() { HostPhase::Live } else { HostPhase::None };
            assert_eq!((snapshot.phase, host.map(|h| h.phase)), (live, state.map(|_| HostPhase::Live)), "{name}/{s}");
            assert_eq!(snapshot.requests.len(), usize::from(want == Some(ASK)), "{name}/{s}: cards");
            if run == RunState::Running {
                let streaming = want.is_some_and(|w| w.starts_with(STREAM));
                assert!(!streaming || !snapshot.stream.is_empty(), "{name}/{s}: a running turn shows what it streamed");
                assert_eq!(host.and_then(|h| h.window.as_deref()), Some(MAIN), "{name}/{s}: the scenario's window owns it");
            }
        }
    }
}

#[test]
fn busy_blocks_its_window_and_the_quit_through_the_hosts_until_its_turn_ends() {
    let mut fb = Fb::new("busy");
    let first = SessionId::new(SESSION_IDS[0]).unwrap_or_else(|e| panic!("{e}"));
    let rows = fb.rows();
    let states: Vec<SessionState> =
        SESSION_IDS.iter().map(|id| rows.iter().find(|r| r.id.as_str() == *id).map(|r| r.state).unwrap_or_default()).collect();
    assert_eq!(states, [SessionState::Running, SessionState::Idle, SessionState::Idle]);
    let ccm_core::Event::Activity(hosts) = fb.until("the activity", |e| matches!(e, ccm_core::Event::Activity(_))) else { panic!() };
    assert_eq!(hosts.iter().map(|a| (&a.session, a.state)).collect::<Vec<_>>(), [(&first, SessionState::Running)], "load answers it");
    for scope in [Some(MAIN), None] {
        let CloseDecision::Block(reason) = fb.backend.guard(scope) else { panic!("{scope:?} may close while a session runs") };
        assert_eq!(reason.summary(), "1 session running");
    }
    assert_eq!(fb.backend.guard(Some("window#2")), CloseDecision::Allow, "a window hosting nothing closes");
    fb.hooks.release(&first, STREAM);
    assert_eq!(fb.settle(&first), IDLE);
    fb.until(
        "the list after the turn",
        |e| matches!(e, ccm_core::Event::Sessions(rows) if rows.iter().all(|r| r.state == SessionState::Idle)),
    );
    assert_eq!(fb.backend.guard(None), CloseDecision::Allow);
    assert_eq!(Fb::new("idle").backend.guard(None), CloseDecision::Allow);
}

#[test]
fn a_card_refuses_close_until_answered_and_a_form_asks_in_number_order() {
    let mut fb = Fb::new("agy-elicitation-form");
    let s = sid(0x701);
    let snapshot = fb.snapshot(&s);
    let [card] = <[_; 1]>::try_from(snapshot.requests).unwrap_or_else(|r| panic!("one card, got {r:?}"));
    let RequestBody::Questions { questions } = &card.body else { panic!("a form asks questions") };
    let keys: Vec<&str> = questions.iter().map(|q| q.key.as_str()).collect();
    assert_eq!(keys, ["q1", "q2", "q10"], "numbered, though agy sent them as q1, q10, q2");
    let CloseDecision::Block(reason) = fb.backend.guard(Some(MAIN)) else { panic!("a window may close on an open card") };
    assert_eq!(reason.summary(), "1 session waiting for you");
    fb.chat(&s, ChatCommand::Close { force: false });
    fb.chat_until(&s, "the refusal", |e| matches!(e, ChatEvent::CloseRefused { .. }));
    let answer = crate::fake::first_choice(&card);
    fb.chat(&s, ChatCommand::Answer { request: card.id.clone(), answer });
    fb.chat_until(&s, "the settle", |e| matches!(e, ChatEvent::RequestSettled { ok: true, .. }));
    assert_eq!(fb.settle(&s), IDLE);
    assert_eq!(fb.backend.guard(None), CloseDecision::Allow);
}

#[test]
fn queued_three_hands_its_three_prompts_back_on_close() {
    let mut fb = Fb::new("queued-three");
    let s = sid(0x401);
    let queued: Vec<String> =
        fb.snapshot(&s).prompts.into_iter().filter(|(_, _, stage)| *stage == PromptStage::Queued).map(|(_, text, _)| text).collect();
    let three = ["Then run the linter.", "Then rebuild the docs.", "Then add a changelog entry."];
    assert_eq!(queued, three);
    fb.chat(&s, ChatCommand::Close { force: false });
    let returned = fb.chat_until(&s, "the returned prompts", |e| matches!(e, ChatEvent::Returned { .. }));
    assert!(matches!(&returned.event, ChatEvent::Returned { texts, .. } if *texts == three.map(str::to_owned)), "{returned:?}");
    fb.chat_until(&s, "the exit", |e| matches!(e, ChatEvent::Exit { exit } if exit.closed));
}

#[test]
fn queued_three_hands_its_three_prompts_back_on_shutdown_once() {
    let mut fb = Fb::new("queued-three");
    let s = sid(0x401);
    fb.skip();
    fb.backend.shutdown();
    fb.backend.shutdown();
    assert!(fb.backend.is_shut_down());
    let returned = |fb: &mut Fb| -> Vec<String> {
        fb.chats(&s).into_iter().flat_map(|e| if let ChatEvent::Returned { texts, .. } = e { texts } else { Vec::new() }).collect()
    };
    assert!(returned(&mut fb).is_empty(), "kept for the next launch, not handed to a window that is quitting");
    for _ in 0..2 {
        fb.send(Command::Chat { session: s.clone(), window: MAIN.into(), command: ChatCommand::TakeReturned });
    }
    let three = ["Then run the linter.", "Then rebuild the docs.", "Then add a changelog entry."];
    assert_eq!(returned(&mut fb), three, "kept before shutdown returns, and taken once");
    fb.send(Command::Chat {
        session: s.clone(),
        window: MAIN.into(),
        command: ChatCommand::Send { prompt: ccm_domain::backend::chat::PromptId("late".into()), text: "late".into(), images: Vec::new() },
    });
    fb.chat_until(&s, "the refusal", |e| matches!(e, ChatEvent::Refused { what, .. } if what == "send"));
}
