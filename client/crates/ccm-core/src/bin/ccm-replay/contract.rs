//! `--strict`: the trace as a contract. Each live stdin line must be the trace's next recorded input, the same JSON
//! once the ids the client mints are bound one to one: its request ids, and the prompt ids it makes (`MINTED`). Every
//! other id (`REFERENCES`: a thread, turn, session or request the CLI named, or one the client knows beforehand, such
//! as a thread it resumes or archives) must be the one the replay showed the client: the recorded value, or the live
//! value bound to it when it is one the client minted. Claude's session is bound to the `--session-id` it was started
//! on. Only `initialize`'s `params.clientInfo` (the client's own name and version) may differ from the recording. A
//! violation is written to the report and stderr and ends the replay with `VIOLATED`; a trace played to its end with
//! stdin then closing cleanly writes `kept`.

use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

use super::Wire;

/// The exit status of a replay the client broke the contract of.
pub const VIOLATED: i32 = 3;

/// Keys whose value is an id the client mints: a prompt's.
const MINTED: [&str; 2] = ["uuid", "clientUserMessageId"];

/// Keys whose value is an id the client is told or knows: it must echo the one it was shown.
const REFERENCES: [&str; 16] = [
    "id",
    "request_id",
    "requestId",
    "session_id",
    "sessionId",
    "threadId",
    "turnId",
    "itemId",
    "callId",
    "queuedSubmissionId",
    "lastTurnId",
    "message_uuid",
    "toolCallId",
    "tool_use_id",
    "parent_tool_use_id",
    "toolUseID",
];

/// What an id slot holds: a request id the client numbers, another id it mints, or an id it must echo.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Slot {
    Request,
    Minted,
    Reference,
}

/// A binding a matched line adds: the client's request ids and its minted ids are separate counters.
type Pair = (Slot, String, String);

/// The client's own ids, recorded to live, one to one.
#[derive(Default)]
pub struct Binds {
    recorded: HashMap<(Slot, String), String>,
    live: HashMap<(Slot, String), String>,
}

impl Binds {
    /// Binds a recorded id to the live one the client was given rather than minted: Claude's session, from
    /// `--session-id`.
    pub fn given(&mut self, recorded: &str, live: &str) {
        self.commit(vec![(Slot::Minted, Value::from(recorded).to_string(), Value::from(live).to_string())]);
    }

    /// Whether `live`, read from the client, is the recorded input `rec`; on a match the ids it minted are bound.
    pub fn take(&mut self, wire: Wire, rec: &Value, live: &Value) -> Result<(), String> {
        let pairs = self.check(wire, rec, live)?;
        self.commit(pairs);
        Ok(())
    }

    /// Whether `take` would match, binding nothing.
    pub fn fits(&self, wire: Wire, rec: &Value, live: &Value) -> bool {
        self.check(wire, rec, live).is_ok()
    }

    fn check(&self, wire: Wire, rec: &Value, live: &Value) -> Result<Vec<Pair>, String> {
        let mut pairs = Vec::new();
        let line = Line { top: top_slot(wire, rec), initialize: rec["method"] == "initialize" };
        self.compare(&line, rec, live, "", None, &mut pairs)?;
        Ok(pairs)
    }

    fn commit(&mut self, pairs: Vec<Pair>) {
        for (slot, r, l) in pairs {
            self.recorded.insert((slot, r.clone()), l.clone());
            self.live.insert((slot, l), r);
        }
    }

    fn compare(&self, line: &Line, rec: &Value, live: &Value, at: &str, key: Option<&str>, pairs: &mut Vec<Pair>) -> Result<(), String> {
        if let Some(slot) = line.slot(at, key) {
            return self.bind(slot, rec, live, at, pairs);
        }
        match (rec, live) {
            (Value::Object(r), Value::Object(l)) => {
                let keys = r.keys().chain(l.keys().filter(|k| !r.contains_key(*k)));
                for k in keys.filter(|k| !(line.initialize && at == "/params" && k.as_str() == "clientInfo")) {
                    let path = format!("{at}/{k}");
                    match (r.get(k), l.get(k)) {
                        (Some(rv), Some(lv)) => self.compare(line, rv, lv, &path, Some(k), pairs)?,
                        (Some(rv), None) => return Err(format!("at {path}: expected {rv}, got nothing")),
                        (None, Some(lv)) => return Err(format!("at {path}: expected nothing, got {lv}")),
                        (None, None) => {}
                    }
                }
                Ok(())
            }
            (Value::Array(r), Value::Array(l)) if r.len() == l.len() => {
                r.iter().zip(l).enumerate().try_for_each(|(n, (rv, lv))| self.compare(line, rv, lv, &format!("{at}/{n}"), None, pairs))
            }
            _ if rec == live => Ok(()),
            _ => Err(format!("at {}: expected {rec}, got {live}", if at.is_empty() { "/" } else { at })),
        }
    }

