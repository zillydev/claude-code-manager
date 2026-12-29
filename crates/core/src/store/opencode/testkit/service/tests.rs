//! The fake service as the contract it is: a client that keeps to the recording hears all of it under its own names, and
//! each way of not keeping to it is told.

mod asked;
mod tee;
mod told;

use std::collections::BTreeMap;
use std::io::Lines;
use std::panic::{catch_unwind, AssertUnwindSafe};

use rusqlite::Connection;
use serde_json::{json, Map};
use tempfile::TempDir;

use super::contract::{Ask, Binds, Kind};
use super::play::{FOLDER, HOME};
use super::*;
use crate::store::opencode::testkit::trace;
use crate::store::opencode::{registered, Locator, Registered};

/// Long enough for whatever is on its way, short enough to wait for what never comes.
const SOON: Duration = Duration::from_millis(300);

/// ccm as the recording's requests make it, under names of its own.
struct Client {
    home: Home,
    /// Recorded names and the client's.
    names: Vec<(String, String)>,
    streams: Vec<Stream>,
}

struct Stream(Lines<Box<dyn BufRead + Send>>);

impl Stream {
    /// The next event, or `None` once the stream ended.
    fn next(&mut self) -> Option<Value> {
        loop {
            match self.0.next()? {
                Ok(line) => match line.strip_prefix("data: ") {
                    Some(event) => return Some(serde_json::from_str(event).unwrap()),
                    None => continue,
                },
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return None,
                Err(e) => panic!("nothing is said and the stream goes on: {e}"),
            }
        }
    }

    /// Reads on a thread of its own, the kind of each event.
    fn kinds(mut self) -> std::sync::mpsc::Receiver<Value> {
        let (tx, rx) = std::sync::mpsc::channel();
        thread::spawn(move || while self.next().is_some_and(|event| tx.send(event["type"].clone()).is_ok()) {});
        rx
    }
}

impl Client {
    fn of(dir: &Path) -> Client {
        Client { home: home(dir), names: Vec::new(), streams: Vec::new() }
    }

    /// `ask` on a thread of its own.
    fn asks<T: Send + 'static>(&self, ask: impl FnOnce(&Client) -> T + Send + 'static) -> JoinHandle<T> {
        let client = Client { home: self.home.clone(), names: self.names.clone(), streams: Vec::new() };
        thread::spawn(move || ask(&client))
    }

    fn service(&self) -> Registered {
        registered(&self.home).unwrap().expect("a state file that names a live process")
    }

    fn own(&self, value: &Value) -> Value {
        let mut text = value.to_string();
        for (from, to) in &self.names {
            text = text.replace(from, to);
        }
        serde_json::from_str(&text).unwrap()
    }

    fn call_as(&self, password: &str, method: &str, path: &str, body: &[u8]) -> io::Result<http::Answer> {
        let to = self.service().url.strip_prefix("http://").unwrap().parse().unwrap();
        http::ask(to, &format!("Basic {}", STANDARD.encode(format!("opencode:{password}"))), method, path, body)
    }

    fn call(&self, method: &str, path: &str, body: &Value) -> io::Result<(u16, Value)> {
        let body = if body.is_null() { String::new() } else { body.to_string() };
        let mut answer = self.call_as(&self.service().password.unwrap(), method, path, body.as_bytes())?;
        let mut said = String::new();
        answer.body.read_to_string(&mut said)?;
        Ok((answer.status, if said.is_empty() { Value::Null } else { serde_json::from_str(&said).unwrap() }))
    }

    fn get(&self, path: &str) -> (u16, Value) {
        self.call("GET", path, &Value::Null).unwrap()
    }

    /// Opens the event stream, of a service that ccm would start first where it is down.
    fn open(&mut self) {
        std::fs::rename(next_state_file(&self.home), state_file(&self.home)).ok();
        let answer = self.call_as(&self.service().password.unwrap(), "GET", "/api/event", b"").unwrap();
        let mut stream = Stream(answer.body.lines());
        assert_eq!(stream.next().unwrap()["type"], "server.connected");
        self.streams.push(stream);
    }

    fn ask(&self, record: &Value) -> io::Result<(u16, Value)> {
        let mut record = self.own(record);
        if let Some(variables) = record.pointer_mut("/body/variables").and_then(Value::as_object_mut) {
            // A recording leaves the recorder's out.
            variables.entry("PATH").or_insert(json!("/bin"));
        }
        self.call(record["method"].as_str().unwrap(), record["path"].as_str().unwrap(), &record["body"])
    }

    /// Does what the recording's client did, and holds the service to what it said then.
    fn follow(&mut self, records: &[Value]) {
        let mut answers = Vec::new();
        for record in records {
            match record["dir"].as_str().unwrap() {
                "up" => self.open(),
                "eof" => {
                    self.streams.drain(..).for_each(|mut stream| assert_eq!(stream.next(), None, "the streams end where they ended"));
                }
                "req" => answers.push(self.ask(record).unwrap()),
                "res" => {
                    let (status, body) = answers.remove(0);
                    let recorded = still(&self.own(&record["body"]));
                    assert_eq!((json!(status), still(&body)), (record["status"].clone(), recorded), "{record}");
                }
                "event" => {
                    let said = still(&self.own(&record["event"]));
                    self.streams.iter_mut().for_each(|stream| assert_eq!(stream.next().as_ref().map(still), Some(said.clone())));
                }
                _ => {}
            }
        }
    }
}

