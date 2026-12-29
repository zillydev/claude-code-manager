//! OpenCode's background service for tests that run no `opencode`: it plays a recording of what ccm's own driver asked and
//! fails on any request that differs. The same server in front of the real service makes the recording.

mod contract;
mod play;
mod tape;
mod times;

use std::io::{self, BufRead, Read};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Value};
use uuid::Uuid;

use super::http::{self, Asked, Events, Server};
use super::{home, next_state_file, state_file, Store, VERSION};
use crate::store::opencode::Home;
use play::{Playing, Trace};
use tape::Tape;

/// How long a verdict waits for a recording to be played to its end, which only a test that fails reaches.
const VERDICT: Duration = Duration::from_secs(20);

/// What a hold on the end of the streams waits for, which is in no event.
const END: &str = "\0the streams end";

/// A process id that none has.
const NOBODY: u32 = i32::MAX.unsigned_abs();

pub struct FakeService {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
    _server: Server,
}

/// What the server's threads and the test share.
struct Shared {
    root: PathBuf,
    home: Home,
    url: String,
    password: String,
    role: Role,
    state: Mutex<State>,
    /// Notified when `state` changes.
    changed: Condvar,
}

enum Role {
    Play(Trace),
    Tee { real: SocketAddr, authorization: String, out: PathBuf },
}

/// Which process the service says it is. In front of a real one that is the real one, as ccm takes every other that has the
/// database open for another program.
#[derive(Default)]
struct Named {
    version: String,
    pid: u32,
}

#[derive(Default)]
struct State {
    named: Named,
    /// The service's own count of its starts, by which a client knows a new one.
    run: u64,
    /// It crashed or was stopped, and answers nobody until it is started again.
    down: bool,
    /// The test stopped it, or the recording ends so.
    stopped: bool,
    closing: bool,
    /// Why the recording is not what happened: the first reason.
    broken: Option<String>,
    streams: Vec<Events>,
    /// Streams opened that no `up` was played for.
    opened: usize,
    holds: Vec<Held>,
    /// The folder whose lists are read beside the recording.
    browsed: Option<String>,
    play: Playing,
    /// In front of a real service only.
    tape: Option<Tape>,
    /// The real service's event stream, once open and not yet read, and what ends it.
    real: Option<Box<dyn BufRead + Send>>,
    real_socket: Option<TcpStream>,
}

struct Held {
    key: Uuid,
    before: String,
    reached: bool,
}

/// Keeps one event, and the rows stored with it, from ccm until dropped.
pub struct Hold {
    shared: Arc<Shared>,
    key: Uuid,
}

impl FakeService {
    /// Plays `trace` as the service of the home in `home`, whose database gets the recorded rows: at once those that were
    /// there when the recording began. A session among them works in `work` there; a new one wherever ccm says.
    pub fn play(trace: &Path, home: &Path) -> io::Result<FakeService> {
        let (trace, store) = (Trace::read(trace)?, Store::at(home));
        let mut state = State { named: Named { version: VERSION.to_owned(), pid: std::process::id() }, ..State::default() };
        state.play.begin(&trace, &store, home).map_err(io::Error::other)?;
        FakeService::start(home, Role::Play(trace), state, move |shared| {
            if let Role::Play(trace) = &shared.role {
                play::play(shared, trace, &store);
            }
            // A service that is up holds its database open.
            shared.wait(|_| None::<()>);
            drop(store);
        })
    }

    /// Stands in front of the service at `real` for ccm on the home in `home`, which shares that one's data folder and not
    /// its state folder: a service ends itself once another's file is in the place of its own. The verdict writes `out`.
    pub fn tee(real: SocketAddr, authorization: &str, home: &Path, out: &Path) -> io::Result<FakeService> {
        let mut state = State { named: Named::of(real, authorization)?, tape: Some(Tape::default()), ..State::default() };
        state.look(&super::home(home).db);
        state.broken.take().map_or(Ok(()), |why| Err(io::Error::other(why)))?;
        state.listen(real, authorization)?;
        let role = Role::Tee { real, authorization: authorization.to_owned(), out: out.to_path_buf() };
        FakeService::start(home, role, state, Shared::follow)
    }

