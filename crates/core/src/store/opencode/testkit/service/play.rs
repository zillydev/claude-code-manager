//! A recording played back: what the service said, where it said it between ccm's requests, and the rows it had stored by
//! then.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use rusqlite::types::Value as Sql;
use rusqlite::{params, params_from_iter};
use serde_json::{json, Map, Value};

use super::super::http::Asked;
use super::super::Store;
use super::contract::{split, Ask, Binds, Kind};
use super::times::{now_ms, Times};
use super::{Shared, END};

/// The tables a recording holds rows of, each with the columns that name a row and the session it is of.
pub(super) const TABLES: [(&str, &[&str]); 4] = [
    ("project", &["id"]),
    ("session_v2", &["id"]),
    ("session_message", &["id", "session_id"]),
    ("session_part", &["message_id", "session_id", "ordinal"]),
];

/// Where a recording puts the service's own folders, the one its session works in, and all else of the sandbox.
pub(super) const HOME: &str = "/sandbox/oc";
pub(super) const FOLDER: &str = "/sandbox/work";
pub(super) const SANDBOX: &str = "/sandbox";

/// What a driver asks again and again until the answer pleases it.
const PLUGINS: &str = "/api/plugin";

/// What a driver reads of a folder: the plugins until they are there, then the others, each again when it hears of a change.
const LISTS: [&str; 7] = [PLUGINS, "/api/agent", "/api/model", "/api/model/default", "/api/provider", "/api/command", "/api/skill"];

/// How long after its last answer a driver looks at a session it hears nothing of: ccm waits a second.
pub(super) const LOOKS: Duration = Duration::from_millis(900);

/// A recording: a JSON object a line, its kind in `dir` and when it was noted in `t`, in epoch milliseconds. `ui` says what
/// a person did.
pub(super) struct Trace {
    /// The first line's `t`.
    began: Option<i64>,
    /// What was there when it began.
    stored: Vec<Row>,
    steps: Vec<Step>,
    asks: Vec<Ask>,
    /// The answers to `LISTS`, in their order.
    lists: Vec<Listed>,
    text: String,
}

/// What one of `LISTS` was, for whoever asks once the first `after` requests came.
struct Listed {
    after: usize,
    ask: Ask,
    status: u16,
    body: Value,
}

/// What happened, and the rows stored just before it.
struct Step {
    rows: Vec<Row>,
    act: Act,
}

enum Act {
    /// By its place among the requests.
    Ask(usize),
    Answer { ask: usize, status: u16, body: Value },
    /// A read of what a command printed, from this byte on. A driver makes them by the clock, so none is waited for.
    Printed { shell: String, from: usize, text: String },
    Event(Value),
    /// A client opened an event stream, on this run of the service.
    Up(u64),
    /// Every stream ended.
    Eof { stopped: bool },
    End,
}

/// The columns of a stored row that changed (`row`), and those that name it; or a row that went (`gone`).
struct Row {
    table: &'static str,
    names: &'static [&'static str],
    columns: Map<String, Value>,
    gone: bool,
}

impl Trace {
    /// Reads `path`. A line of no known kind, or without what its kind needs, is refused, never played.
    pub fn read(path: &Path) -> io::Result<Trace> {
        let text = std::fs::read_to_string(path)?;
        let mut trace = Trace { began: None, stored: Vec::new(), steps: Vec::new(), asks: Vec::new(), lists: Vec::new(), text: String::new() };
        let mut rows = Vec::new();
        let mut asked: BTreeMap<u64, Asking> = BTreeMap::new();
        for (at, line) in text.lines().enumerate() {
            let act = trace.act(line, &mut rows, &mut asked);
            match act.map_err(|why| io::Error::new(io::ErrorKind::InvalidData, format!("{}:{}: {why}", path.display(), at + 1)))? {
                Some(act) => trace.steps.push(Step { rows: std::mem::take(&mut rows), act }),
                None => continue,
            }
        }
        trace.steps.push(Step { rows, act: Act::End });
        trace.stored = std::mem::take(&mut trace.steps[0].rows);
        trace.text = text;
        Ok(trace)
    }

