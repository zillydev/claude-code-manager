//! The hooks L3 tests drive a fake through: held points stop a driver in order and per session, with no sleep anywhere;
//! injected events and exits reach the sink in order; and the disk tail sends each write as a delta.

use std::sync::Arc;

use ccm_core::driver::{DriverError, DriverFactory, DriverInput, Sink};
use ccm_core::fake::disk::apply_delta;
use ccm_core::fake::hooks::{ASK, EXITED, IDLE, LIVE, SETTLE, STREAM};
use ccm_core::fake::{Beat, DATA_SCENARIOS, DiskTail, DriverScript, FakeDriverFactory, Reply, Start, scenario_data};
use ccm_domain::Provider;
use ccm_domain::backend::chat::{Activity, ChatEvent, HostExit, HostPhase};

use super::{Host, kinds, session, spec};
use crate::NEVER;

#[test]
fn a_held_start_parks_before_live_and_replays_what_waited() {
    let factory = FakeDriverFactory::new();
    let id = session(0x41);
    factory.hooks().hold(&id, LIVE);
    let mut host = Host::start(&factory, Provider::Claude, id.clone()).unwrap_or_else(|e| panic!("{e}"));
    assert!(host.parked_at(LIVE).is_empty(), "nothing before Live");
    host.prompt("sent while starting", false);
    assert!(host.parked_at(LIVE).is_empty(), "the prompt waits for Live");
    factory.hooks().release(&id, LIVE);
    assert_eq!(host.settle().0, IDLE);
    let order = kinds(&host.seen);
    assert_eq!(order[..2], ["phase", "info"]);
    assert!(matches!(host.seen[0], ChatEvent::Phase { phase: HostPhase::Live }));
    assert!(order.contains(&"turn_ended".to_owned()));
    host.check_settled();
}

#[test]
fn holds_stop_each_session_in_order_until_its_own_release() {
    let factory = FakeDriverFactory::new();
    let (a, b) = (session(0x42), session(0x43));
    factory.script(a.clone(), DriverScript::claude(vec![Reply::new(vec![Beat::text("one two three four five six seven eight nine")])]));
    let mut first = Host::start(&factory, Provider::Claude, a.clone()).unwrap_or_else(|e| panic!("{e}"));
    let mut second = Host::start(&factory, Provider::Agy, b.clone()).unwrap_or_else(|e| panic!("{e}"));
    for id in [&a, &b] {
        factory.hooks().hold(id, STREAM);
        factory.hooks().hold(id, SETTLE);
    }
    first.prompt("one", false);
    second.prompt("two", false);
    let streamed = first.parked_at(STREAM);
    let deltas = streamed.iter().filter(|e| matches!(e, ChatEvent::Delta { .. })).count();
    assert_eq!((deltas, matches!(streamed.last(), Some(ChatEvent::Delta { .. }))), (2, true), "parked right after the middle delta");
    second.parked_at(STREAM);

    factory.hooks().release(&b, STREAM);
    let stopped = second.parked_at(SETTLE);
    assert!(matches!(stopped[..], [ChatEvent::BlockStop { .. }]), "{stopped:?}");
    assert!(second.turns().len() == 1, "the block's line is not written before the settle point");
    assert_eq!(factory.hooks().parked(&a).as_deref(), Some(STREAM), "the other session stays parked");
    assert!(first.drain().is_empty());

    factory.hooks().release(&b, SETTLE);
    assert_eq!(second.settle().0, IDLE);
    for point in [STREAM, SETTLE] {
        factory.hooks().release(&a, point);
    }
    assert_eq!(first.settle().0, IDLE);
    first.check_settled();
    second.check_settled();
}