/// `value` without its times, which a playing moves.
fn still(value: &Value) -> Value {
    match value {
        Value::Number(n) if n.as_i64().is_some_and(|n| times::TIMES.contains(&n)) => json!("a time"),
        Value::Array(items) => items.iter().map(still).collect(),
        Value::Object(fields) => fields.iter().map(|(key, value)| (key.clone(), still(value))).collect::<Map<_, _>>().into(),
        _ => value.clone(),
    }
}

/// The records in `path`, but for the reads of what a command printed: a client makes those by the clock.
fn records(path: &Path) -> Vec<Value> {
    let text = std::fs::read_to_string(path).unwrap();
    let all: Vec<Value> = text.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    let by_the_clock: Vec<&Value> = all.iter().filter(|r| r["path"].as_str().is_some_and(|path| path.contains("/output?"))).map(|r| &r["n"]).collect();
    all.iter().filter(|r| r["n"].is_null() || !by_the_clock.contains(&&r["n"])).cloned().collect()
}

fn write(dir: &TempDir, records: &[Value]) -> PathBuf {
    let path = dir.path().join("trace.jsonl");
    std::fs::write(&path, records.iter().map(|r| format!("{r}\n")).collect::<String>()).unwrap();
    path
}

/// A service in a home of its own that plays `records`, and its client.
fn playing(records: &[Value]) -> (TempDir, FakeService, Client) {
    let dir = TempDir::new().unwrap();
    let service = FakeService::play(&write(&dir, records), dir.path()).unwrap();
    let client = Client::of(dir.path());
    (dir, service, client)
}

const SESSION: &str = "ses_d419f0000ffeAAAAAAAAAAAAAA";
const MESSAGE: &str = "msg_2be600000001AAAAAAAAAAAAAA";
const PLUGINS: &str = "/api/plugin?location[directory]=%2Fsandbox%2Fwork";

fn req(n: u64, method: &str, path: &str, body: Value) -> Value {
    json!({ "dir": "req", "n": n, "method": method, "path": path, "body": body })
}

fn res(n: u64, body: Value) -> Value {
    json!({ "dir": "res", "n": n, "status": 200, "body": body })
}

fn up() -> Value {
    json!({ "dir": "up", "run": 1 })
}

fn said(text: &str) -> Value {
    json!({ "dir": "event", "event": { "type": text } })
}

/// Rows of a session, by what sets them apart.
fn rows(session: Value) -> [Value; 2] {
    let mut row = json!({ "id": SESSION, "project_id": "p", "slug": "s", "directory": "/sandbox/work", "version": "2.6.7", "time_created": 1, "time_updated": 1 });
    row.as_object_mut().unwrap().extend(session.as_object().unwrap().clone());
    let project = json!({ "id": "p", "worktree": "/sandbox/work", "sandboxes": [], "time_created": 1, "time_updated": 1 });
    [json!({ "dir": "row", "table": "project", "row": project }), json!({ "dir": "row", "table": "session_v2", "row": row })]
}

fn user(id: &str, seq: i64) -> Value {
    let row = json!({ "id": id, "session_id": SESSION, "type": "user", "seq": seq, "time_created": 1, "time_updated": 1, "data": { "text": "Go" } });
    json!({ "dir": "row", "table": "session_message", "row": row })
}

/// The records of these kinds, without what tells one recording's from another's.
fn of<'a>(records: &'a [Value], dirs: &'a [&str]) -> impl Iterator<Item = Value> + 'a {
    records.iter().filter(|r| dirs.contains(&r["dir"].as_str().unwrap())).map(|r| {
        let mut record = r.clone();
        record.as_object_mut().unwrap().retain(|key, _| !["n", "t"].contains(&key.as_str()));
        record
    })
}

/// How the rows of a recording end up.
fn stored(records: &[Value]) -> BTreeMap<String, Map<String, Value>> {
    let mut left: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
    for record in of(records, &["row"]) {
        let row = &still(&record["row"]);
        let last = left.entry(format!("{} {} {} {}", record["table"], row["id"], row["message_id"], row["ordinal"])).or_default();
        last.extend(row.as_object().unwrap().clone());
        last.retain(|_, value| !value.is_null());
    }
    left
}

/// What `sql` counts in the database of `home`.
fn count(home: &Home, sql: &str) -> i64 {
    Connection::open(&home.db).unwrap().query_row(sql, [], |row| row.get(0)).unwrap()
}

fn seq(home: &Home) -> Option<i64> {
    Locator { db: home.db.clone(), id: SESSION.to_owned() }.stamp()
}

/// The names of `trace` that ccm made up, each with another of its kind.
fn others(records: &[Value]) -> Vec<(String, String)> {
    let mut names = vec![("/sandbox/work".to_owned(), "/w/app one".to_owned()), ("%2Fsandbox%2Fwork".to_owned(), "%2Fw%2Fapp%20one".to_owned())];
    for (n, body) in records.iter().filter(|r| r["dir"] == "req" && r["method"] == "POST").map(|r| &r["body"]).enumerate() {
        if let Some(id) = body["id"].as_str() {
            names.push((id.to_owned(), format!("{}_0000000000{n:02}ZZZZZZZZZZZZZZ", &id[..3])));
        }
        if let Some(prompt) = body["metadata"]["ccm"]["prompt"].as_str() {
            names.push((format!("\"prompt\":\"{prompt}\""), format!("\"prompt\":\"5e55a000-0000-4000-8000-0000000000{n:02}\"")));
        }
    }
    names
}

/// Waits until the first `asks` requests are taken for the recorded ones.
fn took(service: &FakeService, asks: usize) {
    let end = Instant::now() + VERDICT;
    while !service.shared.state().play.took(asks) {
        assert!(Instant::now() < end, "request {asks} was not taken: {:?}", service.shared.state().broken);
        thread::sleep(Duration::from_millis(5));
    }
}