    fn act(&mut self, line: &str, rows: &mut Vec<Row>, asked: &mut BTreeMap<u64, Asking>) -> Result<Option<Act>, String> {
        let record: Value = serde_json::from_str(line).map_err(|e| e.to_string())?;
        let text = |key: &str| record[key].as_str().map(str::to_owned).ok_or_else(|| format!("it has no {key}"));
        let number = |key: &str| record[key].as_u64().ok_or_else(|| format!("it has no {key}"));
        self.began = self.began.or(record["t"].as_i64());
        Ok(Some(match text("dir")?.as_str() {
            "ui" => return Ok(None),
            "row" => {
                rows.push(Row::read(&record)?);
                return Ok(None);
            }
            "req" => {
                let ask = Ask { method: text("method")?, path: text("path")?, body: record["body"].clone() };
                if let Some((shell, from, _)) = output(&ask) {
                    asked.insert(number("n")?, Asking::Output(shell, from));
                    return Ok(None);
                }
                let (at, again) = (self.asks.len(), self.reads_again(&ask));
                asked.insert(number("n")?, Asking::Whole { at, ask: ask.clone(), again });
                if again {
                    return Ok(None);
                }
                self.asks.push(ask);
                Act::Ask(at)
            }
            "res" => {
                let asking = asked.remove(&number("n")?).ok_or("it answers no request")?;
                let (status, body) = (u16::try_from(number("status")?).map_err(|e| e.to_string())?, record["body"].clone());
                match asking {
                    Asking::Output(shell, from) => Act::Printed { shell, from, text: body["data"]["output"].as_str().unwrap_or_default().to_owned() },
                    Asking::Whole { at, ask, again } => {
                        if LISTS.contains(&split(&ask.path).0) {
                            self.lists.push(Listed { after: at, ask, status, body: body.clone() });
                        }
                        if again {
                            return Ok(None);
                        }
                        Act::Answer { ask: at, status, body }
                    }
                }
            }
            // Each stream gets one of its own.
            "event" if record["event"]["type"] == "server.connected" => return Ok(None),
            "event" if record["event"].is_object() => Act::Event(record["event"].clone()),
            "up" => Act::Up(number("run")?),
            "eof" => Act::Eof { stopped: record["stopped"] == true },
            other => return Err(format!("{other:?} is no kind of record, or lacks what makes it one")),
        }))
    }

    /// Whether `ask` reads a list again since its folder's plugins were waited for: because of an event, which goes by another
    /// connection than the answers, so that ccm may hear it before or after what it had asked when this was recorded.
    fn reads_again(&self, ask: &Ask) -> bool {
        let route = split(&ask.path).0;
        let waits = ask.path.replacen(route, PLUGINS, 1);
        LISTS.contains(&route) && self.asks.iter().rev().take_while(|before| before.path != waits).any(|before| before == ask)
    }

    /// The last answer to a read of the list that `live` reads of `folder`, as that one's.
    fn lists_in(&self, folder: &str, live: &Ask) -> Option<(u16, Value)> {
        let (route, query) = split(&live.path);
        let reads = live.method == "GET" && query == [("location[directory]".to_owned(), folder.to_owned())];
        let last = self.lists.iter().rev().find(|list| reads && split(&list.ask.path).0 == route)?;
        let mut body = last.body.clone();
        body["location"]["directory"] = json!(folder);
        Some((last.status, body))
    }

    /// Whether an event from step `at` on holds `text`.
    pub fn tells(&self, at: usize, text: &str, binds: &Binds) -> bool {
        self.steps.iter().skip(at).any(|step| matches!(&step.act, Act::Event(event) if holds(event, text, binds)))
    }

    /// Whether the streams end at step `at` or later.
    pub fn ends(&self, at: usize) -> bool {
        self.steps.iter().skip(at).any(|step| matches!(step.act, Act::Eof { .. }))
    }

