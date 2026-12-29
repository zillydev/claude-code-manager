//! A recorded session of the 2.6.7 service (`tests/fixtures/opencode-wire/`, its folder scrubbed to `/sandbox`) as ccm hears it.
//! The requests were a probe's: each stands for what the user did, and its answer answers the call ccm makes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ccm_core::driver::{DriverInput, DriverSpec, Placement};
use ccm_core::http::Method;
use ccm_core::opencode::translate::Translator;
use ccm_core::service_driver::{Call, Heard, Say};
use ccm_core::wire::{Output, Wire};
use ccm_domain::backend::chat::{ChatEvent, PromptId};
use ccm_domain::backend::request::{Answer, RequestAnswer, RequestBody, RequestCard};
use ccm_domain::machines::host::LiveTurn;
use serde_json::{Value, json};

use super::rig::{setup, spec};
use crate::sid;

pub fn fixture(name: &str) -> Vec<Value> {
    let path: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/opencode-wire").join(format!("{name}.jsonl"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut records: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}"))).collect();
    // Some recordings number no request: its answer is then the next one with its path.
    let mut open: Vec<(String, usize)> = Vec::new();
    for (at, record) in records.iter_mut().enumerate() {
        let (dir, path) = (record["dir"].clone(), record["path"].as_str().unwrap_or_default().to_owned());
        if record["n"].is_u64() || (dir != "req" && dir != "res") {
            continue;
        }
        let number = if dir == "req" {
            open.push((path, at));
            at
        } else {
            let of = open.iter().position(|(p, _)| *p == path).unwrap_or_else(|| panic!("{name}: an answer to no request at {at}"));
            open.remove(of).1
        };
        record["n"] = json!(number);
    }
    // The recorder's own clock, in the service's time.
    let seconds = |r: &Value| r["t"].as_f64().unwrap_or(0.0) * 1000.0;
    let dated = records.iter().find_map(|r| Some(r["event"]["created"].as_f64()? - seconds(r)));
    for record in &mut records {
        #[allow(clippy::cast_possible_truncation)]
        let now = (dated.unwrap_or(0.0) + seconds(record)) as i64;
        record["now"] = json!(now);
    }
    records
}

/// `path` without its query and with every id's place alone.
pub fn shape(path: &str) -> String {
    let route = path.split('?').next().unwrap_or(path);
    let part = |p: &str| {
        if p.split_once('_').is_some_and(|(k, _)| ["ses", "msg", "per", "frm", "sh"].contains(&k)) { "*".into() } else { p.to_owned() }
    };
    route.split('/').map(part).collect::<Vec<String>>().join("/")
}

/// What the lists of a folder said in a recording, by the path that asks.
pub fn lists(records: &[Value]) -> BTreeMap<String, Value> {
    let mut paths = BTreeMap::new();
    let mut lists = BTreeMap::new();
    for r in records {
        if r["dir"] == "req" && r["method"] == "GET" {
            paths.insert(r["n"].as_u64(), shape(r["path"].as_str().unwrap()));
        } else if let Some(path) =
            paths.get(&r["n"].as_u64()).filter(|p| r["dir"] == "res" && !p.contains("/session") && !p.contains("/shell"))
        {
            lists.insert(path.clone(), r["body"].clone());
        }
    }
    lists
}

/// One session of a recording as ccm heard it.
pub struct Played {
    pub wire: Translator,
    pub session: String,
    pub now: i64,
    pub lists: BTreeMap<String, Value>,
    /// What every other read says, or one of a list, by its shape, until something else is set.
    pub reads: BTreeMap<String, Value>,
    pub calls: Vec<Call>,
    pub events: Vec<ChatEvent>,
    /// The prompts sent, each before the event of this number.
    pub sent: Vec<(usize, PromptId, String)>,
    pub cards: BTreeMap<String, RequestCard>,
    /// The recording's name of each message ccm named itself, and ccm's.
    pub names: Vec<(String, String)>,
    /// The recording's name of each prompt that ccm posts only later, as it does behind a Stop.
    unnamed: BTreeMap<String, String>,
    /// The calls that wait for the recorded answer, by the request's number.
    waiting: BTreeMap<u64, u64>,
    /// Reads of a resync that are still under way, so that what the stream says meanwhile is heard first.
    pub asleep: Option<Vec<Call>>,
    /// The question which programs have the database open.
    pub holders: Option<u64>,
}

