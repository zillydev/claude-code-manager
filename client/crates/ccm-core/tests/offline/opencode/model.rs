//! `opencode serve --service` 2.6.7 as a pure state machine: calls in, answers and events out, one step at a time.
//! `truth` keeps what really happened, for the properties to compare ccm's account with.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use ccm_core::service_driver::{Call, Holder};
use serde_json::{Value, json};

mod answers;
mod steps;

pub use answers::{AGENTS, MODELS};
pub use steps::Step;

/// The folder every session runs in.
pub const FOLDER: &str = "/w";

/// How the service's process stands; a crash leaves its state file, a stop removes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    On,
    Crashed,
    Stopped,
}

/// Who an item of a turn came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum From {
    /// A prompt of ccm's, by its `PromptId`; empty for one that carries none.
    Ours(String),
    Foreign,
    /// The result of the background job of this id.
    Job(String),
}

/// One `execution.started … succeeded|failed|interrupted`, across the restarts it was resumed over.
#[derive(Clone, Debug)]
pub struct Turn {
    pub session: String,
    pub items: Vec<From>,
    /// Model calls since its newest `execution.started`.
    pub steps: u32,
    pub outcome: Option<&'static str>,
    /// `id` of its newest `execution.started`.
    pub started: String,
    /// `id` of its last event.
    pub ended: String,
}

pub struct Session {
    pub parent: Option<String>,
    pub inbox: Vec<Value>,
    /// Oldest first, as `GET …/message` gives them.
    pub rows: Vec<Value>,
    pub busy: i64,
    pub idle: i64,
    /// An inbox item waits for a turn to start for it.
    bell: bool,
    /// Its turn has not ended, whether or not anybody runs it now.
    claimed: bool,
    pub running: Option<Running>,
    /// Its turn in `Service::truth`.
    turn: usize,
    pub permissions: Vec<Value>,
    pub model: Option<Value>,
    pub agent: Option<String>,
    /// The run of the service its environment was given to.
    pub environment: Option<u32>,
    title: String,
}

/// A turn some process works on.
#[derive(Default)]
pub struct Running {
    pub interrupted: bool,
    /// A model call is due: something was delivered, or a tool ended.
    due: bool,
    /// The row of the reply being written.
    message: Option<usize>,
    /// The item that waited first as it began.
    head: Option<Value>,
}

/// A request or a form somebody must answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub id: String,
    pub session: String,
    pub body: Value,
    pub form: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub id: String,
    pub session: String,
    pub info: Value,
}

/// A subagent's session or a job, and the turn that started it, by its place in `Service::truth`; none for a command of
/// ccm's.
pub type Starter = (String, Option<usize>);

/// A call the service saw to.
#[derive(Clone, Debug)]
pub struct Done {
    pub path: String,
    pub body: Value,
}

pub struct Service {
    pub now: i64,
    last: i64,
    pub run: u32,
    pub power: Power,
    pub sessions: BTreeMap<String, Session>,
    /// What an open event stream still has to say.
    pub stream: Option<VecDeque<Value>>,
    pub cards: Vec<Card>,
    pub jobs: Vec<Job>,
    pub truth: Vec<Turn>,
    pub starters: Vec<Starter>,
    /// The same of every background job.
    pub job_turns: Vec<Starter>,
    pub done: Vec<Done>,
    /// Another program's server that runs a turn of this session.
    pub private: Option<(String, Holder)>,
    /// How many turns there had been when that one began.
    pub before_private: usize,
    /// How many pieces the model said.
    pieces: usize,
    /// Items ccm put in an inbox by the calls that cannot sign them.
    unsigned: BTreeSet<String>,
    /// Whether the call seen to is ccm's.
    by_ccm: bool,
    /// Sessions whose turn this run has still to resume.
    resuming: Vec<String>,
    /// How often its plugins are listed as none before they load, and with them its models and the user's own rules.
    pub loading: u32,
    /// The next turn fails before it takes anything, as every one does whose agent is gone.
    pub doomed: bool,
    /// Somebody stopped something, or another program ran a turn: what waits may do so for that.
    pub disturbed: bool,
}

pub fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_owned()
}

impl Service {
    pub fn new() -> Service {
        Service {
            now: 1_798_400_000_000,
            last: 0,
            run: 1,
            power: Power::On,
            sessions: BTreeMap::new(),
            stream: None,
            cards: Vec::new(),
            jobs: Vec::new(),
            truth: Vec::new(),
            starters: Vec::new(),
            job_turns: Vec::new(),
            done: Vec::new(),
            private: None,
            before_private: 0,
            pieces: 0,
            unsigned: BTreeSet::new(),
            by_ccm: false,
            resuming: Vec::new(),
            loading: 0,
            doomed: false,
            disturbed: false,
        }
    }