    /// What step `at` waits for, for whoever finds it still waiting.
    pub fn waits_for(&self, at: usize) -> String {
        match self.steps.get(at).map(|step| &step.act) {
            Some(Act::Ask(ask)) => format!("{} never came", self.asks[*ask].line()),
            Some(Act::Up(_)) => "nobody opened the event stream".to_owned(),
            Some(Act::Event(event)) => format!("{} is held", event["type"]),
            Some(Act::Eof { .. }) => "the end of the streams is held".to_owned(),
            _ => "it is not at its end".to_owned(),
        }
    }

    /// The steps before request `ask` comes, which are all where there is none.
    fn before(&self, ask: usize) -> impl Iterator<Item = &Step> {
        self.steps.iter().take_while(move |step| !matches!(step.act, Act::Ask(at) if at == ask))
    }

    /// Whether request `ask` was answered, and before request `next` came.
    fn answers(&self, ask: usize, next: usize) -> bool {
        self.before(next).any(|step| matches!(step.act, Act::Answer { ask: of, .. } if of == ask))
    }

    fn run_after(&self, at: usize) -> Option<u64> {
        self.steps.iter().skip(at).find_map(|step| if let Act::Up(run) = step.act { Some(run) } else { None })
    }
}

impl Step {
    /// All that it tells.
    fn values(&self) -> impl Iterator<Item = &Value> {
        let said = match &self.act {
            Act::Answer { body, .. } => Some(body),
            Act::Event(event) => Some(event),
            _ => None,
        };
        self.rows.iter().flat_map(|row| row.columns.values()).chain(said)
    }
}

enum Asking {
    Output(String, usize),
    /// The request at `at`. One that reads a list `again` is not waited for, and `at` is how many came before it.
    Whole { at: usize, ask: Ask, again: bool },
}

/// Whether `event` holds `text` as recorded or as ccm hears it.
fn holds(event: &Value, text: &str, binds: &Binds) -> bool {
    event.to_string().contains(text) || binds.live(event).to_string().contains(text)
}

/// The shell, the first byte and the folder of a request for what a command printed.
fn output(ask: &Ask) -> Option<(String, usize, String)> {
    let (route, query) = split(&ask.path);
    let shell = route.strip_prefix("/api/shell/")?.strip_suffix("/output")?;
    let of = |key: &str| query.iter().find(|(k, _)| k == key).map(|(_, value)| value.clone());
    (ask.method == "GET").then(|| (shell.to_owned(), of("cursor").and_then(|c| c.parse().ok()).unwrap_or(0), of("location[directory]").unwrap_or_default()))
}

/// The session of a request that is part of a look at it, and which of the look's reads it is: the inbox, the messages, the
/// session itself.
fn look(ask: &Ask) -> Option<(&str, usize)> {
    let route = split(&ask.path).0.strip_prefix("/api/session/").filter(|route| ask.method == "GET" && route.starts_with("ses_"))?;
    match route.split_once('/') {
        Some((session, "inbox")) => Some((session, 0)),
        Some((session, "message")) => Some((session, 1)),
        Some(_) => None,
        None => Some((route, 2)),
    }
}

/// How far the playing came.
#[derive(Default)]
pub(super) struct Playing {
    pub binds: Binds,
    /// The step that is being played.
    pub at: usize,
    pub done: bool,
    /// The next request to come, by its place among them.
    next: usize,
    /// Requests that came and wait for their recorded answer.
    open: BTreeMap<usize, Asked>,
    /// What each command had printed by now.
    printed: BTreeMap<String, String>,
    /// When a client last had an answer or its stream.
    pub answered: Option<Instant>,
    /// The read that comes next of a look that is put off; 0 for none.
    look: usize,
}

/// Plays `trace`, writing its rows through `store`, until its end or the service's.
pub(super) fn play(shared: &Shared, trace: &Trace, store: &Store) {
    let steps = trace.steps.iter().enumerate();
    if steps.map_while(|(at, step)| step_done(shared, trace, store, at, step)).count() == trace.steps.len() {
        shared.update(|state| state.play.done = true);
    }
}

