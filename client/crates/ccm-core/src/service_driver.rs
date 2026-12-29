//! The transport of a driver whose CLI runs turns in a background service of the user's (OpenCode). Ending it leaves
//! the service running.

use std::io::{self, ErrorKind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use ccm_domain::Provider;
use serde_json::Value;

use crate::driver::{DriverError, Sink};
use crate::hosts::Clock;
use crate::http::{self, Abort, Endpoint, Method};
use crate::timing;
use crate::util::{lock, thread, wait};
use crate::wire::Wire;
use crate::wire_driver::{Core, Transport, WireDriver, unstarted};

/// One session in a background service, spoken to in calls and heard as events.
pub type ServiceDriver<W> = WireDriver<W, Link>;

/// Every session's events, `server.connected` first.
const EVENTS: &str = "/api/event";

/// One request to the service; `Heard::Reply` with its `id` answers it.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub id: u64,
    pub method: Method,
    /// With its query, percent-encoded (`http::encode`).
    pub path: String,
    pub body: Option<Value>,
}

/// What a service's wire says, answered in the order it was said.
#[derive(Clone, Debug, PartialEq)]
pub enum Say {
    Call(Call),
    /// Which of the CLI's programs hold its database open.
    Holders {
        id: u64,
    },
    /// The user sent something, so a service that was stopped on purpose may start again.
    Start,
}

/// What a service's wire hears. Whatever it said before an `Up` is answered before that `Up`, so no call it gave up
/// for lost reaches the service later.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    /// The event stream is open, on this run of the service.
    Up {
        instance: String,
        version: String,
    },
    /// The stream ended. `stopped`: someone stopped the service, which stays so until `Say::Start` or another program
    /// starts it.
    Down {
        stopped: bool,
    },
    Event(Value),
    /// `status` 0: no answer came, and `body` says why.
    Reply {
        id: u64,
        status: u16,
        body: Value,
    },
    Holders {
        id: u64,
        programs: Vec<Holder>,
    },
}

/// A program that has the CLI's database open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holder {
    pub pid: i32,
    pub started_ms: i64,
    pub name: String,
}

/// Why there is no service to talk to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoService {
    NotRunning,
    /// It must not be started or cannot be used; the text is what the user reads.
    Refused(String),
}

impl std::fmt::Display for NoService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NoService::NotRunning => f.write_str("the background service is not running"),
            NoService::Refused(why) => f.write_str(why),
        }
    }
}

/// A service that answers.
pub struct Reached {
    pub at: Endpoint,
    /// Names this run of the service: another one lost what the last held in memory.
    pub instance: String,
    pub version: String,
}

/// How a CLI's service is found and started.
pub trait Reach: Send + Sync + 'static {
    /// Blocks until the service answers or, unless `start` allows to start it, is found gone: one on its way up or down is
    /// waited for. An abort ends the wait.
    fn reach(&self, start: bool, abort: &Abort) -> Result<Reached, NoService>;
    /// Whether its state file is there: a crash leaves it, a stop removes it.
    fn left_behind(&self) -> bool;
    fn holders(&self) -> Vec<Holder>;
}

/// The connection to the service; dropping it ends it.
pub struct Link(Arc<Line>);

/// What the transport's threads share.
#[derive(Default)]
struct Line {
    abort: Abort,
    state: Mutex<State>,
    /// Notified when `state` changes and at the end.
    changed: Condvar,
    ended: AtomicBool,
}

#[derive(Default)]
struct State {
    /// Where calls go, while the event stream is open.
    at: Option<Endpoint>,
    /// `Say::Start` was said since the stream ended, and not acted on.
    start: bool,
    /// How much of what the wire said was seen to.
    answered: u64,
}

impl Transport for Link {
    fn pgid(&self) -> Option<i32> {
        None
    }

    fn ended(&self) -> bool {
        self.0.ended.load(Ordering::SeqCst)
    }

    fn end(&self) {
        self.0.end();
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.0.end();
    }
}

