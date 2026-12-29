//! Single events and answers at the moment they matter, each in an order a random run seldom draws.

use std::collections::BTreeMap;

use ccm_core::driver::{DriverInput, DriverSpec, Placement};
use ccm_core::http::Method;
use ccm_core::service_driver::{Heard, Holder};
use ccm_core::wire::Wire;
use ccm_domain::backend::chat::{ChatEvent, PromptId, RunState};
use serde_json::{Value, json};

use super::played::Played;

mod asks;
mod family;
mod prompts;
mod reads;
mod settings;
mod stops;

const SES: &str = "ses_2bd000000001ccmProbe000001";
/// The folder the recorded lists are of.
const FOLDER: &str = "/sandbox/work";

/// A chat on an idle session. The test says what the service does and answers every call but the reads, whose answers
/// are `played.reads`.
struct Chat {
    played: Played,
    /// Events so far, for their ids.
    events: i64,
    /// How many calls and events `did` and `told` gave out.
    done: (usize, usize),
}

impl Chat {
    fn new(spec: DriverSpec) -> Chat {
        let mut chat = Chat { played: Played::with(SES, FOLDER, spec, BTreeMap::new()), events: 0, done: (0, 0) };
        chat.played.now = 1000;
        chat.skip();
        chat
    }

    /// One whose turn holds the prompt `p1` alone.
    fn running(spec: DriverSpec) -> Chat {
        let mut chat = Chat::new(spec);
        chat.send("p1");
        chat.answer("/prompt", 200, Value::Null);
        chat.arrives("p1");
        chat.event("execution.started", json!({}));
        chat.taken("p1");
        chat.skip();
        chat
    }

    fn skip(&mut self) {
        self.done = (self.played.calls.len(), self.played.events.len());
    }

    /// An event of the session's, a millisecond after the last.
    fn event(&mut self, kind: &str, data: Value) {
        self.played.now += 1;
        self.event_at(self.played.now, kind, data);
    }

    fn event_at(&mut self, created: i64, kind: &str, mut data: Value) {
        self.events += 1;
        let kind = if ["form.", "permission.", "agent.updated", "experimental."].iter().any(|k| kind.starts_with(k)) {
            kind.to_owned()
        } else {
            format!("session.{kind}")
        };
        if data["sessionID"].is_null() {
            data["sessionID"] = json!(SES);
        }
        let id = id("evt", created, self.events);
        self.played.event(&json!({"id": id, "created": created, "type": kind, "location": {"directory": FOLDER}, "data": data}));
    }

    fn input(&mut self, input: DriverInput) {
        let out = self.played.wire.input(input, self.played.now).unwrap();
        self.played.take(out);
    }

    fn prompt(&mut self, name: &str, text: &str) {
        self.input(DriverInput::Prompt { prompt: PromptId(name.into()), text: text.into(), images: Vec::new(), place: Placement::Turn });
    }

    fn send(&mut self, name: &str) {
        self.prompt(name, "do it");
    }