    /// An id that sorts after every earlier one, as OpenCode's do.
    pub fn id(&mut self) -> String {
        self.last = (self.last + 1).max(self.now * 4096 + 1);
        format!("{:012x}ModelModel0000", self.last & 0xffff_ffff_ffff)
    }

    pub fn session(&mut self, id: &str) -> &mut Session {
        self.sessions.get_mut(id).unwrap_or_else(|| panic!("no session {id}"))
    }

    /// The one ccm hosts.
    pub fn root(&self) -> Option<String> {
        self.sessions.iter().find(|(_, s)| s.parent.is_none()).map(|(id, _)| id.clone())
    }

    pub fn add_session(&mut self, id: &str, parent: Option<&str>) {
        let permissions = parent.map(|p| self.session(p).permissions.clone()).unwrap_or_default();
        let session = Session {
            parent: parent.map(str::to_owned),
            inbox: Vec::new(),
            rows: Vec::new(),
            busy: 0,
            idle: 0,
            bell: false,
            claimed: false,
            running: None,
            turn: 0,
            permissions,
            model: None,
            agent: None,
            environment: None,
            title: String::new(),
        };
        self.sessions.insert(id.to_owned(), session);
        let mut data = json!({"sessionID": id, "location": {"directory": FOLDER}});
        if let Some(parent) = parent {
            data["parentID"] = json!(parent);
        }
        self.publish("session.created", data);
    }

    /// Sends an event to whoever listens; its id without `evt_`.
    fn publish(&mut self, kind: &str, data: Value) -> String {
        let id = self.id();
        let event = json!({"id": format!("evt_{id}"), "created": self.now, "type": kind, "location": {"directory": FOLDER}, "data": data});
        if let Some(stream) = &mut self.stream {
            stream.push_back(event);
        }
        id
    }

    /// `<list>.updated` of a folder.
    pub fn changed(&mut self, kind: &str, folder: &str) {
        let event =
            json!({"id": format!("evt_{}", self.id()), "created": self.now, "type": kind, "location": {"directory": folder}, "data": {}});
        self.stream.iter_mut().for_each(|s| s.push_back(event.clone()));
    }

    fn own(&mut self, session: &str, kind: &str, mut data: Value) -> String {
        data["sessionID"] = json!(session);
        self.publish(&format!("session.{kind}"), data)
    }

    /// Puts an item in the inbox and rings for a turn.
    pub fn enqueue(&mut self, session: &str, id: &str, kind: &str, payload: Value) {
        let item =
            json!({"id": id, "sessionID": session, "time": {"created": self.now}, "type": kind, "payload": payload, "delivery": "steer"});
        let data = json!({"inboxID": id, "item": {"type": kind, "payload": payload, "delivery": "steer"}});
        let s = self.session(session);
        s.inbox.push(item);
        s.bell = true;
        self.own(session, "inbox.enqueued", data);
    }

    pub fn foreign_prompt(&mut self, session: &str) {
        let id = format!("msg_{}", self.id());
        self.enqueue(session, &id, "user", json!({"text": "from a terminal"}));
    }

    /// Whether a turn of `session` is stopped for good or none ran.
    pub fn is_idle(&self, session: &str) -> bool {
        self.sessions.get(session).is_none_or(|s| s.running.is_none() && !s.claimed)
    }

    pub fn interrupt(&mut self, session: &str) -> bool {
        self.disturbed = true;
        let s = self.session(session);
        s.bell = false;
        match &mut s.running {
            Some(running) if !running.interrupted => {
                running.interrupted = true;
                true
            }
            _ => false,
        }
    }

    pub fn withdraw(&mut self, session: &str, item: &str) {
        let s = self.session(session);
        let before = s.inbox.len();
        s.inbox.retain(|i| i["id"] != item);
        if s.inbox.len() < before {
            s.bell &= !s.inbox.is_empty();
            self.own(session, "inbox.cancelled", json!({"inboxID": item}));
        }
    }

    /// Answers `card` for anybody: a permission or a form that is open.
    pub fn settle_card(&mut self, id: &str, decision: &str, message: bool) -> bool {
        let Some(at) = self.cards.iter().position(|c| c.id == id) else { return false };
        let card = self.cards.remove(at);
        let ends = decision == "reject" && !message;
        if card.form {
            let kind = if decision == "reject" { "form.cancelled" } else { "form.replied" };
            self.publish(kind, json!({"id": id, "sessionID": card.session}));
        } else {
            self.publish("permission.replied", json!({"sessionID": card.session, "requestID": id, "reply": decision}));
        }
        if ends && self.sessions.contains_key(&card.session) {
            self.interrupt(&card.session);
        }
        true
    }

