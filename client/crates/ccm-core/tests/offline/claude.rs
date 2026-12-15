//! `ClaudeDriver`: the translator replaying sessions Claude Code recorded (`tests/fixtures/claude-wire/`, the corpus
//! `crates/core`'s renderer reads too), the wire builders against the lines those sessions wrote, and the driver over
//! `ccm-replay` playing them.

mod ccm_replay;
mod driver;
mod edges;
mod probe;
mod recordings;
mod requests;
mod retitle;
mod scripted;
mod tasks;
mod title;
mod turns;
mod wire;

use std::path::{Path, PathBuf};

use ccm_core::claude::{Fed, Translator};
use ccm_domain::SessionId;
use ccm_domain::backend::chat::ChatEvent;
use serde_json::Value;

/// One recorded session with its stdio lines in order and the session lines for checking what Claude saved.
pub struct Recording {
    pub name: String,
    pub args: Vec<String>,
    pub lines: Vec<(Pipe, String)>,
    file: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pipe {
    Stdin,
    Stdout,
    Stderr,
}

impl Recording {
    /// A capture in `scripts/record`'s format: a `meta` line, then one row per line of one stream.
    pub fn load(name: &str, path: &Path) -> Recording {
        let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let mut values = text.lines().filter(|l| !l.trim().is_empty()).map(parsed);
        let meta = values.next().and_then(|v| v.get("meta").cloned()).unwrap_or_else(|| panic!("{name}: no meta line"));
        let args = meta["args"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        let pipes = [("stdin", Pipe::Stdin), ("stdout", Pipe::Stdout), ("stderr", Pipe::Stderr)];
        let mut file = Vec::new();
        let lines = values
            .filter_map(|v| {
                if let Some(line) = v.get("file").and_then(Value::as_str) {
                    file.push(line.to_owned());
                    return None;
                }
                let found = pipes.into_iter().find_map(|(key, pipe)| v.get(key).and_then(Value::as_str).map(|l| (pipe, l.to_string())));
                Some(found.unwrap_or_else(|| panic!("{name}: a row of no stream: {v}")))
            })
            .collect();
        Recording { name: name.to_string(), args, lines, file }
    }

    pub fn stdout(&self) -> impl Iterator<Item = &str> {
        self.lines.iter().filter(|(p, _)| *p == Pipe::Stdout).map(|(_, l)| l.as_str())
    }

    pub fn stdin(&self) -> impl Iterator<Item = Value> + '_ {
        self.lines.iter().filter(|(p, _)| *p == Pipe::Stdin).map(|(_, l)| parsed(l))
    }

    /// The session id the recorder started Claude on.
    pub fn session(&self) -> SessionId {
        let at = self.args.iter().position(|a| a == "--session-id" || a == "--resume");
        let id = at.and_then(|i| self.args.get(i + 1)).unwrap_or_else(|| panic!("{}: no session id in {:?}", self.name, self.args));
        SessionId::new(id.as_str()).unwrap_or_else(|e| panic!("{}: {e}", self.name))
    }

    /// The uuid of the prompt the recorder sent with this text.
    pub fn prompt(&self, text: &str) -> String {
        let prompt = self.stdin().find(|v| v["type"] == "user" && v["message"]["content"] == text);
        let prompt = prompt.unwrap_or_else(|| panic!("{}: no prompt {text:?}", self.name));
        prompt["uuid"].as_str().unwrap_or_default().to_string()
    }

    /// Whether a host ran it: a hostless run (`regenerate-title`) has no session for a translator to follow.
    pub fn hosted(&self) -> bool {
        self.args.iter().any(|a| a == "--session-id" || a == "--resume")
    }
}

pub fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/claude-wire")
}

pub fn recording(name: &str) -> Recording {
    Recording::load(name, &fixtures().join(format!("{name}.jsonl")))
}

/// Every host's fixture, by name.
pub fn all_recordings() -> Vec<Recording> {
    let entries = std::fs::read_dir(fixtures()).unwrap_or_else(|e| panic!("fixtures: {e}"));
    let mut names: Vec<String> = entries.filter_map(|e| e.ok()?.file_name().to_str()?.strip_suffix(".jsonl").map(str::to_string)).collect();
    names.sort();
    assert!(names.len() >= 30, "the recordings are in tests/fixtures/claude-wire: {names:?}");
    names.iter().map(|n| recording(n)).filter(Recording::hosted).collect()
}

/// The recording replayed through a translator: its stdin noted as sent, each stdout line fed (the line's number as
/// its time), in recorded order.
pub fn replay(rec: &Recording) -> (Translator, Vec<Fed>) {
    let mut t = Translator::new(&rec.session(), None);
    let mut fed = Vec::new();
    for (i, (pipe, line)) in rec.lines.iter().enumerate() {
        match pipe {
            Pipe::Stdin => t.sent(line),
            Pipe::Stdout => fed.push(t.feed(line, i64::try_from(i).unwrap_or_default())),
            Pipe::Stderr => {}
        }
    }
    (t, fed)
}

pub fn events(rec: &Recording) -> Vec<ChatEvent> {
    replay(rec).1.into_iter().flat_map(|f| f.events).collect()
}

pub fn parsed(line: &str) -> Value {
    serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}"))
}

/// A short name per event, deltas and activity dropped, for asserting a turn's order.
pub fn shape(events: &[ChatEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| {
            Some(match e {
                ChatEvent::Phase { phase } => format!("phase:{phase:?}"),
                ChatEvent::Run { run } => format!("run:{run:?}"),
                ChatEvent::Prompt { stage, .. } => format!("prompt:{stage:?}"),
                ChatEvent::StreamStart { .. } => "stream".into(),
                ChatEvent::BlockStart { block, index, .. } => format!("start:{index}:{block:?}"),
                ChatEvent::BlockStop { index, .. } => format!("stop:{index}"),
                ChatEvent::Settled { index, .. } => format!("settled:{index}"),
                ChatEvent::ToolDone { is_error, .. } => format!("tool-done:{}", if *is_error { "error" } else { "ok" }),
                ChatEvent::Request { card } => format!("request:{:?}", card.source),
                ChatEvent::RequestCancelled { .. } => "request-cancelled".into(),
                ChatEvent::RequestSettled { ok, .. } => format!("request-settled:{ok}"),
                ChatEvent::CommandOutput { .. } => "output".into(),
                ChatEvent::TurnEnded { ok, interrupted, local, .. } => format!("ended:ok={ok},interrupted={interrupted},local={local}"),
                ChatEvent::Failure { failure } => format!("failure:{}", failure.kind),
                ChatEvent::Info { .. } => "info".into(),
                ChatEvent::Settings(_) => "settings".into(),
                ChatEvent::Refused { what, .. } => format!("refused:{what}"),
                ChatEvent::Delta { .. } | ChatEvent::ToolInput { .. } | ChatEvent::Activity { .. } => return None,
                other => format!("{other:?}"),
            })
        })
        .collect()
}
