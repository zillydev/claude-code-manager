//! What the hosts give any driver, whatever its provider: `before_disk_delta` runs the driver's `sync_before_disk_delta`
//! off the hosts' lock, so what the driver says through its sink there is heard before the call returns, and a CLI that
//! names its own session is followed there. An Agy host's sync racing its own wire settles each block once, and a
//! closing host is still synced until its `Exit`, though it takes no more prompts.

use std::sync::mpsc;

use ccm_domain::Event;
use ccm_domain::backend::chat::{BlockKind, ChatCommand, ChatEvent, ChatInfo, HostPhase, PromptStage, RunState, StepBlock};
use ccm_domain::session::{Provider, SessionId};
use claude_code_manager_core::store::agy::agy_step_uuid;

use super::agy::{ended, info, planner, step, steps_db};
use super::script::{Factory, next};
use super::{Harness, claude_info};
use crate::{MAIN, NEVER};

#[test]
fn a_drivers_sync_runs_off_the_hosts_lock_and_is_heard_before_it_returns() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Claude);
    let prompt = h.send(&s, MAIN, "go");
    let host = next(&started);
    let synced = ChatEvent::PromptSettled { prompt, uuid: "line-1".into() };
    let (speaker, said) = (host.clone(), synced.clone());
    host.on_sync(move || speaker.say(said.clone()));
    let (hosts, session) = (h.hosts.clone(), s.clone());
    let (tx, done) = mpsc::channel();
    std::thread::spawn(move || {
        hosts.before_disk_delta(&session);
        tx.send(()).ok();
    });
    done.recv_timeout(NEVER).unwrap_or_else(|_| panic!("the sync waited on the hosts' lock: call it after releasing it"));
    assert!(h.chats(&s).contains(&synced), "heard by the time it returned");
}

#[test]
fn a_session_with_no_host_has_nothing_to_sync() {
    let (factory, _started) = Factory::new();
    let mut h = Harness::new(factory);
    let s = h.session(Provider::Agy);
    h.hosts.before_disk_delta(&s);
    assert!(h.chats(&s).is_empty());
}

#[test]
fn any_cli_that_names_its_own_session_is_followed_there() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let from = h.session(Provider::Claude);
    h.send(&from, MAIN, "hi");
    let host = next(&started);
    let to = SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap_or_else(|e| panic!("{e}"));
    host.say(ChatEvent::Info { info: ChatInfo { session: Some(to.clone()), ..claude_info() } });
    assert!(h.drain().contains(&Event::SessionRekeyed { from: from.clone(), to: to.clone() }));
    host.say(ChatEvent::Run { run: RunState::Running });
    assert!(h.chats(&to).contains(&ChatEvent::Run { run: RunState::Running }), "later events name the CLI's id");
    assert_eq!(h.hosts.activity()[0].session, to);
    h.steer(&to, MAIN, "more");
    assert_eq!(host.prompts().len(), 2, "the queue moved with it");
}

#[test]
fn an_agy_sync_racing_its_wire_settles_each_block_once_after_it_starts() {
    const BLOCKS: u32 = 40;
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Agy);
    let db = steps_db(&h, &s);
    step(&db, 0, 14, 3);
    let prompt = h.send(&s, MAIN, "go");
    let host = next(&started);
    host.say(info("1.5.22", None));
    host.say(ChatEvent::Prompt { prompt: prompt.clone(), stage: PromptStage::Started });
    host.say(ChatEvent::StreamStart { message_id: "agy-1".into(), model: None, effort: None, prompts: vec![prompt], settles_each: false });
    step(&db, 1, 14, 3);
    let (hosts, session) = (h.hosts.clone(), s.clone());
    let (stop, stopped) = mpsc::channel::<()>();
    let (tx, done) = mpsc::channel();
    std::thread::spawn(move || {
        while stopped.try_recv().is_err() {
            hosts.before_disk_delta(&session);
        }
        tx.send(()).ok();
    });
    for index in 0..BLOCKS {
        let m = "agy-1".to_string();
        host.say(ChatEvent::BlockStart { message_id: m.clone(), index, block: BlockKind::Text, tool_name: None, tool_id: None });
        host.say(ChatEvent::BlockStop { message_id: m, index });
        planner(&db, i64::from(index) + 2, &[StepBlock::Text]);
    }
    stop.send(()).ok();
    done.recv_timeout(NEVER).unwrap_or_else(|_| panic!("the sync deadlocked with the wire"));
    host.say(ended());
    let cid = uuid::Uuid::parse_str(s.as_str()).unwrap_or_else(|e| panic!("{e}"));
    let events = h.chats(&s);
    for index in 0..BLOCKS {
        let at = |f: &dyn Fn(&ChatEvent) -> bool| events.iter().enumerate().filter(|(_, e)| f(e)).map(|(i, _)| i).collect::<Vec<_>>();
        let started = at(&|e| matches!(e, ChatEvent::BlockStart { index: i, .. } if *i == index));
        let settled = at(&|e| matches!(e, ChatEvent::Settled { index: i, .. } if *i == index));
        let [start] = started[..] else { panic!("block {index} started once: {started:?}") };
        let [settle] = settled[..] else { panic!("block {index} settled once: {settled:?} in {events:#?}") };
        let own = agy_step_uuid(cid, u64::from(index) + 2).to_string();
        assert!(start < settle, "block {index} settled after the window heard it start");
        assert_eq!(events[settle], ChatEvent::Settled { message_id: "agy-1".into(), index, uuid: own }, "on its own step");
    }
}

#[test]
fn a_closing_agy_host_still_settles_what_its_file_shows_until_its_exit() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Agy);
    let db = steps_db(&h, &s);
    step(&db, 0, 14, 3);
    let prompt = h.send(&s, MAIN, "go");
    let host = next(&started);
    host.say(info("1.5.22", None));
    host.say(ChatEvent::Prompt { prompt: prompt.clone(), stage: PromptStage::Started });
    host.say(ChatEvent::StreamStart { message_id: "agy-1".into(), model: None, effort: None, prompts: vec![prompt], settles_each: false });
    host.say(ChatEvent::BlockStart { message_id: "agy-1".into(), index: 0, block: BlockKind::Text, tool_name: None, tool_id: None });
    host.say(ChatEvent::BlockStop { message_id: "agy-1".into(), index: 0 });
    let (entered_tx, entered) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    host.on_close(move || {
        entered_tx.send(()).ok();
        released.recv_timeout(NEVER).ok();
    });
    h.chat(&s, MAIN, ChatCommand::Close { force: true });
    entered.recv_timeout(NEVER).unwrap_or_else(|e| panic!("the Close never reached the driver: {e}"));
    assert!(h.chats(&s).contains(&ChatEvent::Phase { phase: HostPhase::Closing }));
    h.send(&s, MAIN, "later");
    assert_eq!(host.prompts().len(), 1, "a closing host takes no prompt");

    step(&db, 1, 14, 3);
    planner(&db, 2, &[StepBlock::Text]);
    h.hosts.before_disk_delta(&s);
    let cid = uuid::Uuid::parse_str(s.as_str()).unwrap_or_else(|e| panic!("{e}"));
    let settled = ChatEvent::Settled { message_id: "agy-1".into(), index: 0, uuid: agy_step_uuid(cid, 2).to_string() };
    assert!(h.chats(&s).contains(&settled), "the row agy finished while closing settles its block before the delta draws it");

    release.send(()).ok();
    h.chat_until(&s, "the exit", |e| matches!(e, ChatEvent::Exit { .. }));
}