fn step_done(shared: &Shared, trace: &Trace, store: &Store, at: usize, step: &Step) -> Option<()> {
    shared.update(|state| state.play.at = at);
    if let Act::Event(event) = &step.act {
        shared.pass(|text, state| holds(event, text, &state.play.binds))?;
    }
    let binds = shared.wait(|state| {
        state.play.binds.times.tell(step.values(), now_ms());
        Some(state.play.binds.clone())
    })?;
    write(store, &step.rows, &binds, &step.act).unwrap_or_else(|e| shared.broke(&format!("a recorded row did not go in: {e}")));
    match &step.act {
        Act::Ask(ask) => shared.wait(|state| (state.play.next > *ask).then_some(()))?,
        Act::Answer { ask, status, body } => {
            let body = binds.live(body);
            let open = shared.update(|state| {
                state.play.answered = Some(Instant::now());
                state.play.open.remove(ask)
            });
            if let Some(asked) = open {
                // An event on the heels of it would else be heard first, as it goes by another connection.
                asked.answer_and_wait(*status, &body);
            }
        }
        Act::Printed { shell, from, text } => shared.update(|state| {
            let printed = state.play.printed.entry(shell.clone()).or_default();
            printed.truncate(*from);
            printed.push_str(text);
        }),
        Act::Event(event) => shared.update(|state| state.send(&binds.live(event).to_string())),
        Act::Up(_) => shared.wait(|state| {
            state.opened = state.opened.checked_sub(1)?;
            Some(())
        })?,
        Act::Eof { stopped } => {
            shared.pass(|text, _| text == END)?;
            let extra = shared.state().unrecorded_streams();
            if let Some(why) = extra {
                shared.broke(&why);
                return None;
            }
            // Before the streams end, since a client reads the state file next.
            match trace.run_after(at) {
                Some(run) if run != shared.state().run => shared.go_down(run, *stopped),
                None if *stopped => {
                    shared.stop();
                    return None;
                }
                _ => {}
            }
            shared.update(|state| {
                state.end_streams();
                // Only a service that died leaves a request without an answer.
                state.play.open.retain(|ask, _| trace.answers(*ask, trace.asks.len()));
            });
        }
        Act::End => {}
    }
    Some(())
}

/// Answers `asked` when it is the recorded request due, or one that may come at any time; else the contract is broken.
pub(super) fn asked(shared: &Shared, trace: &Trace, asked: Asked) {
    let body = if asked.body.is_empty() { Ok(Value::Null) } else { serde_json::from_slice(&asked.body) };
    let live = Ask { method: asked.method.clone(), path: asked.path.clone(), body: body.unwrap_or_else(|e| json!(format!("no JSON: {e}"))) };
    let mut state = shared.state();
    if let Some(why) = state.broken.clone() {
        drop(state);
        return refuse(asked, &why);
    }
    if let Some((status, body)) = state.browsed.as_deref().and_then(|folder| trace.lists_in(folder, &live)) {
        drop(state);
        return asked.answer_json(status, &body);
    }
    let play = &mut state.play;
    match play.take(trace, &live) {
        Ok(None) => {
            play.open.insert(play.next, asked);
            play.next += 1;
            drop(state);
            shared.changed.notify_all();
        }
        Ok(Some((status, body))) => {
            drop(state);
            asked.answer_json(status, &body);
        }
        Err(why) => {
            drop(state);
            shared.broke(&why);
            refuse(asked, &why);
        }
    }
}

pub(super) fn refuse(asked: Asked, why: &str) {
    asked.answer_json(500, &json!({ "_tag": "FakeService", "message": format!("not what was recorded: {why}") }));
}