impl<W: Wire<Say = Say, Heard = Heard>> WireDriver<W, Link> {
    /// Reaches the service, starting it if need be, and runs `wire` over it; `name` names the driver's threads. The
    /// first `Up` or the `Exit` says what came of it.
    pub fn open(provider: Provider, name: &str, reach: impl Reach, wire: W, sink: Sink, clock: Clock) -> Result<Self, DriverError> {
        let (core, says) = Core::start(wire, name, sink, clock)?;
        let (line, reach) = (Arc::new(Line::default()), Arc::new(reach));
        // Dropped on an error, which ends the threads that did start.
        let transport = Link(Arc::clone(&line));
        let link = {
            let (core, line, reach) = (Arc::clone(&core), Arc::clone(&line), Arc::clone(&reach));
            move || {
                let why = keep(&*reach, &core, &line);
                line.end();
                line.ended.store(true, Ordering::SeqCst);
                core.exit(None, why.into_iter().collect());
            }
        };
        let clock = {
            let (core, line) = (Arc::clone(&core), Arc::clone(&line));
            move || {
                if core.run_clock() {
                    line.end();
                }
            }
        };
        let call = {
            let core = Arc::clone(&core);
            move || answer(says, &*reach, &core, &line)
        };
        thread(&format!("ccm-{name}-link"), link)
            .and_then(|()| thread(&format!("ccm-{name}-call"), call))
            .and_then(|()| thread(&format!("ccm-{name}-clock"), clock))
            .map_err(unstarted)?;
        Ok(WireDriver { provider, core, transport })
    }
}

impl Line {
    fn end(&self) {
        self.abort.abort();
        // Under the lock, so that no `wait` is between its look at the abort and its sleep.
        self.update(|state| state.at = None);
    }

