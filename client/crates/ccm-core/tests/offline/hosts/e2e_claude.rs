//! Hosts over the real `ClaudeDriverFactory` against `scripts/fake-claude` (python3 -I, a temp `CLAUDE_CONFIG_DIR`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ccm_core::claude::ClaudeDriverFactory;
use ccm_core::hosts::Cli;
use ccm_core::process::wait_group_gone;
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, PromptStage};
use ccm_domain::backend::request::{Answer, RequestAnswer, RequestBody};
use ccm_domain::session::{Provider, SessionId};

use super::{Harness, path};
use crate::{MAIN, NEVER, ended};

fn fake_claude() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../scripts/fake-claude")
}

fn harness() -> Harness {
    Harness::with(Arc::new(ClaudeDriverFactory), |launch, dir| {
        launch.claude = Cli {
            program: "python3".into(),
            args: vec!["-I".into(), path(&fake_claude())],
            env: Vec::new(),
            env_remove: vec!["CLAUDE_CODE_ENTRYPOINT".into()],
        };
        launch.claude_config_dir = Some(dir.join("claude"));
    })
}

/// The text the deltas of `session` streamed so far.
fn streamed(h: &mut Harness, session: &SessionId) -> String {
    h.chats(session).into_iter().filter_map(|e| if let ChatEvent::Delta { text, .. } = e { Some(text) } else { None }).collect()
}

#[test]
fn a_claude_session_replies_queues_asks_and_ends_with_its_group() {
    let mut h = harness();
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    h.send(&s, MAIN, "hello there");
    h.chat_until(&s, "the reply's end", ended);
    assert!(streamed(&mut h, &s).contains("Echo: hello there"));

    h.send(&s, MAIN, "hold");
    h.chat_until(&s, "half a reply", |e| matches!(e, ChatEvent::Delta { .. }));
    let queued = h.send(&s, MAIN, "after the stop");
    h.chat_until(&s, "the queued prompt", |e| *e == ChatEvent::Prompt { prompt: queued.clone(), stage: PromptStage::Queued });
    h.chat(&s, MAIN, ChatCommand::Stop);
    h.chat_until(&s, "the stopped turn", |e| matches!(e, ChatEvent::TurnEnded { interrupted: true, .. }));
    h.chat_until(&s, "the queued prompt's turn", |e| *e == ChatEvent::Prompt { prompt: queued.clone(), stage: PromptStage::Completed });
    assert!(streamed(&mut h, &s).contains("Echo: after the stop"));

    h.send(&s, MAIN, "ask");
    let asked = h.chat_until(&s, "the question", |e| matches!(e, ChatEvent::Request { .. }));
    let ChatEvent::Request { card } = asked.event else { panic!() };
    let RequestBody::Questions { questions } = &card.body else { panic!("{card:?}") };
    let pick = Answer { chosen: vec![questions[0].options[0].value.clone()], typed: None };
    let answer = RequestAnswer::Answers { answers: vec![(questions[0].key.clone(), pick)] };
    h.chat(&s, MAIN, ChatCommand::Answer { request: card.id.clone(), answer: answer.clone() });
    h.chat(&s, MAIN, ChatCommand::Answer { request: card.id.clone(), answer });
    h.chat_until(&s, "the answered turn's end", ended);
    let settles = h.chats(&s).into_iter().filter(|e| matches!(e, ChatEvent::RequestSettled { ok: true, .. })).count();
    assert_eq!(settles, 1, "a double answer reached Claude once");
    assert!(streamed(&mut h, &s).contains("You picked First option"));

    let pgid = h.hosts.pgid(&s).unwrap_or_else(|| panic!("a running CLI"));
    h.hosts.shutdown();
    assert!(wait_group_gone(pgid, NEVER), "no member of the CLI's group outlives the quit");
    h.chat_until(&s, "the closed exit", |e| matches!(e, ChatEvent::Exit { exit } if exit.closed));
}

#[test]
fn a_claude_crash_returns_the_queued_prompt() {
    let mut h = harness();
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    h.send(&s, MAIN, "hold");
    h.chat_until(&s, "half a reply", |e| matches!(e, ChatEvent::Delta { .. }));
    let queued = h.send(&s, MAIN, "never read");
    h.chat_until(&s, "the queued prompt", |e| *e == ChatEvent::Prompt { prompt: queued.clone(), stage: PromptStage::Queued });
    let pgid = h.hosts.pgid(&s).unwrap_or_else(|| panic!("a running CLI"));
    // SAFETY: kill(2) on the CLI's own process group, which the test's host owns.
    unsafe { libc::kill(-pgid, libc::SIGKILL) };
    let exit = h.chat_until(&s, "the crash", |e| matches!(e, ChatEvent::Exit { .. }));
    assert!(matches!(exit.event, ChatEvent::Exit { exit } if !exit.closed && exit.during_turn));
    assert_eq!(h.returned_texts(&s), ["never read"]);
    assert!(wait_group_gone(pgid, NEVER));
    h.send(&s, MAIN, "again");
    h.chat_until(&s, "a new host's reply", ended);
    assert!(streamed(&mut h, &s).contains("Echo: again"), "the next send starts a new host, resuming the file");
    h.hosts.shutdown();
}

#[test]
fn a_claude_crash_settles_the_lines_claude_wrote_before_its_exit() {
    let mut h = harness();
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    // The question's line and its request are out; the stand-in holds before its block's stop (its 17th line).
    h.send(&s, MAIN, "ask hold=@17");
    h.chat_until(&s, "the question", |e| matches!(e, ChatEvent::Request { .. }));
    assert!(!h.chats(&s).iter().any(|e| matches!(e, ChatEvent::BlockStop { .. } | ChatEvent::Settled { .. })), "held before the stop");
    let pgid = h.hosts.pgid(&s).unwrap_or_else(|| panic!("a running CLI"));
    // SAFETY: kill(2) on the CLI's own process group, which the test's host owns.
    unsafe { libc::kill(-pgid, libc::SIGKILL) };
    h.chat_until(&s, "the crash", |e| matches!(e, ChatEvent::Exit { .. }));
    let events = h.chats(&s);
    let settled = events.iter().position(|e| matches!(e, ChatEvent::Settled { .. }));
    let exit = events.iter().position(|e| matches!(e, ChatEvent::Exit { .. }));
    assert!(settled.is_some() && settled < exit, "the written line settles before the exit: {events:#?}");
    assert!(wait_group_gone(pgid, NEVER));
}