    /// The process is gone, with all it held in memory; `stop` also removes the state file.
    pub fn die(&mut self, stop: bool) {
        self.power = if stop { Power::Stopped } else { Power::Crashed };
        self.stream = None;
        self.cards.clear();
        self.resuming.clear();
        for s in self.sessions.values_mut() {
            if s.running.take().is_some() && !stop {
                // The part still streaming was never stored.
                s.lose_live_text();
            }
            s.environment = None;
        }
        let killed: Vec<Job> = self.jobs.extract_if(.., |j| j.info["kind"] == "shell").collect();
        for job in killed {
            let id = format!("msg_{}", self.id());
            let payload = json!({"text": "killed", "metadata": {"source": "shell", "shellID": job.id}});
            let item = json!({"id": id, "sessionID": job.session, "time": {"created": self.now}, "type": "synthetic", "payload": payload, "delivery": "steer"});
            self.session(&job.session).inbox.push(item);
        }
    }

    /// A new run, which resumes every turn that never ended.
    pub fn start(&mut self) {
        if self.power == Power::On {
            return;
        }
        self.power = Power::On;
        // The quickest start measured took 130 ms.
        self.now += 130;
        self.run += 1;
        let private = self.private.as_ref().map(|(id, _)| id.clone());
        self.truth.iter_mut().filter(|t| t.outcome.is_none()).for_each(|t| t.steps = 0);
        self.resuming =
            self.sessions.iter().filter(|(id, s)| s.claimed && private.as_ref() != Some(id)).map(|(id, _)| id.clone()).collect();
    }

    /// Another program starts a turn of the session in a server of its own, which the service hears nothing of.
    pub fn private_start(&mut self, session: &str) {
        if self.private.is_some() || !self.is_idle(session) || self.session(session).bell {
            return;
        }
        self.disturbed = true;
        // In the millisecond the last turn ended in, nothing would tell it from that one.
        self.now = self.now.max(self.session(session).idle + 1);
        let now = self.now;
        let id = format!("msg_{}", self.id());
        let s = self.session(session);
        s.rows.push(json!({"id": id, "type": "user", "text": "in an editor", "time": {"created": now}}));
        s.busy = now;
        s.claimed = true;
        self.before_private = self.truth.len();
        // An editor's server is there long before the turn.
        self.private = Some((session.to_owned(), Holder { pid: 4242, started_ms: 1_798_300_000_000, name: "opencode acp".into() }));
    }

    /// It ends the turn, or is killed in the middle of it.
    pub fn private_end(&mut self, killed: bool) {
        let Some((session, _)) = self.private.take() else { return };
        if killed {
            return;
        }
        self.now += 1;
        let (id, now) = (self.id(), self.now);
        let s = self.session(&session);
        s.rows.push(json!({"id": format!("msg_{id}"), "type": "idle", "outcome": "succeeded", "time": {"created": now}}));
        s.idle = now;
        s.claimed = false;
    }

    /// Sees to one call of ccm's, or of another client's.
    pub fn answer(&mut self, call: &Call, by_ccm: bool) -> (u16, Value) {
        self.by_ccm = by_ccm;
        let body = call.body.clone().unwrap_or(Value::Null);
        let (status, answer) = self.see_to(call.method, &call.path, &body);
        self.done.push(Done { path: call.path.clone(), body });
        (status, answer)
    }

    /// Whether another client has a part in the turn at `at`: a prompt, or the background job whose result woke it.
    pub fn is_shared(&self, at: usize) -> bool {
        let starter = |job: &String| self.job_turns.iter().find(|(id, _)| id == job).map(|(_, turn)| *turn);
        self.truth[at].items.iter().any(|item| match item {
            From::Ours(_) => false,
            From::Foreign => true,
            From::Job(job) => starter(job).is_none_or(|turn| turn.is_some_and(|turn| turn != at && self.is_shared(turn))),
        })
    }

    /// The turn that ran `prompt`, if one took it.
    pub fn ran(&self, prompt: &str) -> Option<&Turn> {
        self.truth.iter().find(|t| t.items.iter().any(|i| matches!(i, From::Ours(p) if p == prompt)))
    }

    /// The turn of `session` that has not ended, by its place in `truth`.
    pub fn open_turn(&self, session: &str) -> Option<usize> {
        let s = self.sessions.get(session)?;
        let open = |t: &Turn| t.session == session && t.outcome.is_none();
        (s.claimed && self.truth.get(s.turn).is_some_and(open)).then_some(s.turn)
    }

    /// The session's own turns, oldest first.
    pub fn turns_of(&self, session: &str) -> impl Iterator<Item = &Turn> {
        self.truth.iter().filter(move |t| t.session == session)
    }
}

/// The prompt of ccm's that `item` (an inbox payload or a row) carries.
pub fn ours(item: &Value) -> Option<String> {
    item["metadata"]["ccm"]["prompt"].as_str().map(str::to_owned)
}