impl Played {
    pub fn open(session: &str, folder: &str) -> Played {
        Played::with(session, folder, spec(false), BTreeMap::new())
    }

    /// `reads`: what its first reads say, by their shape.
    pub fn with(session: &str, folder: &str, spec: DriverSpec, mut reads: BTreeMap<String, Value>) -> Played {
        let spec = DriverSpec { session: sid(session), resume: true, cwd: folder.into(), ..spec };
        let idle = json!({"data": {"id": session, "time": {"created": 1}, "location": {"directory": folder}}});
        reads.entry("/api/session/*".to_owned()).or_insert(idle);
        let mut played = Played {
            wire: Translator::new(setup(spec)),
            session: session.to_owned(),
            now: 1,
            lists: lists(&fixture("open")),
            reads,
            calls: Vec::new(),
            events: Vec::new(),
            sent: Vec::new(),
            cards: BTreeMap::new(),
            names: Vec::new(),
            unnamed: BTreeMap::new(),
            waiting: BTreeMap::new(),
            asleep: None,
            holders: None,
        };
        played.up("1");
        assert!(played.wire.live(), "{:?}", played.events);
        played
    }

    pub fn down(&mut self, stopped: bool) {
        let out = self.wire.hear(&Heard::Down { stopped }, self.now);
        self.take(out);
    }

    /// Answers what a resync asked while asleep.
    pub fn wake(&mut self) {
        for call in self.asleep.take().unwrap_or_default() {
            self.answer_call(&call);
        }
    }

    pub fn up(&mut self, instance: &str) {
        let out = self.wire.hear(&Heard::Up { instance: instance.into(), version: "2.6.7".into() }, self.now);
        self.take(out);
    }

    /// Answers what the recording has no answer for: a folder's lists, and the session's reads.
    pub fn take(&mut self, out: Output<Say>) {
        for event in &out.events {
            if let ChatEvent::Request { card } = event {
                self.cards.insert(card.id.clone(), card.clone());
            }
        }
        self.events.extend(out.events);
        for said in out.lines {
            let call = match said {
                Say::Call(call) => call,
                Say::Holders { id } => {
                    self.holders = Some(id);
                    continue;
                }
                Say::Start => continue,
            };
            self.name(&call);
            self.calls.push(call.clone());
            match &mut self.asleep {
                Some(asleep) if call.method == Method::Get => asleep.push(call),
                _ => self.answer_call(&call),
            }
        }
    }

    /// Binds the message `call` posts to the one the recording has in its place.
    fn name(&mut self, call: &Call) {
        let Some(body) = call.body.as_ref().filter(|_| call.path.ends_with("/prompt")) else { return };
        if let Some(theirs) = body["metadata"]["ccm"]["prompt"].as_str().and_then(|p| self.unnamed.remove(p)) {
            self.names.push((theirs, body["id"].as_str().unwrap().to_owned()));
        }
    }

    /// The first page is the only one a recording has.
    fn answer_call(&mut self, call: &Call) {
        let shape = shape(&call.path);
        let nothing = || json!({"data": [], "cursor": {"next": null}});
        let read = self.reads.get(&shape).or(self.lists.get(&shape)).filter(|_| !call.path.contains("cursor="));
        let answer = match call.method {
            Method::Get if shape.contains("/output") => None,
            Method::Get => Some((200, read.cloned().unwrap_or_else(nothing))),
            Method::Put | Method::Patch => Some((204, Value::Null)),
            _ => None,
        };
        if let Some((status, body)) = answer {
            self.reply(call.id, status, body);
        }
    }

    pub fn reply(&mut self, id: u64, status: u16, body: Value) {
        let out = self.wire.hear(&Heard::Reply { id, status, body }, self.now);
        self.take(out);
    }