    /// Blocks until `done`, the end or `limit`; whether `done`.
    fn wait(&self, limit: Duration, mut done: impl FnMut(&mut State) -> bool) -> bool {
        let deadline = Instant::now() + limit;
        let mut state = lock(&self.state);
        loop {
            if done(&mut state) {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || self.abort.aborted() {
                return false;
            }
            state = wait(&self.changed, state, left);
        }
    }

    fn update(&self, change: impl FnOnce(&mut State)) {
        change(&mut lock(&self.state));
        self.changed.notify_all();
    }

    fn tell<W: Wire<Heard = Heard>>(&self, core: &Core<W>, heard: &Heard) {
        if core.hear(heard) {
            self.end();
        }
    }

    /// Tells of the stream open at `at` once all the wire said is answered, and sends what it says from then on there.
    fn tell_up<W: Wire<Heard = Heard>>(&self, core: &Core<W>, at: &Endpoint, up: &Heard) {
        while !self.abort.aborted() {
            let mut said = 0;
            let told = core.hear_if(up, |so_far| {
                said = so_far;
                let mut state = lock(&self.state);
                let answered = state.answered >= said;
                if answered {
                    state.at = Some(at.clone());
                }
                answered
            });
            match told {
                Some(true) => return self.end(),
                Some(false) => return,
                None => self.wait(timing::SERVICE_CALL, |state| state.answered >= said),
            };
        }
    }
}

/// The `link` thread: keeps an event stream open until the transport ends or no service can be had, and then why.
fn keep<W: Wire<Heard = Heard>>(reach: &impl Reach, core: &Core<W>, line: &Line) -> Option<String> {
    let mut found = reach.reach(true, &line.abort);
    // Whether the wire heard so, which a service that comes and goes before its stream opens does not change.
    let mut stopped = false;
    while !line.abort.aborted() {
        let at = match found {
            Ok(at) => at,
            Err(why) => return Some(why.to_string()),
        };
        match listen(at, core, line) {
            Ok(false) => {}
            Ok(true) => stopped = false,
            Err(why) => return Some(why.to_string()),
        }
        found = again(reach, core, line, &mut stopped);
    }
    None
}

/// Streams the events of the service at `found` until the stream ends; whether it opened. An error is an answer that
/// asking again would not change.
fn listen<W: Wire<Heard = Heard>>(found: Reached, core: &Core<W>, line: &Line) -> io::Result<bool> {
    let Reached { at, instance, version } = found;
    let mut up = Some(Heard::Up { instance, version });
    let ended = http::events(&at, EVENTS, timing::SERVICE_SILENCE, &line.abort, |record| match up.take() {
        Some(up) => line.tell_up(core, &at, &up),
        // The host's own end may have kept the `Up` from the wire, which hears no event without one.
        None if line.abort.aborted() => {}
        None => match serde_json::from_str(record) {
            Ok(event) => line.tell(core, &Heard::Event(event)),
            Err(err) => eprintln!("ccm-core: skipped a service event that is not JSON: {err}"),
        },
    });
    match (up, ended) {
        (Some(_), Err(err)) if err.kind() == ErrorKind::InvalidData => Err(err),
        (Some(_), _) => Ok(false),
        // The host's own end is no news of the service.
        (None, _) if line.abort.aborted() => Ok(true),
        (None, _) => {
            line.update(|state| {
                state.at = None;
                state.start = false;
            });
            line.tell(core, &Heard::Down { stopped: false });
            Ok(true)
        }
    }
}

/// The service after its stream ended. One that crashed left its state file and is started again; one that was
/// stopped is waited for, since starting it unasked would undo the user's stop.
fn again<W: Wire<Heard = Heard>>(reach: &impl Reach, core: &Core<W>, line: &Line, stopped: &mut bool) -> Result<Reached, NoService> {
    // The file tells only once the service is gone: one that is stopped ends its streams first and removes the file last.
    if let found @ (Ok(_) | Err(NoService::Refused(_))) = reach.reach(false, &line.abort) {
        line.wait(timing::SERVICE_LOOK, |_| false);
        return found;
    }
    line.wait(timing::SERVICE_SETTLE, |_| false);
    if line.abort.aborted() {
        return Err(NoService::NotRunning);
    }
    if reach.left_behind() {
        return reach.reach(true, &line.abort);
    }
    if !std::mem::replace(stopped, true) {
        line.tell(core, &Heard::Down { stopped: true });
    }
    loop {
        if line.wait(timing::SERVICE_LOOK, |state| std::mem::take(&mut state.start)) {
            return reach.reach(true, &line.abort);
        }
        if line.abort.aborted() {
            return Err(NoService::NotRunning);
        }
        if reach.left_behind() {
            match reach.reach(false, &line.abort) {
                Err(NoService::NotRunning) => {}
                found => return found,
            }
        }
    }
}

/// The `call` thread: one thing at a time, since the wire counts on their order ("delete, then interrupt, then look").
fn answer<W: Wire<Say = Say, Heard = Heard>>(says: mpsc::Receiver<Say>, reach: &impl Reach, core: &Core<W>, line: &Line) {
    for said in says {
        match said {
            Say::Call(call) => line.tell(core, &reply(call, line)),
            Say::Holders { id } => line.tell(core, &Heard::Holders { id, programs: reach.holders() }),
            Say::Start => line.update(|state| state.start = true),
        }
        line.update(|state| state.answered += 1);
    }
}

fn reply(call: Call, line: &Line) -> Heard {
    let Call { id, method, path, body } = call;
    let at = lock(&line.state).at.clone();
    let answered = at.ok_or_else(|| io::Error::new(ErrorKind::NotConnected, "the service is not connected")).and_then(|at| {
        let body = body.map(|body| body.to_string());
        http::call(&at, method, &path, body.as_deref().map(str::as_bytes), timing::SERVICE_CALL, &line.abort)
    });
    match answered {
        Ok((status, body)) if body.is_empty() => Heard::Reply { id, status, body: Value::Null },
        Ok((status, body)) => {
            let body = serde_json::from_slice(&body).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&body).into_owned()));
            Heard::Reply { id, status, body }
        }
        Err(err) => Heard::Reply { id, status: 0, body: Value::String(err.to_string()) },
    }
}
