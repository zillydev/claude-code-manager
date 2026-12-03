//! Hosts over the real `AgyDriverFactory` against `client/scripts/fake-agy-acp` under a temp HOME, whose real
//! `conversations/<id>.db` the settle reads.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ccm_core::agy::AgyDriverFactory;
use ccm_core::hosts::Cli;
use ccm_core::process::wait_group_gone;
use ccm_domain::backend::chat::{ChatCommand, ChatEvent};
use ccm_domain::backend::request::{Answer, RequestAnswer};
use ccm_domain::session::{Provider, SessionId};
use ccm_domain::{Command, Event};
use claude_code_manager_core::store::agy::agy_step_uuid;

use super::{Harness, path};
use crate::{MAIN, NEVER, ended};

fn fake() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/fake-agy-acp")
}

fn harness(version: &str) -> Harness {
    let version = version.to_string();
    Harness::with(Arc::new(AgyDriverFactory), move |launch, dir| {
        let env = vec![("FAKE_AGY_ACP_LOG".into(), path(&dir.join("stdin.jsonl"))), ("FAKE_AGY_VERSION".into(), version)];
        launch.agy = Cli { program: fake(), args: Vec::new(), env, env_remove: Vec::new() };
    })
}

/// A fresh Agy session, already followed to the id agy minted for it once its first prompt `text` went.
fn started(h: &mut Harness, text: &str) -> (SessionId, ccm_domain::backend::chat::PromptId) {
    h.window(MAIN);
    h.cmd(Command::NewSession { provider: Provider::Agy, cwd: path(&h.work()) });
    let Some(Event::SessionCreated { session: minted, .. }) = h.drain().last().cloned() else { panic!("a created session") };
    let prompt = h.send(&minted, MAIN, text);
    let Event::SessionRekeyed { to, .. } = h.until("the rekey", |e| matches!(e, Event::SessionRekeyed { from, .. } if *from == minted))
    else {
        panic!()
    };
    (to, prompt)
}

fn streamed(h: &mut Harness, session: &SessionId) -> String {
    h.chats(session).into_iter().filter_map(|e| if let ChatEvent::Delta { text, .. } = e { Some(text) } else { None }).collect()
}

#[test]
fn an_agy_session_replies_settles_reports_a_hidden_error_asks_and_ends_with_its_group() {
    let mut h = harness("1.5.22");
    let (s, first) = started(&mut h, "echo hi");
    h.chat_until(&s, "the reply's end", ended);
    assert!(streamed(&mut h, &s).contains("Echo: echo hi"));
    let cid = uuid::Uuid::parse_str(s.as_str()).unwrap_or_else(|e| panic!("{e}"));
    let named = ChatEvent::PromptSettled { prompt: first, uuid: agy_step_uuid(cid, 0).to_string() };
    assert!(h.chats(&s).contains(&named), "the prompt is named by its user step");

    let failing = h.send(&s, MAIN, "fail");
    let failure = h.chat_until(&s, "the hidden failure", |e| matches!(e, ChatEvent::Failure { .. }));
    let ChatEvent::Failure { failure } = failure.event else { panic!() };
    assert_eq!(failure.prompts, [failing], "{failure:?}");
    assert!(failure.message.contains("quota exceeded"), "{failure:?}");

    h.send(&s, MAIN, "ask");
    let asked = h.chat_until(&s, "the question", |e| matches!(e, ChatEvent::Request { .. }));
    let ChatEvent::Request { card } = asked.event else { panic!() };
    // An `interaction_` permission is a question: it is answered with a chosen option, never permitted.
    let picked = Answer { chosen: vec!["opt_red".into()], typed: None };
    let answer = RequestAnswer::Answers { answers: vec![("interaction_1".into(), picked)] };
    h.chat(&s, MAIN, ChatCommand::Answer { request: card.id.clone(), answer });
    h.chat_until(&s, "the answered turn's end", ended);
    assert!(streamed(&mut h, &s).contains("answered opt_red"));

    let pgid = h.hosts.pgid(&s).unwrap_or_else(|| panic!("a running CLI"));
    h.hosts.shutdown();
    assert!(wait_group_gone(pgid, NEVER), "no member of agy's group outlives the quit");
}

#[test]
fn an_old_agys_held_prompt_returns_when_it_crashes() {
    let mut h = harness("1.4.0");
    let (s, _) = started(&mut h, "hold");
    h.chat_until(&s, "half a reply", |e| matches!(e, ChatEvent::Delta { .. }));
    h.send(&s, MAIN, "held back");
    let pgid = h.hosts.pgid(&s).unwrap_or_else(|| panic!("a running CLI"));
    // SAFETY: kill(2) on the CLI's own process group, which the test's host owns.
    unsafe { libc::kill(-pgid, libc::SIGKILL) };
    h.chat_until(&s, "the crash", |e| matches!(e, ChatEvent::Exit { exit } if !exit.closed));
    assert_eq!(h.returned_texts(&s), ["held back"]);
    assert!(wait_group_gone(pgid, NEVER));
    h.hosts.shutdown();
}