    fn bind(&self, slot: Slot, rec: &Value, live: &Value, at: &str, pairs: &mut Vec<Pair>) -> Result<(), String> {
        // Only a string or a number is an id: whatever else stands in an id's place (Claude's `"parent_tool_use_id":
        // null`) is compared as written.
        if !is_id(rec) {
            return if rec == live { Ok(()) } else { Err(format!("at {at}: expected {rec}, got {live}")) };
        }
        let (r, l) = (rec.to_string(), live.to_string());
        let pending = |of: &dyn Fn(&Pair) -> bool| pairs.iter().find(|p| of(p)).cloned();
        if slot == Slot::Reference {
            // What the replay showed the client: a minted id as the client minted it, any other as recorded.
            let minted = self.recorded.get(&(Slot::Minted, r.clone())).cloned();
            let shown = minted.or_else(|| pending(&|p| p.0 == Slot::Minted && p.1 == r).map(|p| p.2)).unwrap_or(r);
            return if shown == l { Ok(()) } else { Err(format!("at {at}: expected {shown}, got {l}")) };
        }
        let bound = self.recorded.get(&(slot, r.clone())).cloned().or_else(|| pending(&|p| p.0 == slot && p.1 == r).map(|p| p.2));
        if let Some(want) = bound {
            return if want == l { Ok(()) } else { Err(format!("at {at}: expected {want} (recorded {r}), got {l}")) };
        }
        let taken = self.live.get(&(slot, l.clone())).cloned().or_else(|| pending(&|p| p.0 == slot && p.2 == l).map(|p| p.1));
        if let Some(other) = taken {
            return Err(format!("at {at}: {l} already stands for recorded {other}, not {r}"));
        }
        if std::mem::discriminant(rec) != std::mem::discriminant(live) {
            return Err(format!("at {at}: expected an id like {rec}, got {live}"));
        }
        pairs.push((slot, r, l));
        Ok(())
    }
}

/// What a recorded input says of its own slots: where its top-level id is and what it holds, and whether the line
/// is `initialize`.
struct Line {
    top: Option<(&'static str, Slot)>,
    initialize: bool,
}

impl Line {
    /// The slot at pointer `at` (under `key`), if it holds an id.
    fn slot(&self, at: &str, key: Option<&str>) -> Option<Slot> {
        match self.top {
            Some((pointer, slot)) if pointer == at => Some(slot),
            _ => {
                key.and_then(|k| if MINTED.contains(&k) { Some(Slot::Minted) } else { REFERENCES.contains(&k).then_some(Slot::Reference) })
            }
        }
    }
}

fn is_id(v: &Value) -> bool {
    v.is_string() || v.is_number()
}

/// The top-level id of a client line: a request's, which the client numbers, or an answer's, which echoes the id of
/// the CLI's request as the replay wrote it.
fn top_slot(wire: Wire, v: &Value) -> Option<(&'static str, Slot)> {
    wire.request_at(v).map(|at| (at, Slot::Request)).or_else(|| wire.answer_at(v).map(|at| (at, Slot::Reference)))
}

static REPORT: OnceLock<Option<PathBuf>> = OnceLock::new();
/// The live lines read so far.
static READ: AtomicUsize = AtomicUsize::new(0);

/// Turns strict mode on, writing to `report`.
pub fn start(report: Option<PathBuf>) {
    REPORT.get_or_init(|| report);
}

pub fn strict() -> bool {
    REPORT.get().is_some_and(Option::is_some)
}

/// Counts one live line read; its number.
pub fn read() -> usize {
    READ.fetch_add(1, Ordering::SeqCst) + 1
}

/// Writes `line` to the report, when strict. A report that cannot be written ends the replay with status 2: a verdict
/// nobody can read is no verdict.
pub fn note(line: &str) {
    let Some(Some(path)) = REPORT.get() else { return };
    let written = std::fs::OpenOptions::new().create(true).append(true).open(path).and_then(|mut f| writeln!(f, "{line}"));
    if let Err(e) = written {
        eprintln!("ccm-replay: --strict {}: {e}", path.display());
        std::process::exit(2);
    }
}

pub fn violation(why: &str) -> ! {
    note(&format!("violation: {why}"));
    eprintln!("ccm-replay: strict: {why}");
    std::process::exit(VIOLATED);
}

/// Stdin closed while the replay waits at a hold: the trace was never played to its end, so a strict replay was not
/// kept.
pub fn closed_at_hold() -> ! {
    if strict() {
        violation(&format!("stdin closed at a hold after {} lines, before the trace's end", READ.load(Ordering::SeqCst)));
    }
    std::process::exit(0);
}