    fn start(root: &Path, role: Role, state: State, work: impl FnOnce(&Shared) + Send + 'static) -> io::Result<FakeService> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let shared = Arc::new(Shared {
            root: root.to_path_buf(),
            home: home(root),
            url: format!("http://{}", listener.local_addr()?),
            password: Uuid::new_v4().simple().to_string(),
            role,
            state: Mutex::new(state),
            changed: Condvar::new(),
        });
        let serving = Arc::clone(&shared);
        let server = Server::start(listener, move |asked| serving.serve(asked))?;
        shared.register(1);
        let working = Arc::clone(&shared);
        let worker = Some(thread::spawn(move || work(&working)));
        Ok(FakeService { shared, worker, _server: server })
    }

    /// `folder`, where no session of the recording works, has what the recording lists, whenever it is asked for: a window
    /// reads it for the sessions that are still to be made.
    pub fn browsed(&self, folder: &Path) {
        self.shared.update(|state| state.browsed = Some(folder.display().to_string()));
    }

    /// Lets the next event that holds the text `before` wait until the `Hold` drops, however long that takes.
    #[track_caller]
    pub fn hold(&self, before: &str) -> Hold {
        let mut state = self.shared.state();
        if let Role::Play(trace) = &self.shared.role {
            assert!(trace.tells(state.play.at, before, &state.play.binds), "no event still to come holds {before:?}");
        }
        self.held(&mut state, before)
    }

    /// Lets the drop, the crash or the stop that the recording has next wait until the `Hold` drops.
    #[track_caller]
    pub fn hold_end(&self) -> Hold {
        let mut state = self.shared.state();
        if let Role::Play(trace) = &self.shared.role {
            assert!(trace.ends(state.play.at), "no stream still to come ends");
        }
        self.held(&mut state, END)
    }

    fn held(&self, state: &mut State, before: &str) -> Hold {
        let key = Uuid::new_v4();
        state.holds.push(Held { key, before: before.to_owned(), reached: false });
        Hold { shared: Arc::clone(&self.shared), key }
    }

    /// Ends every event stream of a tee. What the service says until a client is back, nobody hears.
    #[track_caller]
    pub fn drop_streams(&self) {
        self.shared.real();
        self.shared.update(State::end_streams);
    }

    /// The real service behind a tee was started anew and is up at its old address: the state file names another run, and
    /// every stream ends.
    #[track_caller]
    pub fn restart(&self) {
        let (real, authorization) = self.shared.real();
        let named = Named::of(real, authorization).expect("the real service is up again");
        let run = self.shared.update(|state| {
            state.named = named;
            state.run + 1
        });
        self.shared.register(run);
        self.shared.update(|state| {
            state.listen(real, authorization).expect("the real service is up again");
            // Those of one that was stopped ended then.
            if !std::mem::take(&mut state.down) {
                state.end_streams();
            }
        });
    }

    /// Someone stopped the service: its state file goes, its streams end, and it answers nobody. A tee's goes on with
    /// `restart`.
    pub fn stop(&self) {
        self.shared.stop();
    }

    /// Whether every recorded request came, in order, and nothing else; for a tee, whether the recording was written.
    /// Waits for what is still on its way.
    pub fn verdict(self) -> Result<(), String> {
        self.verdict_within(VERDICT)
    }

    fn verdict_within(self, limit: Duration) -> Result<(), String> {
        let Role::Play(trace) = &self.shared.role else { return self.shared.write() };
        let end = Instant::now() + limit;
        let mut state = self.shared.state();
        loop {
            if let Some(why) = &state.broken {
                return Err(why.clone());
            }
            if state.stopped {
                return Ok(());
            }
            if state.play.done {
                return state.unrecorded_streams().map_or(Ok(()), Err);
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(format!("the recording was not played to its end: {}", trace.waits_for(state.play.at)));
            }
            state = self.shared.changed.wait_timeout(state, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}

impl Drop for FakeService {
    fn drop(&mut self) {
        self.shared.update(|state| {
            state.closing = true;
            state.streams.clear();
            state.real_socket.take().map(|socket| socket.shutdown(Shutdown::Both));
        });
        if let Some(worker) = self.worker.take() {
            worker.join().ok();
        }
    }
}

impl Hold {
    /// Waits until the service is at the event: ccm was told all that came before it.
    pub fn reached(&self) {
        let reached = self.shared.wait(|state| state.holds.iter().any(|held| held.key == self.key && held.reached).then_some(()));
        assert!(reached.is_some(), "the service ended before the event that is held: {:?}", self.shared.state().broken);
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.shared.update(|state| state.holds.retain(|held| held.key != self.key));
    }
}

impl Named {
    /// As the service at `real` says.
    fn of(real: SocketAddr, authorization: &str) -> io::Result<Named> {
        let info: Value = serde_json::from_reader(http::ask(real, authorization, "GET", "/api/info", b"")?.body)?;
        let named = info["version"].as_str().zip(info["pid"].as_u64().and_then(|pid| pid.try_into().ok()));
        let (version, pid) = named.ok_or_else(|| io::Error::other(format!("the real service says no version or no pid: {info}")))?;
        Ok(Named { version: version.to_owned(), pid })
    }

    fn info(&self) -> Value {
        json!({ "version": self.version, "pid": self.pid })
    }
}

impl State {
    fn end_streams(&mut self) {
        self.streams.clear();
        self.note("eof", json!({}));
    }

    fn note(&mut self, dir: &str, fields: Value) {
        if let Some(tape) = &mut self.tape {
            tape.note(dir, fields);
        }
    }

    /// Notes what the database at `db` stored since the last look.
    fn look(&mut self, db: &Path) {
        if let Some(Err(why)) = self.tape.as_mut().map(|tape| tape.look(db)) {
            self.broken.get_or_insert(why);
        }
    }

    fn send(&mut self, event: &str) {
        self.streams.retain(|stream| stream.send(event).is_ok());
    }

    /// Whether a client opened streams that the recording has no `up` for, once every one it has so far was played.
    fn unrecorded_streams(&self) -> Option<String> {
        (self.opened > 0).then(|| format!("{} event stream{} more than was recorded", self.opened, if self.opened == 1 { "" } else { "s" }))
    }

    fn over(&self) -> bool {
        self.closing || self.stopped || self.broken.is_some()
    }

    /// Opens the real service's event stream.
    fn listen(&mut self, real: SocketAddr, authorization: &str) -> io::Result<()> {
        let events = http::ask(real, authorization, "GET", "/api/event", b"")?;
        if events.status != 200 {
            return Err(io::Error::other(format!("the real service answered GET /api/event with {}", events.status)));
        }
        (self.real, self.real_socket) = (Some(events.body), Some(events.socket));
        Ok(())
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The service behind a tee. ccm reads a session anew after a drop or a restart, which a recording without one has not.
    #[track_caller]
    fn real(&self) -> (SocketAddr, &str) {
        match &self.role {
            Role::Tee { real, authorization, .. } => (*real, authorization),
            Role::Play(_) => panic!("a recording is played with the drops and restarts it has; record one that has this through a tee"),
        }
    }

    fn update<T>(&self, change: impl FnOnce(&mut State) -> T) -> T {
        let out = change(&mut self.state());
        self.changed.notify_all();
        out
    }

    /// Blocks until `ready` has something; `None` once the service is over.
    fn wait<T>(&self, mut ready: impl FnMut(&mut State) -> Option<T>) -> Option<T> {
        let mut state = self.state();
        while !state.over() {
            if let Some(out) = ready(&mut state) {
                return Some(out);
            }
            state = self.changed.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
        None
    }

    /// Waits while a hold keeps the event that `holds` a text; `None` once the service is over.
    fn pass(&self, holds: impl Fn(&str, &State) -> bool) -> Option<()> {
        self.wait(|state| {
            let at = state.holds.iter().position(|held| holds(&held.before, state));
            let Some(at) = at else { return Some(()) };
            if !std::mem::replace(&mut state.holds[at].reached, true) {
                self.changed.notify_all();
            }
            None
        })
    }

    fn broke(&self, why: &str) {
        let open = self.update(|state| {
            if state.broken.is_none() {
                // Read where a test gave up waiting for what will not come now.
                eprintln!("fake OpenCode service: {why}");
                state.broken = Some(why.to_owned());
            }
            state.play.leave()
        });
        open.for_each(|asked| play::refuse(asked, why));
    }

    /// Names this server in the state file as the service's start number `run`, in one step, as a client may be reading.
    fn register(&self, run: u64) {
        self.update(|state| {
            let Named { version, pid } = &state.named;
            self.write_state(&state_file(&self.home), run, version, *pid);
            state.run = run;
        });
    }

    fn write_state(&self, file: &Path, run: u64, version: &str, pid: u32) {
        super::register(file, &format!("run-{run}"), &self.url, &self.password, version, pid);
    }

    fn stop(&self) {
        std::fs::remove_file(state_file(&self.home)).ok();
        self.update(|state| {
            state.streams.clear();
            (state.down, state.stopped) = (true, matches!(self.role, Role::Play(_)));
            state.note("eof", json!({ "stopped": true }));
        });
    }

    /// The playing service crashes or is `stopped`, and run `next` is there to be started.
    fn go_down(&self, next: u64, stopped: bool) {
        self.update(|state| {
            let Named { version, pid } = &state.named;
            self.write_state(&next_state_file(&self.home), next, version, *pid);
            if stopped {
                std::fs::remove_file(state_file(&self.home)).ok();
            } else {
                self.write_state(&state_file(&self.home), state.run, version, NOBODY);
            }
            (state.run, state.down) = (next, true);
        });
    }

    fn is_up(&self) -> bool {
        let mut state = self.state();
        if matches!(self.role, Role::Play(_)) && !next_state_file(&self.home).exists() {
            state.down = false;
        }
        !state.down && !state.stopped
    }

    fn serve(&self, asked: Asked) {
        if !self.is_up() {
            return;
        }
        let password = STANDARD.encode(format!("opencode:{}", self.password));
        if asked.authorization.as_deref() != Some(&format!("Basic {password}")) {
            let why = format!("{} {} came without the service's password", asked.method, asked.path);
            self.broke(&why);
            return play::refuse(asked, &why);
        }
        // The real one answers 415, and to a tee it would never come: that sends every body on as JSON.
        let kind = asked.content_type.as_deref().unwrap_or_default().split(';').next().unwrap_or_default();
        if !asked.body.is_empty() && kind != "application/json" {
            let why = format!("{} {} sent its body as {kind:?}", asked.method, asked.path);
            self.broke(&why);
            return play::refuse(asked, &why);
        }
        match (asked.method.as_str(), asked.path.as_str(), &self.role) {
            ("GET", "/api/event", _) => self.open(asked),
            // Asked for as often as the finding of a service needs.
            ("GET", "/api/info", _) => {
                let info = self.state().named.info();
                asked.answer_json(200, &info);
            }
            (_, _, Role::Play(trace)) => play::asked(self, trace, asked),
            (_, _, Role::Tee { real, authorization, .. }) => self.forward(asked, *real, authorization),
        }
    }

    fn open(&self, asked: Asked) {
        let Ok(stream) = asked.stream() else { return };
        let hello = json!({ "id": "evt_0", "type": "server.connected", "data": { "stream": Uuid::new_v4() } });
        self.update(|state| {
            if stream.send(&hello.to_string()).is_ok() {
                state.streams.push(stream);
                state.opened += 1;
                state.play.answered = Some(Instant::now());
                let run = state.run;
                state.note("up", json!({ "run": run }));
            }
        });
    }

    fn forward(&self, asked: Asked, real: SocketAddr, authorization: &str) {
        let n = self.update(|state| state.tape.as_mut().map(|tape| tape.asked(&asked))).unwrap_or_default();
        let whole = http::ask(real, authorization, &asked.method, &asked.path, &asked.body).and_then(|mut answer| {
            let mut body = Vec::new();
            answer.body.read_to_end(&mut body).map(|_| (answer.status, body))
        });
        // One the real service did not answer is not answered here either, and stays so in the recording.
        let Ok((status, body)) = whole else { return };
        self.update(|state| {
            // So that no answer is ahead of the rows when it is played, as none of the real one's is.
            state.look(&self.home.db);
            if let Some(tape) = &mut state.tape {
                tape.answered(n, &asked, status, &body);
            }
        });
        asked.answer(status, &body);
    }

    /// Passes the real service's events on, and those of its next run once its first is over.
    fn follow(&self) {
        while let Some(events) = self.wait(|state| state.real.take()) {
            for record in http::records(events) {
                match record.strip_prefix("data:").map(str::trim) {
                    Some(event) => {
                        self.pass(|text, _| event.contains(text));
                        self.heard(event);
                    }
                    // A comment, by which a client knows that the service lives.
                    None => self.state().streams.retain(|stream| stream.write(&format!("{record}\n\n")).is_ok()),
                }
            }
        }
    }

    fn heard(&self, event: &str) {
        let Ok(said) = serde_json::from_str::<Value>(event) else { return self.broke(&format!("the real service said {event:?}")) };
        if said["type"] == "server.connected" {
            return;
        }
        self.update(|state| {
            // What it says while nobody listens is lost on ccm; what it stored then goes with what comes next.
            if state.streams.is_empty() {
                return;
            }
            if said["durable"].is_object() {
                state.look(&self.home.db);
            }
            state.note("event", json!({ "event": said }));
            state.send(event);
        });
    }

    fn write(&self) -> Result<(), String> {
        let Role::Tee { out, .. } = &self.role else { return Ok(()) };
        let mut state = self.state();
        state.look(&self.home.db);
        match (&state.broken, &state.tape) {
            (Some(why), _) => Err(why.clone()),
            (None, tape) => tape.iter().try_for_each(|tape| tape.write(&self.root, out)),
        }
    }
}

#[cfg(test)]
mod tests;
