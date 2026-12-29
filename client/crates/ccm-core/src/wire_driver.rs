//! A `Wire` run over a transport: its state behind one lock, an emitter thread that hands the sink its events in the
//! order the wire made them (`ChatEvent::Exit` last), and the `ChatDriver` the hosts call.

use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak, mpsc};
use std::time::{Duration, Instant};

use ccm_domain::Provider;
use ccm_domain::backend::TitleFailure;
use ccm_domain::backend::chat::{ChatEvent, HostExit, PromptId};

use crate::driver::{ChatDriver, DriverError, DriverInput, Sink, TitleAsk, Titled};
use crate::hosts::Clock;
use crate::util::{lock, thread, wait};
use crate::wire::{Output, Wire};

/// What the transport's threads, the host's calls and the exit share.
pub(crate) struct Core<W: Wire> {
    state: Mutex<State<W>>,
    /// Notified after each step of the wire and at the exit.
    moved: Condvar,
}

/// Events are queued under its lock, so they keep their order.
struct State<W: Wire> {
    wire: W,
    events: mpsc::Sender<ChatEvent>,
    say: Option<mpsc::Sender<W::Say>>,
    /// How many things the wire has given the transport to say.
    said: u64,
    closed: bool,
    exited: bool,
    /// What the wire stamps events with.
    clock: Clock,
    /// For a title's thread, which must never keep a dropped driver's state alive.
    me: Weak<Core<W>>,
}

impl<W: Wire> State<W> {
    fn dispatch(&mut self, out: Output<W::Say>) {
        for event in out.events {
            self.events.send(event).ok();
        }
        if let Some(say) = &self.say {
            self.said += out.lines.len() as u64;
            for said in out.lines {
                say.send(said).ok();
            }
        }
        if let Some(ask) = out.title {
            let me = self.me.clone();
            if let Err(err) = thread("ccm-title-ask", move || answer_title(&me, &ask)) {
                let failed = Titled::Failed(TitleFailure::Failed(format!("could not start a thread: {err}")));
                let now = (self.clock)();
                let more = self.wire.titled(failed, now);
                self.dispatch(more);
            }
        }
    }
}

/// Asks `ask` and hands what it came to back to the wire, unless the host closed or the transport ended meanwhile: a
/// session still untitled is asked again when a host next opens it.
fn answer_title<W: Wire>(core: &Weak<Core<W>>, ask: &TitleAsk) {
    let titled = crate::claude::title_for(ask);
    let Some(core) = core.upgrade() else { return };
    let mut state = lock(&core.state);
    if state.closed || state.exited || state.say.is_none() {
        eprintln!("ccm-core: the host of {} closed before its title came ({titled:?})", ask.asker.claude.session);
        return;
    }
    let now = (state.clock)();
    let out = state.wire.titled(titled, now);
    core.step(&mut state, out);
}

/// A started `Core` and what its transport sends.
type Started<W> = (Arc<Core<W>>, mpsc::Receiver<<W as Wire>::Say>);

impl<W: Wire> Core<W> {
    /// Starts the emitter, named after `name`, and dispatches `wire.start()`.
    pub fn start(wire: W, name: &str, sink: Sink, clock: Clock) -> Result<Started<W>, DriverError> {
        let (event_tx, event_rx) = mpsc::channel();
        let (say_tx, say_rx) = mpsc::channel();
        let core = Arc::new_cyclic(|me| Core {
            state: Mutex::new(State {
                wire,
                events: event_tx,
                say: Some(say_tx),
                said: 0,
                closed: false,
                exited: false,
                clock,
                me: me.clone(),
            }),
            moved: Condvar::new(),
        });
        thread(&format!("ccm-{name}-emit"), move || emit(event_rx, &sink)).map_err(unstarted)?;
        let mut state = lock(&core.state);
        let first = state.wire.start();
        state.dispatch(first);
        drop(state);
        Ok((core, say_rx))
    }

    /// Dispatches what a step of the wire came to and wakes a waiting close and the clock; true when the wire could not
    /// open its session.
    fn step(&self, state: &mut State<W>, out: Output<W::Say>) -> bool {
        let fail_start = out.fail_start;
        state.dispatch(out);
        self.moved.notify_all();
        fail_start
    }