    /// Does `input`, and waits for the recorded answer to request `n` as that to the call it came to.
    pub fn give(&mut self, input: DriverInput, n: u64) {
        let before = self.calls.len();
        let out = self.wire.input(input.clone(), self.now).unwrap_or_else(|e| panic!("{input:?}: {e}"));
        self.take(out);
        let acts = |c: &&Call| !matches!(c.method, Method::Get);
        if let Some(call) = self.calls[before..].iter().rfind(acts) {
            self.waiting.insert(n, call.id);
        }
    }

    pub fn send(&mut self, text: &str, place: Placement, n: u64) {
        let prompt = PromptId(format!("p{n}"));
        self.sent.push((self.events.len(), prompt.clone(), text.to_owned()));
        self.give(DriverInput::Prompt { prompt, text: text.to_owned(), images: Vec::new(), place }, n);
    }

    /// `record` with each message under ccm's name for it.
    pub fn renamed(&self, record: &Value) -> Value {
        let mut text = record.to_string();
        for (theirs, ours) in &self.names {
            text = text.replace(theirs, ours);
        }
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{text}: {e}"))
    }

    pub fn event(&mut self, event: &Value) {
        let out = self.wire.hear(&Heard::Event(event.clone()), self.now);
        self.take(out);
    }

    /// Plays one record; `answers` are the recorded answers by their request's number.
    pub fn play(&mut self, record: &Value, answers: &BTreeMap<u64, Value>) {
        let record = self.renamed(record);
        self.now = record["now"].as_i64().unwrap_or(self.now);
        let n = record["n"].as_u64().unwrap_or(0);
        match record["dir"].as_str() {
            Some("event") => self.event(&record["event"]),
            Some("res") => {
                if let Some(id) = self.waiting.remove(&n) {
                    let status = record["status"].as_u64().and_then(|s| u16::try_from(s).ok()).unwrap_or(0);
                    self.reply(id, status, record["body"].clone());
                }
            }
            Some("req") => self.request(&record, n, answers.get(&n).unwrap_or(&Value::Null)),
            _ => {}
        }
    }

    fn request(&mut self, record: &Value, n: u64, answer: &Value) {
        let (method, path, body) = (record["method"].as_str().unwrap(), record["path"].as_str().unwrap(), &record["body"]);
        let own = path.contains(&self.session);
        let refused = answer["status"].as_u64() >= Some(400);
        let card = path.split(['/', '?']).find_map(|p| self.cards.get(p)).cloned();
        match (method, path.rsplit('/').next().unwrap_or_default()) {
            ("POST", "prompt") if own && body["delivery"] != "queue" && body["resume"] != false => {
                let theirs = answer["body"]["data"]["id"].as_str().unwrap_or_default();
                let known = self.names.iter().any(|(a, b)| a == theirs || b == theirs);
                if known || !(refused || body["files"].is_null() || body["files"].is_array()) {
                    return;
                }
                if !theirs.is_empty() {
                    self.unnamed.insert(format!("p{n}"), theirs.to_owned());
                }
                let place = if self.wire.in_turn() { Placement::Steer } else { Placement::Turn };
                self.send(body["text"].as_str().unwrap_or_default(), place, n);
            }
            ("POST", "compact") if own && body["delivery"] != "queue" => {
                self.send("/compact", if self.wire.in_turn() { Placement::Steer } else { Placement::Turn }, n);
                let ours = self.calls.last().and_then(|c| c.body.as_ref()?["id"].as_str().map(str::to_owned));
                let theirs = answer["body"]["data"]["id"].as_str().or(body["id"].as_str());
                if let (Some(ours), Some(theirs)) = (ours, theirs) {
                    self.names.push((theirs.to_owned(), ours));
                }
            }
            // One that makes no prompt is over by the clock, which a recording lacks.
            ("POST", "command") if own && !refused && body["delivery"] != "queue" && body["name"] != "sub" && body["text"] != "clear" => {
                let (name, text) = (body["name"].as_str().unwrap(), body["text"].as_str().unwrap_or_default());
                self.send(&format!("/{name} {text}"), Placement::Turn, n);
            }
            ("POST", "interrupt") if own => {
                self.give(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false }, n);
            }
            ("POST", "reply") => {
                if let Some(answer) = card.as_ref().filter(|_| !refused).and_then(|card| answer_of(card, body)) {
                    self.answer(card, answer, n);
                }
            }
            ("DELETE", _) if path.contains("/form/") && !refused => {
                let words = path.contains("message=");
                self.answer(card, RequestAnswer::Dismiss { reason: None, interrupt: !words }, n);
            }
            _ => {}
        }
    }

    fn answer(&mut self, card: Option<RequestCard>, answer: RequestAnswer, n: u64) {
        if let Some(card) = card {
            self.cards.remove(&card.id);
            self.give(DriverInput::Answer { card, answer }, n);
        }
    }

    /// The whole chat as a window folds it.
    pub fn live(&self) -> LiveTurn {
        self.fold(self.events.len())
    }

    /// The window's fold after it sent every prompt and heard every event before `end`.
    pub fn fold(&self, end: usize) -> LiveTurn {
        let mut live = LiveTurn::new();
        let mut sent = self.sent.iter().peekable();
        for (at, event) in self.events[..end].iter().enumerate() {
            while let Some((_, prompt, text)) = sent.next_if(|(before, ..)| *before <= at) {
                live.sent(prompt.clone(), text.clone(), Vec::new(), false);
            }
            live.apply(event);
        }
        live
    }

    /// The rows the recording left, under ccm's names.
    pub fn rows(&self, name: &str) -> Vec<Value> {
        fixture(&format!("{name}.rows")).iter().map(|r| self.renamed(r)).collect()
    }
}