#[test]
fn injected_events_and_exits_reach_the_sink_in_order() {
    let factory = FakeDriverFactory::new();
    let id = session(0x44);
    let mut host = Host::start(&factory, Provider::Claude, id.clone()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(host.settle().0, IDLE);
    let activity = ChatEvent::Activity { activity: Activity { label: Some("compacting".into()), ..Activity::default() } };
    assert!(factory.hooks().inject_event(&id, activity.clone()));
    assert_eq!(host.drain(), [activity]);
    let exit = HostExit { code: Some(137), stderr_tail: vec!["killed".into()], closed: false, at_start: false, during_turn: false };
    assert!(factory.hooks().inject_exit(&id, exit.clone()));
    assert_eq!(host.settle(), (EXITED.to_owned(), vec![ChatEvent::Exit { exit }]));
    assert!(!factory.hooks().inject_event(&id, ChatEvent::Run { run: Default::default() }), "nothing after Exit");
    assert!(matches!(host.input(DriverInput::SendNow), Err(DriverError::Gone)));
    assert!(!factory.hooks().inject_event(&session(0x45), ChatEvent::Run { run: Default::default() }), "no driver");
}

#[test]
fn the_disk_tail_resends_the_turn_that_grew() {
    let factory = FakeDriverFactory::new();
    let id = session(0x46);
    factory.script(id.clone(), DriverScript::claude(vec![Reply::new(vec![Beat::text("a"), Beat::point("mid"), Beat::text("b")])]));
    let disk = factory.disk();
    let writes = disk.watch();
    let mut tail = DiskTail::new(&disk, id.clone());
    let mut view = Vec::new();
    let mut host = Host::start(&factory, Provider::Claude, id.clone()).unwrap_or_else(|e| panic!("{e}"));
    factory.hooks().hold(&id, "mid");
    host.prompt("go", false);
    host.parked_at("mid");
    let first = tail.step(&disk).unwrap_or_else(|| panic!("no delta"));
    assert_eq!((first.from, first.turns.len()), (0, 2), "the prompt line and the reply so far");
    apply_delta(&mut view, &first);
    assert!(tail.step(&disk).is_none(), "nothing new while parked");
    factory.hooks().release(&id, "mid");
    assert_eq!(host.settle().0, IDLE);
    let grown = tail.step(&disk).unwrap_or_else(|| panic!("no delta"));
    assert_eq!((grown.from, grown.turns.len()), (1, 1), "the reply grew, so it is sent again");
    apply_delta(&mut view, &grown);
    assert_eq!(view, disk.turns(&id));
    assert_eq!(writes.try_iter().filter(|w| *w == id).count(), 3, "a write per line");
    host.check_settled();
}

#[test]
fn an_ended_driver_lets_go_of_its_sink_while_the_factory_lives() {
    let factory = FakeDriverFactory::new();
    let id = session(0x47);
    let token = Arc::new(());
    let held = Arc::downgrade(&token);
    let sink: Sink = Arc::new(move |_| {
        let _ = &token;
    });
    let mut driver = factory.start(Provider::Claude, spec(&id), sink).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(factory.hooks().wait_settled(&id, NEVER).as_deref(), Some(IDLE));
    assert!(held.upgrade().is_some());
    driver.close();
    assert_eq!(factory.hooks().wait_settled(&id, NEVER).as_deref(), Some(EXITED));
    drop(driver);
    assert!(held.upgrade().is_none(), "the hooks still hold the sink of an exited driver");
}

#[test]
fn an_exit_injected_mid_turn_ends_the_driver_there() {
    let factory = FakeDriverFactory::new();
    let id = session(0x48);
    let mut host = Host::start(&factory, Provider::Claude, id.clone()).unwrap_or_else(|e| panic!("{e}"));
    factory.hooks().hold(&id, STREAM);
    host.prompt("go", false);
    host.parked_at(STREAM);
    let exit = HostExit { code: Some(9), stderr_tail: Vec::new(), closed: false, at_start: false, during_turn: true };
    assert!(factory.hooks().inject_exit(&id, exit.clone()));
    assert_eq!(host.settle(), (EXITED.to_owned(), vec![ChatEvent::Exit { exit: exit.clone() }]));
    assert!(!factory.hooks().inject_exit(&id, exit), "an exited driver takes no second exit");
    host.check_settled();
}

#[test]
fn every_live_start_wired_as_documented_parks_where_its_scenario_shows_it() {
    for name in DATA_SCENARIOS {
        let data = scenario_data(name).unwrap_or_else(|| panic!("no scenario {name}"));
        let factory = FakeDriverFactory::from_scenario(&data);
        for start in &data.live {
            let script = &data.scripts[&start.session];
            if !matches!(script.start, Start::Live) {
                continue;
            }
            let what = format!("{name}/{}", start.session);
            start.hold.iter().for_each(|point| factory.hooks().hold(&start.session, point));
            let mut host = Host::start(&factory, script.provider, start.session.clone()).unwrap_or_else(|e| panic!("{what}: {e}"));
            for (at, (prompt, text)) in start.prompts.iter().enumerate() {
                host.send(prompt.clone(), text, at > 0);
            }
            let (at, _) = host.settle();
            let expected = start.hold.first().map_or(ASK, String::as_str);
            if at == IDLE || at == EXITED {
                // A start with nothing held and no card shows a turn that already ended (a failure, a crash).
                assert!(start.hold.is_empty() && !host.seen.iter().any(|e| matches!(e, ChatEvent::Request { .. })), "{what}: {at}");
                continue;
            }
            assert_eq!(at, expected, "{what}");
            let detached = host.seen.contains(&ChatEvent::Detached { active: true });
            if detached {
                assert!(!host.seen.contains(&ChatEvent::Detached { active: false }), "{what}: the background work still runs");
            } else {
                assert!(!kinds(&host.seen).contains(&"turn_ended".to_owned()), "{what}: mid-turn");
            }
            if at == ASK {
                assert!(host.seen.iter().any(|e| matches!(e, ChatEvent::Request { .. })), "{what}: on its card");
            } else if at.starts_with(STREAM) {
                assert!(host.live.blocks().iter().any(|b| !b.done && !b.text.is_empty()), "{what}: a block half streamed");
            }
            let queued = host.live.prompts().iter().filter(|p| !p.is_taken()).count();
            assert_eq!(queued, start.prompts.len() - 1, "{what}: the prompts behind the first wait as queue rows");
            host.check_view();
            start.hold.iter().for_each(|point| factory.hooks().release(&start.session, point));
        }
    }
}