    fn stop(&mut self) {
        self.input(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false });
    }

    fn close(&mut self) {
        let out = self.played.wire.closing();
        self.played.take(out);
    }

    fn holders(&mut self, programs: Vec<Holder>) {
        let id = self.played.holders.take().expect("nobody was asked who has the database open");
        let out = self.played.wire.hear(&Heard::Holders { id, programs }, self.played.now);
        self.played.take(out);
    }

    /// Answers the newest call that ends in `path`; status 0 is an answer that was lost.
    fn answer(&mut self, path: &str, status: u16, body: Value) {
        let call = self.played.calls.iter().rfind(|c| c.path.ends_with(path)).unwrap_or_else(|| panic!("no call of {path}")).clone();
        self.played.reply(call.id, status, body);
    }

    /// The next timer rings; how long it took.
    fn tick(&mut self) -> i64 {
        let (due, before) = (self.played.wire.due().expect("nothing is waited for"), self.played.now);
        self.played.now = due;
        let out = self.played.wire.tick(due);
        self.played.take(out);
        due - before
    }

    fn message(&self, name: &str) -> String {
        let body = self.played.calls.iter().filter_map(|c| c.body.as_ref()).find(|b| b["metadata"]["ccm"]["prompt"] == name);
        body.and_then(|b| b["id"].as_str()).unwrap_or_else(|| panic!("{name} was not posted")).to_owned()
    }

    fn item(&self, name: &str) -> Value {
        json!({"type": "user", "payload": {"text": "do it", "metadata": {"ccm": {"prompt": name}}}, "delivery": "steer"})
    }

    /// The service says that it has the prompt, or that a turn took it.
    fn arrives(&mut self, name: &str) {
        self.event("inbox.enqueued", json!({"inboxID": self.message(name), "item": self.item(name)}));
    }

    fn taken(&mut self, name: &str) {
        self.event("inbox.delivered", json!({"inboxID": self.message(name)}));
    }

    fn asks(&mut self, n: u8, session: &str) {
        self.event("permission.asked", permission(n, self.played.now, session));
    }

    fn asks_a_form(&mut self, n: u8) {
        self.event("form.created", form(n, self.played.now, SES));
    }

    /// `experimental.job.updated` of a background job of `parent`'s; a subagent's session has the job's id.
    fn job(&mut self, id: &str, parent: &str, status: &str) {
        let kind = if id.starts_with("ses") { "subagent" } else { "shell" };
        let info = json!({"id": id, "kind": kind, "sessionID": parent, "childSessionID": id, "status": status, "title": "work"});
        self.event("experimental.job.updated", json!({"info": info, "sessionID": parent}));
    }

    /// Call `call` of the turn's names what it started.
    fn starts(&mut self, call: &str, job: &str) {
        let key = if job.starts_with("ses") { "sessionID" } else { "shellID" };
        self.event("tool.progress", json!({"assistantMessageID": "msg_a", "id": call, "metadata": {key: job}}));
    }

    /// Another client's prompt goes into the turn.
    fn foreign(&mut self) {
        self.event("inbox.enqueued", json!({"inboxID": "msg_foreign", "item": {"type": "user", "payload": {"text": "x"}}}));
        self.event("inbox.delivered", json!({"inboxID": "msg_foreign"}));
    }

    /// The session reads as busy since `busy`, and the service as running it or not.
    fn busy(&mut self, busy: i64, listed: bool) {
        self.played.reads.insert("/api/session/*".into(), json!({"data": {"id": SES, "time": {"created": 1, "busy": busy}}}));
        let active = if listed { json!({SES: {"type": "running"}}) } else { json!({}) };
        self.played.reads.insert("/api/session/active".into(), json!({"data": active}));
    }

    /// What the reads of the session's `inbox`, `message`, … say, the newest row first.
    fn reads(&mut self, what: &str, data: Value) {
        self.played.reads.insert(format!("/api/session/*/{what}"), json!({"data": data, "cursor": {"next": null}}));
    }

    /// The inbox reads as holding these prompts.
    fn holds(&mut self, names: &[&str]) {
        let item = |name: &&str| json!({"id": self.message(name), "type": "user", "payload": self.item(name)["payload"], "time": {"created": 1000}});
        let items: Vec<Value> = names.iter().map(item).collect();
        self.reads("inbox", json!(items));
    }

    /// How many calls so far have `path` in theirs.
    fn count(&self, path: &str) -> usize {
        self.played.calls.iter().filter(|c| c.path.contains(path)).count()
    }

    /// What ccm did since the last look, reads aside.
    fn did(&mut self) -> Vec<String> {
        let calls = self.played.calls[self.done.0..].to_vec();
        self.done.0 = self.played.calls.len();
        let act = |call: &ccm_core::service_driver::Call| {
            let tail = call.path.trim_start_matches(&format!("/api/session/{SES}")).to_owned();
            let prompt = call.body.as_ref().and_then(|b| b["metadata"]["ccm"]["prompt"].as_str());
            let sent = |id: &str| (1..9).map(|n| format!("p{n}")).find(|p| self.posted(p).as_deref() == Some(id));
            match (call.method, tail.trim_start_matches('/').split_once('/')) {
                (Method::Get, _) => None,
                (Method::Post, None) if prompt.is_some() => prompt.map(|p| format!("post {p}")),
                (Method::Delete, Some(("inbox", id))) => Some(format!("withdraw {}", sent(id).unwrap_or(id.to_owned()))),
                _ if tail.ends_with("/reply") => tail.rsplit('/').nth(1).map(|id| format!("reply {}", named(id))),
                _ => Some(tail.trim_start_matches('/').to_owned()),
            }
        };
        calls.iter().filter_map(act).collect()
    }

    fn posted(&self, name: &str) -> Option<String> {
        let mut bodies = self.played.calls.iter().filter_map(|c| c.body.as_ref());
        bodies.find(|b| b["metadata"]["ccm"]["prompt"] == name).and_then(|b| b["id"].as_str().map(str::to_owned))
    }

    /// What ccm told since the last look, in short.
    fn told(&mut self) -> Vec<String> {
        let events = &self.played.events[self.done.1..];
        self.done.1 = self.played.events.len();
        events.iter().filter_map(short).collect()
    }
}