impl Playing {
    /// Stores what was there when the recording began, whose folders lie in `home` as they lay in the recorder's sandbox: a
    /// test that goes on with a session reads it before it asks the service anything.
    pub fn begin(&mut self, trace: &Trace, store: &Store, home: &Path) -> Result<(), String> {
        self.binds.times = trace.began.map(|began| Times::new(began, now_ms())).unwrap_or_default();
        self.binds.bind(Kind::Folder, HOME, &home.display().to_string())?;
        for folder in trace.stored.iter().filter_map(Row::folder) {
            let within = Path::new(folder).strip_prefix(SANDBOX);
            let Some(within) = within.ok().filter(|_| !Path::new(folder).starts_with(HOME)) else { continue };
            let own = home.join(within);
            std::fs::create_dir_all(&own).map_err(|e| format!("{}: {e}", own.display()))?;
            self.binds.bind(Kind::Folder, folder, &own.display().to_string())?;
        }
        write(store, &trace.stored, &self.binds, &Act::End).map_err(|e| format!("a recorded row did not go in: {e}"))
    }

    /// The requests that wait for an answer, which none gets any more.
    pub fn leave(&mut self) -> impl Iterator<Item = Asked> + use<> {
        std::mem::take(&mut self.open).into_values()
    }

    /// Takes `live` as the recorded request that is due, or gives its answer where it may come at any time.
    fn take(&mut self, trace: &Trace, live: &Ask) -> Result<Option<(u16, Value)>, String> {
        if let Some(answer) = self.printed(trace, live) {
            return Ok(Some((200, answer)));
        }
        if self.puts_off(trace, live) {
            self.answered = Some(Instant::now());
            return Ok(Some((503, json!({ "_tag": "FakeService", "message": "nothing more is said yet" }))));
        }
        // A driver that does not wait has its calls arrive in any order.
        if let Some(open) = self.open.keys().find(|open| trace.answers(**open, self.next)) {
            return Err(format!("{} came before the answer to {}", live.line(), trace.asks[*open].line()));
        }
        let taken = match trace.asks.get(self.next) {
            Some(due) => self.binds.take(due, live),
            None => Err(format!("{} comes after the recording's end", live.line())),
        };
        match taken {
            Ok(()) => Ok(None),
            Err(why) => self.listed(trace, live).map(Some).ok_or(why),
        }
    }

    /// The last answer the recording has by now to `live`, one of `LISTS` that is asked for again.
    fn listed(&self, trace: &Trace, live: &Ask) -> Option<(u16, Value)> {
        let mut told = trace.lists.iter().rev().filter(|list| list.after <= self.next);
        let last = told.find(|list| self.binds.clone().take(&list.ask, live).is_ok())?;
        Some((last.status, self.binds.live(&last.body)))
    }

    /// Whether `live` is of a look the recorder did not make: a test or a slow machine holds up what it heard instead. ccm
    /// takes the 503 for no answer and looks again a second later, where any other could tell it what is held.
    fn puts_off(&mut self, trace: &Trace, live: &Ask) -> bool {
        let Some((session, read)) = look(live) else { return false };
        let off = if read == 0 {
            let known = self.binds.has(Kind::Session, session) || trace.text.contains(session);
            let due = trace.asks.get(self.next).is_some_and(|due| self.binds.clone().take(due, live).is_ok());
            // One that is due on a later stream alone is of the resync there.
            let due = due && !trace.before(self.next).skip(self.at).any(|step| matches!(step.act, Act::Up(_)));
            known && !due && self.answered.is_some_and(|at| at.elapsed() >= LOOKS)
        } else {
            read == self.look
        };
        if off || read == 0 {
            self.look = if off { (read + 1) % 3 } else { 0 };
        }
        off
    }

    /// Whether the first `asks` recorded requests came.
    #[cfg(test)]
    pub fn took(&self, asks: usize) -> bool {
        self.next >= asks
    }

    /// The answer to `live` when it reads what a command of the recording printed.
    fn printed(&self, trace: &Trace, live: &Ask) -> Option<Value> {
        let (shell, from, folder) = output(live)?;
        if !trace.text.contains(&format!("\"{shell}\"")) || !self.binds.has(Kind::Folder, &folder) {
            return None;
        }
        let printed = self.printed.get(&shell).map_or("", String::as_str);
        let (new, all) = (printed.get(from..).unwrap_or_default(), printed.len());
        Some(json!({ "location": { "directory": folder }, "data": { "output": new, "cursor": all, "size": all, "truncated": false } }))
    }
}