/// The answer a recorded reply gave `card`.
fn answer_of(card: &RequestCard, body: &Value) -> Option<RequestAnswer> {
    if let Some(decision) = body["decision"].as_str() {
        let RequestBody::Permission(p) = &card.body else { return None };
        if !p.options.iter().any(|o| o.id == decision) {
            return None;
        }
        let reason = body["message"].as_str().map(str::to_owned);
        if decision == "reject" && reason.is_none() {
            return Some(RequestAnswer::Dismiss { reason: None, interrupt: true });
        }
        return Some(RequestAnswer::Permit { option: decision.to_owned(), reason });
    }
    let RequestBody::Questions { questions } = &card.body else { return None };
    let answers = body["answer"].as_object()?.iter().filter_map(|(key, said)| {
        let question = questions.iter().find(|q| q.key == *key)?;
        let said: Vec<String> = match said {
            Value::Array(all) => all.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
            Value::String(one) => vec![one.clone()],
            other => vec![other.to_string()],
        };
        let (chosen, typed): (Vec<String>, Vec<String>) = said.into_iter().partition(|v| question.options.iter().any(|o| o.value == *v));
        Some((key.clone(), Answer { chosen, typed: (!typed.is_empty()).then(|| typed.join(", ")) }))
    });
    let answers: Vec<(String, Answer)> = answers.collect();
    (!answers.is_empty()).then_some(RequestAnswer::Answers { answers })
}

/// The sessions a recording made that have no parent, each with its folder.
pub fn sessions(records: &[Value]) -> Vec<(String, String)> {
    let made = records.iter().filter(|r| r["event"]["type"] == "session.created" && r["event"]["data"]["parentID"].is_null());
    let place = |r: &Value| {
        let data = &r["event"]["data"];
        (data["sessionID"].as_str().unwrap().to_owned(), data["location"]["directory"].as_str().unwrap_or("/sandbox/work").to_owned())
    };
    made.map(place).collect()
}

pub fn answers(records: &[Value]) -> BTreeMap<u64, Value> {
    records.iter().filter(|r| r["dir"] == "res").filter_map(|r| Some((r["n"].as_u64()?, r.clone()))).collect()
}

pub fn play(name: &str, session: &str, folder: &str) -> Played {
    let records = fixture(name);
    let answers = answers(&records);
    // The folder's own commands.
    let reads = lists(&records).into_iter().filter(|(path, _)| path == "/api/command").collect();
    let mut played = Played::with(session, folder, spec(false), reads);
    for record in &records {
        played.play(record, &answers);
    }
    played
}

/// Every session of the recording `name`.
pub fn play_all(name: &str) -> Vec<Played> {
    sessions(&fixture(name)).iter().map(|(session, folder)| play(name, session, folder)).collect()
}
