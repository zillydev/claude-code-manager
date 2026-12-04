//! The fake backend runs the real host manager: one scripted conversation (a held turn, a prompt queued behind it, a
//! setting, the release, a snapshot, a close) sent through `FakeBackend` and through `Hosts` over a
//! `FakeDriverFactory` of the same scenario reads as the same envelopes and activity, event for event.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, mpsc};

use ccm_core::fake::hooks::IDLE;
use ccm_core::fake::{FakeBackend, FakeDriverFactory, FakeHooks};
use ccm_core::hosts::{HostStores, Hosts, Launch};
use ccm_core::persist::ReturnedStore;
use ccm_core::{Backend, Command, Event};
use ccm_domain::SessionId;
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, PromptId};

use super::{Fb, MAIN, data, sid};
use crate::NEVER;

/// The conversation, sent through `send` with `hooks` on the same drivers.
fn converse(send: &dyn Fn(Command), hooks: &FakeHooks, s: &SessionId) {
    let chat = |command| send(Command::Chat { session: s.clone(), window: MAIN.into(), command });
    let prompt = |id: &str, text: &str| ChatCommand::Send { prompt: PromptId(id.into()), text: text.into(), images: Vec::new() };
    send(Command::WindowOpened { key: MAIN.into(), window_number: Some(7) });
    send(Command::WindowListening { key: MAIN.into() });
    hooks.hold(s, "stream-1");
    chat(prompt("p-1", "Go deeper: what happens on a rewrite?"));
    assert!(hooks.wait_parked(s, "stream-1", NEVER));
    chat(prompt("p-2", "And when the inode changes?"));
    chat(ChatCommand::SetModel { model: Some("claude-sonnet-4-5".into()) });
    assert!(hooks.wait_parked(s, "stream-1", NEVER));
    hooks.release(s, "stream-1");
    assert_eq!(hooks.wait_settled(s, NEVER).as_deref(), Some(IDLE));
    chat(ChatCommand::Snapshot);
    chat(ChatCommand::Close { force: false });
}

/// The envelopes and activity of `events` up to the close's exit, the store's own events left out.
fn hosts_part(events: &[Event]) -> Vec<Event> {
    let end = events.iter().position(closed).map_or(events.len(), |at| at + 1);
    events[..end].iter().filter(|e| matches!(e, Event::Chat(_) | Event::Activity(_))).cloned().collect()
}

fn closed(event: &Event) -> bool {
    matches!(event, Event::Chat(env) if matches!(&env.event, ChatEvent::Exit { exit } if exit.closed))
}

#[test]
fn a_conversation_reads_the_same_through_the_backend_as_through_the_hosts() {
    let mut scenario = data("claude-streaming");
    scenario.live.clear();
    let s = sid(0x201);

    let mut fb = Fb::on(FakeBackend::from_data(scenario.clone()));
    converse(&|c| fb.backend.send(c), fb.hooks.driver(), &s);
    fb.until("the close", closed);
    let through_backend = hosts_part(&fb.seen);

    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let factory = FakeDriverFactory::from_scenario(&scenario);
    let (tx, rx) = mpsc::channel();
    let sink = Arc::new(move |batch: Vec<Event>| batch.into_iter().for_each(|e| drop(tx.send(e))));
    let launch = Launch { claude_root: dir.path().join("claude"), agy_home: dir.path().join("agy"), ..Launch::default() };
    let returned = Arc::new(ReturnedStore::new(dir.path().join("returned.json")));
    // Both read the backend's clock, so their activity rows are stamped alike.
    let now = Arc::new(AtomicI64::new(fb.backend.now_ms()));
    factory.set_clock(Arc::clone(&now));
    let stores = HostStores { clock: Arc::new(move || now.load(Ordering::SeqCst)), ..HostStores::returning(returned) };
    let hosts = Hosts::new(Arc::new(factory.clone()), launch, sink, stores);
    hosts.learn(&scenario.rows);
    converse(
        &|c| {
            assert_eq!(hosts.handle(c), None, "a hosts command");
        },
        &factory.hooks(),
        &s,
    );
    let mut direct = Vec::new();
    while !direct.last().is_some_and(closed) {
        direct.push(rx.recv_timeout(NEVER).unwrap_or_else(|e| panic!("no close: {e}; saw {direct:#?}")));
    }

    assert!(through_backend.len() > 30, "a whole conversation: {through_backend:#?}");
    assert_eq!(through_backend, hosts_part(&direct));
}