impl Row {
    fn read(record: &Value) -> Result<Row, String> {
        let table = TABLES.iter().find(|(table, _)| record["table"] == *table).ok_or("it names no table that is played")?;
        let gone = record["gone"].is_object();
        let columns = record[if gone { "gone" } else { "row" }].as_object().ok_or("it has no row")?.clone();
        if let Some(name) = table.1.iter().find(|name| columns.get(**name).is_none()) {
            return Err(format!("its row has no {name}"));
        }
        Ok(Row { table: table.0, names: table.1, columns, gone })
    }

    fn write(&self, conn: &rusqlite::Connection, binds: &Binds) -> rusqlite::Result<()> {
        let value = |name: &str| sql(&binds.live(&self.columns[name]));
        let named = |from: usize| self.names.iter().enumerate().map(|(n, name)| format!("{name} = ?{}", from + n + 1)).collect::<Vec<_>>().join(" and ");
        let key = self.names.iter().map(|name| value(name));
        if self.gone {
            return conn.execute(&format!("delete from {} where {}", self.table, named(0)), params_from_iter(key)).map(|_| ());
        }
        let columns: Vec<&str> = self.columns.keys().map(String::as_str).collect();
        let values: Vec<Sql> = columns.iter().map(|name| value(name)).collect();
        let set: Vec<String> = columns.iter().enumerate().map(|(n, name)| format!("{name} = ?{}", n + 1)).collect();
        let update = format!("update {} set {} where {}", self.table, set.join(", "), named(columns.len()));
        // Not `replace`, which deletes the old row and with it all that refers to it.
        if conn.execute(&update, params_from_iter(values.iter().cloned().chain(key)))? == 0 {
            let places = vec!["?"; columns.len()].join(", ");
            conn.execute(&format!("insert into {} ({}) values ({places})", self.table, columns.join(", ")), params_from_iter(values))?;
        }
        Ok(())
    }

    /// The folder a session or a project is in.
    fn folder(&self) -> Option<&str> {
        ["directory", "worktree"].iter().find_map(|name| self.columns.get(*name)?.as_str())
    }

    /// The session it is of, and the number it gave it.
    fn session(&self, binds: &Binds) -> Option<(String, i64)> {
        let name = match self.table {
            "project" => return None,
            "session_v2" => "id",
            _ => "session_id",
        };
        Some((binds.live(&self.columns[name]).as_str()?.to_owned(), self.columns.get("seq").and_then(Value::as_i64).unwrap_or(0)))
    }
}

/// An object or an array is stored as its text.
fn sql(value: &Value) -> Sql {
    match value {
        Value::Null => Sql::Null,
        Value::Bool(yes) => Sql::Integer(i64::from(*yes)),
        Value::Number(n) => n.as_i64().map_or_else(|| Sql::Real(n.as_f64().unwrap_or_default()), Sql::Integer),
        Value::String(text) => Sql::Text(text.clone()),
        other => Sql::Text(other.to_string()),
    }
}

/// Stores `rows` at once, and with them the new number of each session they are of: a window reads a session again only
/// when that moved.
fn write(store: &Store, rows: &[Row], binds: &Binds, act: &Act) -> rusqlite::Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let tx = store.writer.unchecked_transaction()?;
    let mut moved: BTreeMap<String, i64> = BTreeMap::new();
    for row in rows {
        row.write(&tx, binds)?;
        if let Some((session, seq)) = row.session(binds) {
            let newest = moved.entry(session).or_default();
            *newest = seq.max(*newest);
        }
    }
    if let Act::Event(event) = act {
        let durable = binds.live(&event["durable"]);
        if let Some(newest) = durable["aggregateID"].as_str().and_then(|session| moved.get_mut(session)) {
            *newest = durable["seq"].as_i64().unwrap_or(0).max(*newest);
        }
    }
    for (session, seq) in moved {
        let bump = "insert into event_sequence (aggregate_id, seq) values (?1, ?2)
            on conflict (aggregate_id) do update set seq = max(seq + 1, excluded.seq)";
        tx.execute(bump, params![session, seq])?;
    }
    tx.commit()
}