    /// Feeds the wire; true when it could not open its session and the transport must end.
    pub fn hear(&self, heard: &W::Heard) -> bool {
        self.hear_if(heard, |_| true).unwrap_or(false)
    }

    /// `hear`, unless `ready` refuses: it is given how many things the wire has said, and nothing is said between its
    /// answer and what the wire hears.
    pub fn hear_if(&self, heard: &W::Heard, ready: impl FnOnce(u64) -> bool) -> Option<bool> {
        let mut state = lock(&self.state);
        if state.exited {
            return Some(false);
        }
        if !ready(state.said) {
            return None;
        }
        let now = (state.clock)();
        let out = state.wire.hear(heard, now);
        Some(self.step(&mut state, out))
    }

    /// Runs the wire's `tick` whenever it is `due`, until the exit, on a thread of the transport's; true as soon as a
    /// tick could not open the session and the transport must end.
    pub fn run_clock(&self) -> bool {
        let mut state = lock(&self.state);
        while !state.exited {
            let now = (state.clock)();
            let left = state.wire.due().map(|due| Duration::from_millis(u64::try_from(due.saturating_sub(now)).unwrap_or(0)));
            state = match left {
                Some(Duration::ZERO) => {
                    let out = state.wire.tick(now);
                    if self.step(&mut state, out) {
                        return true;
                    }
                    state
                }
                Some(left) => wait(&self.moved, state, left),
                None => self.moved.wait(state).unwrap_or_else(PoisonError::into_inner),
            };
        }
        false
    }

    /// Sends the last event; nothing the transport hears after it reaches the wire.
    pub fn exit(&self, code: Option<i32>, stderr_tail: Vec<String>) {
        let mut state = lock(&self.state);
        state.exited = true;
        state.say = None;
        let exit = HostExit {
            code,
            stderr_tail,
            closed: state.closed,
            at_start: !state.wire.live(),
            during_turn: state.wire.in_turn(),
            spawn_failed: false,
        };
        state.events.send(ChatEvent::Exit { exit }).ok();
        drop(state);
        self.moved.notify_all();
    }
}

/// A driver whose threads could not start.
pub(crate) fn unstarted(err: std::io::Error) -> DriverError {
    DriverError::Spawn(format!("could not start the driver's threads: {err}"))
}

fn emit(events: mpsc::Receiver<ChatEvent>, sink: &Sink) {
    for event in events {
        let last = matches!(event, ChatEvent::Exit { .. });
        sink(event);
        if last {
            return;
        }
    }
}

/// What carries a wire's words to its peer. Its threads call `Core::hear`, and `Core::exit` once it ended.
pub trait Transport: Send + Sync + 'static {
    /// The peer's process group, while it runs and is the driver's own.
    fn pgid(&self) -> Option<i32>;
    /// Nothing more will be heard.
    fn ended(&self) -> bool;
    /// Ends the transport; idempotent.
    fn end(&self);
}

/// One session's driver: `W` spoken over `T`.
pub struct WireDriver<W: Wire, T: Transport> {
    pub(crate) provider: Provider,
    pub(crate) core: Arc<Core<W>>,
    pub(crate) transport: T,
}

impl<W: Wire, T: Transport> ChatDriver for WireDriver<W, T> {
    fn provider(&self) -> Provider {
        self.provider
    }

    fn input(&self, input: DriverInput) -> Result<(), DriverError> {
        let mut state = lock(&self.core.state);
        if state.exited || state.say.is_none() {
            return Err(DriverError::Gone);
        }
        let now = (state.clock)();
        let out = state.wire.input(input, now)?;
        self.core.step(&mut state, out);
        Ok(())
    }

    fn wake(&self) {
        let mut state = lock(&self.core.state);
        let out = state.wire.wake();
        self.core.step(&mut state, out);
    }

    /// Says the wire's `closing` words and gives the peer up to `Wire::close_flush` to answer them, then ends the
    /// transport.
    fn close(&self) {
        let mut state = lock(&self.core.state);
        state.closed = true;
        let last = state.wire.closing();
        self.core.step(&mut state, Output { events: Vec::new(), title: None, ..last });
        let deadline = Instant::now() + state.wire.close_flush();
        while !state.wire.closed_clean() && !state.exited && !self.transport.ended() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            state = wait(&self.core.moved, state, left);
        }
        state.say = None;
        drop(state);
        self.transport.end();
    }

    fn pgid(&self) -> Option<i32> {
        self.transport.pgid()
    }

    fn returned_unsettled(&self) -> Vec<PromptId> {
        lock(&self.core.state).wire.returned_unsettled()
    }
}

