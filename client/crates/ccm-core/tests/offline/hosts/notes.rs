//! Codex's async notes (`agentMessage` with `delivery: "async"`): the host passes one on to the windows while the turn
//! runs on, and it never opens a request card, so nothing waits on an answer and Close is never refused for it.

use ccm_domain::Provider;
use ccm_domain::backend::chat::{AsyncQuestion, ChatCommand, ChatEvent, RunState};
use ccm_domain::session::SessionState;

use super::Harness;
use super::script::{Factory, next};
use crate::MAIN;

#[test]
fn an_async_note_reaches_the_windows_and_leaves_the_turn_running() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.minted(Provider::Codex);
    h.send(&s, MAIN, "migrate the db");
    let host = next(&started);
    host.say(ChatEvent::Run { run: RunState::Running });
    let note = ChatEvent::AsyncNote {
        text: "Which db?".into(),
        questions: vec![AsyncQuestion { title: "db".into(), options: vec!["pg".into()] }],
    };
    host.say(note.clone());
    assert!(h.chats(&s).contains(&note));
    assert_eq!(h.hosts.activity()[0].state, SessionState::Running, "a note asks nothing of the user");
    h.chat(&s, MAIN, ChatCommand::Snapshot);
    let snapshot = super::snapshot(&mut h, &s);
    assert!(snapshot.requests.is_empty(), "no card opened");
    h.chat(&s, MAIN, ChatCommand::Close { force: false });
    assert!(!h.chats(&s).iter().any(|e| matches!(e, ChatEvent::CloseRefused { .. })), "nothing pends to refuse a close for");
}
