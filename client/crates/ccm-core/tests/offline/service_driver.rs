//! The service transport with a stub `Reach`, a wire that says what the test tells it to, and the service played by a
//! loopback server.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use ccm_core::driver::{ChatDriver, DriverError, DriverInput};
use ccm_core::hosts::wall_clock;
use ccm_core::http::{Abort, Endpoint, Method};
use ccm_core::service_driver::{Call, Heard, Holder, NoService, Reach, Reached, Say, ServiceDriver};
use ccm_core::wire::{Output, Wire};
use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatEvent, HostExit};
use serde_json::{Value, json};

use crate::NEVER;
use crate::http::{Asked, Server};

/// How far off `Wire::due` a timer set by the word `timer` is.
const TIMER_MS: i64 = 30;

/// Reports what it hears, and says each word of an input: `holders`, `start`, `timer` or a path to get. It gives its
/// session up on the event `"give up"` and on a timer set by `deadline`.
struct Told {
    heard: mpsc::Sender<Heard>,
    first: &'static str,
    next: u64,
    due: Option<i64>,
    deadline: bool,
}

impl Told {
    fn say(&mut self, words: &str, now_ms: i64) -> Output<Say> {
        let mut out = Output::default();
        for word in words.split_whitespace() {
            self.next += 1;
            let id = self.next;
            match word {
                "holders" => out.lines.push(Say::Holders { id }),
                "start" => out.lines.push(Say::Start),
                "timer" | "deadline" => (self.due, self.deadline) = (Some(now_ms + TIMER_MS), word == "deadline"),
                path => out.lines.push(Say::Call(Call { id, method: Method::Get, path: path.into(), body: None })),
            }
        }
        out
    }
}

impl Wire for Told {
    type Say = Say;
    type Heard = Heard;

    fn start(&mut self) -> Output<Say> {
        self.say(self.first, 0)
    }

    fn hear(&mut self, heard: &Heard, _now_ms: i64) -> Output<Say> {
        self.heard.send(heard.clone()).ok();
        Output { fail_start: *heard == Heard::Event(json!("give up")), ..Output::default() }
    }

    fn input(&mut self, input: DriverInput, now_ms: i64) -> Result<Output<Say>, DriverError> {
        let DriverInput::SetMode { mode } = input else { return Err(DriverError::Unsupported(format!("{input:?}"))) };
        Ok(self.say(&mode, now_ms))
    }

    fn wake(&mut self) -> Output<Say> {
        self.say("start", 0)
    }

    fn live(&self) -> bool {
        false
    }

    fn in_turn(&self) -> bool {
        false
    }

    fn due(&self) -> Option<i64> {
        self.due
    }

    /// Heard as an event, with how late it is.
    fn tick(&mut self, now_ms: i64) -> Output<Say> {
        let due = self.due.take().unwrap();
        self.heard.send(Heard::Event(json!({"late": now_ms - due}))).ok();
        Output { fail_start: self.deadline, ..Output::default() }
    }
}

/// A service whose process, state file, runs and refusals the test sets.
struct Stub {
    at: Endpoint,
    /// Its process answers. One that does not was stopped or crashed, as `file` says.
    up: AtomicBool,
    file: AtomicBool,
    /// What a `reach` waits for while the service goes down.
    going: Mutex<Option<mpsc::Receiver<()>>>,
    run: Mutex<&'static str>,
    refuse: AtomicBool,
    /// Each `reach`, by its `start`.
    reached: mpsc::Sender<bool>,
    looked: mpsc::Sender<()>,
}

struct Handle(Arc<Stub>);

impl Reach for Handle {
    fn reach(&self, start: bool, _abort: &Abort) -> Result<Reached, NoService> {
        if let Some(gone) = self.0.going.lock().unwrap().take() {
            gone.recv_timeout(NEVER).unwrap();
        }
        let refused = self.0.refuse.load(Ordering::SeqCst);
        let starts = start && !refused;
        self.0.file.fetch_or(starts, Ordering::SeqCst);
        let runs = self.0.up.fetch_or(starts, Ordering::SeqCst) || starts;
        // Once the file is written, which the test may then remove.
        self.0.reached.send(start).ok();
        if refused {
            return Err(NoService::Refused("switched off".into()));
        }
        if !runs {
            return Err(NoService::NotRunning);
        }
        let instance = self.0.run.lock().unwrap().to_string();
        Ok(Reached { at: self.0.at.clone(), instance, version: "2.6.7".into() })
    }

    fn left_behind(&self) -> bool {
        self.0.looked.send(()).ok();
        self.0.file.load(Ordering::SeqCst)
    }

    fn holders(&self) -> Vec<Holder> {
        vec![holder()]
    }
}