impl<W: Wire, T: Transport> Drop for WireDriver<W, T> {
    /// Its `Exit` reads as closed; the transport's own drop ends it.
    fn drop(&mut self) {
        lock(&self.core.state).closed = true;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use super::*;
    use crate::timing;

    /// Longer than any passing run takes.
    const NEVER: Duration = Duration::from_secs(60);

    #[derive(Debug, PartialEq)]
    enum Say {
        Hello,
        Bye,
    }

    /// Closes clean once it heard `true`, and waits `NEVER` for it.
    #[derive(Default)]
    struct Slow {
        answered: bool,
    }

    impl Wire for Slow {
        type Say = Say;
        type Heard = bool;

        fn start(&mut self) -> Output<Say> {
            Output { lines: vec![Say::Hello], ..Output::default() }
        }

        fn hear(&mut self, answered: &bool, _now_ms: i64) -> Output<Say> {
            self.answered = *answered;
            Output { fail_start: !answered, ..Output::default() }
        }

        fn input(&mut self, _input: DriverInput, _now_ms: i64) -> Result<Output<Say>, DriverError> {
            Ok(Output::default())
        }

        fn live(&self) -> bool {
            true
        }

        fn in_turn(&self) -> bool {
            false
        }

        fn closing(&mut self) -> Output<Say> {
            Output { lines: vec![Say::Bye], ..Output::default() }
        }

        fn closed_clean(&self) -> bool {
            self.answered
        }

        fn close_flush(&self) -> Duration {
            NEVER
        }
    }

    #[derive(Default)]
    struct Ends(AtomicBool);

    impl Transport for Ends {
        fn pgid(&self) -> Option<i32> {
            None
        }

        fn ended(&self) -> bool {
            self.0.load(Ordering::SeqCst)
        }

        fn end(&self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    /// A driver whose close is under way on a thread of its own, having said `Bye`.
    struct Closing {
        driver: Arc<WireDriver<Slow, Ends>>,
        said: mpsc::Receiver<Say>,
        events: mpsc::Receiver<ChatEvent>,
        closed: mpsc::Receiver<()>,
    }

    fn closing() -> Closing {
        let (tx, events) = mpsc::channel();
        let sink: Sink = Arc::new(move |event| drop(tx.send(event)));
        let (core, said) = Core::start(Slow::default(), "test", sink, Arc::new(|| 0)).unwrap();
        let driver = Arc::new(WireDriver { provider: Provider::Codex, core, transport: Ends::default() });
        let (done, closed) = mpsc::channel();
        let closer = Arc::clone(&driver);
        std::thread::spawn(move || {
            closer.close();
            done.send(()).ok();
        });
        assert_eq!((said.recv_timeout(NEVER), said.recv_timeout(NEVER)), (Ok(Say::Hello), Ok(Say::Bye)));
        Closing { driver, said, events, closed }
    }

    #[test]
    fn a_close_waits_as_long_as_the_wire_asks_and_no_longer_than_its_answer() {
        let c = closing();
        let past_the_default = timing::CLOSE_FLUSH + Duration::from_millis(100);
        assert_eq!(c.said.recv_timeout(past_the_default), Err(mpsc::RecvTimeoutError::Timeout), "still open for the answer");
        assert!(!c.driver.transport.ended());
        assert!(!c.driver.core.hear(&true));
        assert_eq!(c.closed.recv_timeout(NEVER / 2), Ok(()));
        assert!(c.driver.transport.ended());
    }

    #[test]
    fn an_exit_ends_a_waiting_close_and_is_the_last_event() {
        let c = closing();
        c.driver.core.exit(Some(3), vec!["why".into()]);
        assert_eq!(c.closed.recv_timeout(NEVER / 2), Ok(()), "nothing is left to answer");
        assert!(!c.driver.core.hear(&false), "nothing is heard after the exit");
        let events: Vec<ChatEvent> = c.events.iter().collect();
        assert!(
            matches!(&events[..], [ChatEvent::Exit { exit }] if exit.closed && exit.code == Some(3) && exit.stderr_tail == ["why"]),
            "{events:?}"
        );
    }
}