fn id(kind: &str, created: i64, n: i64) -> String {
    format!("{kind}_{:012x}Moment00000000", created * 4096 + n)
}

fn short(event: &ChatEvent) -> Option<String> {
    Some(match event {
        ChatEvent::Prompt { prompt, stage } => format!("{} {stage:?}", prompt.0),
        ChatEvent::TurnEnded { local: true, .. } => "end local".into(),
        ChatEvent::TurnEnded { interrupted: true, .. } => "end interrupted".into(),
        ChatEvent::TurnEnded { ok, .. } => format!("end {ok}"),
        ChatEvent::Run { run } => match run {
            RunState::Idle => "idle".into(),
            RunState::Running => "running".into(),
            other => format!("{other:?}"),
        },
        ChatEvent::Refused { reason, .. } => reason.clone(),
        ChatEvent::Failure { failure } => format!("failure {}", failure.message),
        ChatEvent::Request { card } => format!("card {}", named(&card.id)),
        ChatEvent::RequestCancelled { request } => format!("{} gone", named(request)),
        ChatEvent::RequestSettled { request, ok, error } => format!("{} {ok} {}", named(request), error.as_deref().unwrap_or("")),
        ChatEvent::BlockStart { message_id, index, .. } => format!("block {message_id} {index}"),
        ChatEvent::BlockStop { message_id, index } => format!("close {message_id} {index}"),
        ChatEvent::BackgroundTasks { tasks } => format!("jobs {}", tasks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>().join(" ")),
        ChatEvent::Named { name } => format!("named {name}"),
        ChatEvent::ToolInput { input_json, .. } => format!("input {input_json}"),
        _ => return None,
    })
}

/// The id of request `n`, asked at `at`: ids sort by time.
fn request(kind: &str, n: u8, at: i64) -> String {
    format!("{kind}_{:012x}{n}", at * 4096)
}

/// The other way round: `per 1`.
fn named(id: &str) -> String {
    format!("{} {}", &id[..3], &id[id.len() - 1..])
}

fn permission(n: u8, at: i64, session: &str) -> Value {
    json!({"id": request("per", n, at), "sessionID": session, "action": "shell", "resources": ["ls"], "save": ["ls *"], "metadata": {}})
}

fn form(n: u8, at: i64, session: &str) -> Value {
    json!({"form": {"id": request("frm", n, at), "sessionID": session, "title": "Which?", "fields": [{"key": "a", "type": "string"}]}})
}