fn holder() -> Holder {
    Holder { pid: 42, started_ms: 7, name: "opencode acp".into() }
}

struct Rig {
    server: Server,
    driver: ServiceDriver<Told>,
    stub: Arc<Stub>,
    heard: mpsc::Receiver<Heard>,
    events: mpsc::Receiver<ChatEvent>,
    reached: mpsc::Receiver<bool>,
    looked: mpsc::Receiver<()>,
}

impl Rig {
    /// A driver whose wire says `first` as it starts, over a service that refuses to run when `refuse`.
    fn start(first: &'static str, refuse: bool) -> Rig {
        let ((reached_tx, reached), (looked_tx, looked)) = (mpsc::channel(), mpsc::channel());
        let ((heard_tx, heard), (events_tx, events)) = (mpsc::channel(), mpsc::channel());
        let server = Server::new();
        let stub = Arc::new(Stub {
            at: server.endpoint(),
            up: AtomicBool::new(false),
            file: AtomicBool::new(false),
            going: Mutex::new(None),
            run: Mutex::new("one"),
            refuse: AtomicBool::new(refuse),
            reached: reached_tx,
            looked: looked_tx,
        });
        let wire = Told { heard: heard_tx, first, next: 0, due: None, deadline: false };
        let sink = Arc::new(move |event| drop(events_tx.send(event)));
        let driver = ServiceDriver::open(Provider::Codex, "test", Handle(Arc::clone(&stub)), wire, sink, wall_clock()).unwrap();
        Rig { server, driver, stub, heard, events, reached, looked }
    }

    /// A driver whose event stream is open, and the stream.
    fn up() -> (Rig, Asked) {
        let rig = Rig::start("", false);
        // A host is made for a send.
        rig.started();
        let stream = rig.stream("one");
        (rig, stream)
    }

