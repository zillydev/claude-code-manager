use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ccm_core::real::lanes::Lanes;
use ccm_core::{Backend, Command, Event, FakeBackend};
use ccm_domain::backend::chat::{ChatCommand, ChatEnvelope, ChatEvent, HostPhase, PromptId};
use ccm_domain::{Provider, SessionId};

use super::super::tests::{Temp, id, mkdir};
use super::super::{OUTSIDE, REFUSED};
use super::{LiveLanes, lock};

/// Two lanes with a child each, and a sibling folder beside them.
struct Rig {
    temp: Temp,
    fake: Arc<FakeBackend>,
    live: LiveLanes,
}

impl Rig {
    fn new(name: &str) -> Rig {
        Rig::with_pgid(name, Box::new(|_| None))
    }

    fn with_pgid(name: &str, pgid: super::PgidOf) -> Rig {
        let temp = Temp::new(&format!("lanes-{name}"));
        for dir in ["claude/child", "agy-home/child", "sibling"] {
            mkdir(&temp.0.join(dir));
        }
        let canonical = |dir: &str| temp.0.join(dir).canonicalize().unwrap_or_else(|e| panic!("canonicalize {dir}: {e}"));
        let lanes = Lanes { claude: canonical("claude"), agy_home: canonical("agy-home") };
        let fake = Arc::new(FakeBackend::new());
        let live = LiveLanes::new(Arc::clone(&fake) as Arc<dyn Backend>, lanes, pgid);
        live.drain();
        Rig { temp, fake, live }
    }

    fn dir(&self, rel: &str) -> String {
        self.temp.0.join(rel).display().to_string()
    }

    /// What `command` answers, and whether it reached the fake.
    fn send(&self, command: Command) -> (Vec<Event>, bool) {
        let before = self.fake.sent().len();
        self.live.send(command);
        (self.live.drain(), self.fake.sent().len() > before)
    }

    fn new_session(&self, provider: Provider, rel: &str) -> (Vec<Event>, bool) {
        self.send(Command::NewSession { provider, cwd: self.dir(rel) })
    }
}

fn send_to(session: &SessionId) -> Command {
    let command = ChatCommand::Send { prompt: PromptId("p1".into()), text: "hi".into(), images: Vec::new() };
    Command::Chat { session: session.clone(), window: "main#1".into(), command }
}

fn refused(error: &str) -> Vec<Event> {
    vec![Event::Failed { what: "live run".into(), error: error.into() }]
}

fn created(events: &[Event]) -> SessionId {
    events
        .iter()
        .find_map(|e| match e {
            Event::SessionCreated { session, .. } => Some(session.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no SessionCreated in {events:?}"))
}

#[test]
fn a_new_session_inside_its_lane_passes() {
    let rig = Rig::new("pass");
    for (provider, rel) in [(Provider::Claude, "claude/child"), (Provider::Agy, "agy-home/child")] {
        let (events, reached) = rig.new_session(provider, rel);
        assert!(reached, "{provider:?}");
        assert!(!events.iter().any(|e| matches!(e, Event::Failed { .. })), "{provider:?}: {events:?}");
        created(&events);
    }
}

#[test]
fn what_could_reach_past_the_lanes_is_refused_once() {
    let rig = Rig::new("refuse");
    let wakes = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&wakes);
    rig.live.add_waker(Arc::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
    }));
    let outside = [
        (Provider::Claude, "claude"),
        (Provider::Claude, "sibling"),
        (Provider::Claude, "claude/../sibling"),
        (Provider::Agy, "claude/child"),
        (Provider::Claude, "agy-home/child"),
        (Provider::Claude, "claude/missing"),
    ];
    for (provider, rel) in outside {
        assert_eq!(rig.new_session(provider, rel), (refused(OUTSIDE), false), "{provider:?} in {rel}");
    }
    assert_eq!(rig.send(Command::Delete { sessions: vec![id("s1")] }), (refused(REFUSED), false), "delete");
    assert_eq!(rig.send(Command::OpenInZed { dir: rig.dir("claude/child") }), (refused(REFUSED), false), "open in zed");
    assert_eq!(wakes.load(Ordering::SeqCst), outside.len() + 2, "every refusal wakes the windows");
}

#[test]
fn a_host_starts_only_on_a_session_this_run_made() {
    let rig = Rig::new("hosts");
    assert_eq!(rig.send(send_to(&id("discovered"))), (refused(OUTSIDE), false), "a session found in the lane");
    let ours = created(&rig.new_session(Provider::Claude, "claude/child").0);
    assert!(rig.send(send_to(&ours)).1, "this run's own session");

    let observe = |event| rig.live.observe(&event);
    observe(Event::SessionRekeyed { from: ours.clone(), to: id("renamed") });
    observe(Event::SessionRekeyed { from: id("discovered"), to: id("renamed-elsewhere") });
    observe(Event::Forked { from: ours.clone(), ask: 1, made: Ok(id("fork-of-ours")) });
    observe(Event::Forked { from: id("discovered"), ask: 2, made: Ok(id("fork-elsewhere")) });
    for session in ["renamed", "fork-of-ours"] {
        assert!(rig.send(send_to(&id(session))).1, "{session}");
    }
    for session in ["renamed-elsewhere", "fork-elsewhere"] {
        assert_eq!(rig.send(send_to(&id(session))), (refused(OUTSIDE), false), "{session}");
    }
}

#[test]
fn a_hosts_group_is_logged_once_per_generation() {
    let rig = Rig::with_pgid("groups", Box::new(|s: &SessionId| (s.as_str() != "gone").then_some(4242)));
    let phase = |session: &str, host, phase| {
        let env = ChatEnvelope { session: id(session), host, seq: 1, event: ChatEvent::Phase { phase } };
        rig.live.observe(&Event::Chat(env));
    };
    phase("s1", 1, HostPhase::Starting);
    phase("s1", 1, HostPhase::Live);
    phase("s1", 1, HostPhase::Live);
    phase("s1", 2, HostPhase::Live);
    phase("gone", 1, HostPhase::Live);
    let grouped = lock(&rig.live.grouped).clone();
    assert_eq!(grouped, [(id("s1"), 1), (id("s1"), 2)].into_iter().collect());
}

#[test]
fn shutdown_reaches_the_backend() {
    let rig = Rig::new("shutdown");
    rig.live.shutdown();
    assert!(rig.fake.is_shut_down());
    assert_eq!(rig.live.paths(), rig.fake.paths());
}