    /// Takes the driver's connection to the event stream and waits for its `Up`.
    fn stream(&self, instance: &str) -> Asked {
        let stream = self.server.next();
        assert_eq!(stream.line(), "GET /api/event");
        let stream = stream.stream();
        stream.event(r#"{"type":"server.connected"}"#);
        assert_eq!(self.hear(), Heard::Up { instance: instance.into(), version: "2.6.7".into() });
        stream
    }

    /// A driver that said `/slow /command` on the last stream and waits for the slow one's answer to tell of the next,
    /// with one event read ahead: that call, that stream.
    fn behind_a_slow_call() -> (Rig, Asked, Asked) {
        let (rig, stream) = Rig::up();
        rig.say("/slow /command");
        let slow = rig.call("/slow");
        drop(stream);
        assert_eq!(rig.hear(), Heard::Down { stopped: false });
        let stream = rig.server.next().stream();
        stream.event("{}\n\ndata: 1");
        let early = rig.heard.recv_timeout(Duration::from_millis(300));
        assert!(early.is_err(), "{early:?} came before the calls of the last stream were answered");
        (rig, slow, stream)
    }

    /// Ends `stream` as a crash does.
    fn crash(&self, stream: Asked) {
        self.stub.up.store(false, Ordering::SeqCst);
        drop(stream);
        assert_eq!(self.hear(), Heard::Down { stopped: false });
        self.asked();
    }

    /// Ends `stream` as a stop does, the state file going a moment after the process, and sees the host leave the service so.
    fn stop(&self, stream: Asked) {
        while self.looked.try_recv().is_ok() {}
        self.crash(stream);
        self.stub.file.store(false, Ordering::SeqCst);
        assert_eq!(self.hear(), Heard::Down { stopped: true });
        self.left_alone();
    }

    /// The service was looked for, and not started.
    fn asked(&self) {
        assert_eq!(self.reached.recv_timeout(NEVER), Ok(false));
    }

    /// It was started if need be.
    fn started(&self) {
        assert_eq!(self.reached.recv_timeout(NEVER), Ok(true));
    }

    fn left_alone(&self) {
        for _ in 0..3 {
            self.looked.recv_timeout(NEVER).unwrap();
        }
        assert!(self.reached.try_recv().is_err(), "nothing starts a stopped service unasked");
    }

    fn say(&self, words: &str) {
        self.driver.input(DriverInput::SetMode { mode: words.into() }).unwrap();
    }

    fn hear(&self) -> Heard {
        self.heard.recv_timeout(NEVER).unwrap_or_else(|_| panic!("nothing was heard"))
    }

    fn call(&self, path: &str) -> Asked {
        let asked = self.server.next();
        assert_eq!(asked.line(), format!("GET {path}"));
        asked
    }

    /// The next event, the only kind this wire's host makes.
    fn exit(&self) -> HostExit {
        match self.events.recv_timeout(NEVER) {
            Ok(ChatEvent::Exit { exit }) => exit,
            other => panic!("{other:?} is no exit"),
        }
    }
}

fn reply(id: u64, status: u16, body: Value) -> Heard {
    Heard::Reply { id, status, body }
}

fn unanswered(id: u64) -> Heard {
    reply(id, 0, json!("the service is not connected"))
}

#[test]
fn what_is_said_goes_out_one_at_a_time_and_in_order() {
    let (rig, stream) = Rig::up();
    rig.say("/a holders /b /c");
    let first = rig.call("/a");
    assert!(rig.server.quiet(), "the second waits for the first's answer");
    stream.event(r#"{"n":1}"#);
    assert_eq!(rig.hear(), Heard::Event(json!({"n": 1})), "an event does not wait for a call");
    first.answer(200, r#"{"data":[]}"#);
    assert_eq!(rig.hear(), reply(1, 200, json!({"data": []})));
    assert_eq!(rig.hear(), Heard::Holders { id: 2, programs: vec![holder()] });
    rig.call("/b").answer(204, "");
    assert_eq!(rig.hear(), reply(3, 204, Value::Null));
    rig.call("/c").answer(502, "not json");
    assert_eq!(rig.hear(), reply(4, 502, json!("not json")));
}

#[test]
fn a_call_with_no_stream_open_is_answered_at_once() {
    let rig = Rig::start("/a", false);
    assert_eq!(rig.hear(), unanswered(1));
    rig.stream("one");
}

#[test]
fn a_crash_is_started_again_and_its_next_run_is_named() {
    let (rig, stream) = Rig::up();
    *rig.stub.run.lock().unwrap() = "two";
    rig.crash(stream);
    rig.started();
    rig.stream("two");
}

#[test]
fn a_dropped_stream_is_opened_again_on_the_service_that_still_runs() {
    let (rig, stream) = Rig::up();
    drop(stream);
    assert_eq!(rig.hear(), Heard::Down { stopped: false });
    rig.stream("one");
    rig.asked();
    assert!(rig.reached.try_recv().is_err(), "nothing was started");
}

/// It ends its streams at once and its process only once all it runs has ended, with the state file there until then.
#[test]
fn a_service_slow_to_stop_is_no_crash() {
    let (rig, stream) = Rig::up();
    let (gone, going) = mpsc::channel();
    *rig.stub.going.lock().unwrap() = Some(going);
    rig.stub.up.store(false, Ordering::SeqCst);
    drop(stream);
    assert_eq!(rig.hear(), Heard::Down { stopped: false });
    let early = rig.heard.recv_timeout(ccm_core::timing::SERVICE_SETTLE + Duration::from_millis(300));
    assert!(early.is_err(), "{early:?} came while the service was still going down");
    gone.send(()).unwrap();
    rig.asked();
    rig.stub.file.store(false, Ordering::SeqCst);
    assert_eq!(rig.hear(), Heard::Down { stopped: true });
    rig.left_alone();
}

#[test]
fn a_stopped_service_stays_so_until_the_user_sends_something() {
    let (rig, stream) = Rig::up();
    rig.stop(stream);
    rig.say("/a start");
    assert_eq!(rig.hear(), unanswered(1));
    rig.started();
    let stream = rig.stream("one");
    // A start said while the service ran says nothing about a later stop.
    rig.say("start holders");
    assert_eq!(rig.hear(), Heard::Holders { id: 4, programs: vec![holder()] });
    rig.stop(stream);
    rig.driver.wake();
    rig.started();
}

#[test]
fn a_start_that_comes_to_nothing_is_not_made_again() {
    let (rig, stream) = Rig::up();
    rig.stop(stream);
    rig.say("start");
    rig.started();
    rig.stub.up.store(false, Ordering::SeqCst);
    rig.stub.file.store(false, Ordering::SeqCst);
    while rig.looked.try_recv().is_ok() {}
    drop(rig.server.next());
    rig.asked();
    rig.left_alone();
    assert!(rig.heard.try_recv().is_err(), "the wire knows it is stopped");
}

#[test]
fn a_stopped_service_another_program_starts_is_joined() {
    let (rig, stream) = Rig::up();
    rig.stop(stream);
    *rig.stub.run.lock().unwrap() = "two";
    rig.stub.up.store(true, Ordering::SeqCst);
    rig.stub.file.store(true, Ordering::SeqCst);
    rig.asked();
    rig.stream("two");
}

/// The wire gives a call up for lost once it hears of the next stream, so sending it then could run a command twice.
#[test]
fn a_call_said_before_an_up_is_never_sent_after_it() {
    let (rig, slow, _stream) = Rig::behind_a_slow_call();
    rig.say(&"/command ".repeat(100));
    slow.answer(200, "1");
    assert_eq!(rig.hear(), reply(1, 200, json!(1)));
    for id in 2..=102 {
        assert_eq!(rig.hear(), unanswered(id));
    }
    assert!(matches!(rig.hear(), Heard::Up { .. }));
    assert_eq!(rig.hear(), Heard::Event(json!(1)));
    rig.say("/next");
    rig.call("/next").answer(200, "2");
    assert_eq!(rig.hear(), reply(103, 200, json!(2)));
}

#[test]
fn a_close_before_an_up_ends_the_host_without_it() {
    let (rig, _slow, _stream) = Rig::behind_a_slow_call();
    rig.driver.close();
    assert!(rig.exit().closed);
    let Rig { driver, heard, .. } = rig;
    drop(driver);
    // The replies to the calls it cut may come behind the exit, where the wire hears none.
    let news: Vec<Heard> = heard.iter().filter(|heard| !matches!(heard, Heard::Reply { .. })).collect();
    assert_eq!(news, []);
}

#[test]
fn a_timer_an_input_set_runs_when_it_is_due() {
    let (rig, _stream) = Rig::up();
    for _ in 0..2 {
        rig.say("timer");
        let Heard::Event(tick) = rig.hear() else { panic!("not a tick") };
        assert!(tick["late"].as_i64().is_some_and(|late| late >= 0), "{tick} is before it was due");
    }
}

#[test]
fn a_close_cuts_a_blocked_call_and_stream_and_leaves_one_exit() {
    let (rig, stream) = Rig::up();
    rig.say("/slow /never");
    let slow = rig.call("/slow");
    rig.driver.close();
    let exit = rig.exit();
    assert_eq!((exit.closed, exit.code, exit.stderr_tail), (true, None, Vec::new()));
    slow.gone();
    stream.gone();
    assert!(rig.server.quiet(), "nothing more is sent");
    assert_eq!(rig.driver.input(DriverInput::SetMode { mode: "/late".into() }), Err(DriverError::Gone));
    assert_eq!(rig.events.recv_timeout(NEVER), Err(mpsc::RecvTimeoutError::Disconnected), "the exit is the last event");
}

/// While it waits to see whether the service was stopped, and while it waits for a stopped one.
#[test]
fn a_close_ends_a_host_without_a_service_and_starts_none() {
    let closes = |rig: Rig| {
        rig.driver.close();
        assert!(rig.exit().closed);
        assert!(rig.reached.try_recv().is_err());
    };
    let (rig, stream) = Rig::up();
    rig.crash(stream);
    closes(rig);
    let (rig, stream) = Rig::up();
    rig.stop(stream);
    closes(rig);
}

#[test]
fn a_dropped_driver_ends_its_connections_and_threads() {
    let (rig, stream) = Rig::up();
    let Rig { driver, events, heard, .. } = rig;
    drop(driver);
    stream.gone();
    let last = events.recv_timeout(NEVER);
    assert!(matches!(&last, Ok(ChatEvent::Exit { exit }) if exit.closed), "{last:?}");
    assert_eq!(heard.recv_timeout(NEVER), Err(mpsc::RecvTimeoutError::Disconnected), "each thread held the wire");
}

#[test]
fn a_service_that_cannot_be_had_ends_the_host_with_the_reason() {
    let rig = Rig::start("", true);
    let exit = rig.exit();
    assert_eq!((exit.stderr_tail, exit.at_start, exit.closed), (vec!["switched off".to_owned()], true, false));
}

#[test]
fn an_answer_that_is_no_event_stream_ends_the_host_with_the_reason() {
    for (status, why) in [(404, "GET /api/event answered 404"), (200, "GET /api/event answered with no event stream")] {
        let rig = Rig::start("", false);
        rig.server.next().answer(status, "<html>");
        assert_eq!(rig.exit().stderr_tail, [why]);
    }
}

#[test]
fn a_service_that_is_still_starting_is_asked_again() {
    let rig = Rig::start("", false);
    rig.server.next().answer(503, r#"{"code":"service_starting"}"#);
    rig.stream("one");
}

#[test]
fn a_wire_that_cannot_open_its_session_ends_the_transport() {
    let (told, told_stream) = Rig::up();
    told_stream.event(r#""give up""#);
    let (late, late_stream) = Rig::up();
    late.say("deadline");
    for (rig, stream) in [(told, told_stream), (late, late_stream)] {
        let exit = rig.exit();
        assert_eq!((exit.at_start, exit.closed), (true, false));
        stream.gone();
    }
}
