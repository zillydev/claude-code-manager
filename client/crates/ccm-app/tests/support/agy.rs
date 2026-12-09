//! Agy sessions `ccm-replay` plays from an `agy-wire/` trace's first process, appending the rows agy writes into the
//! session's conversation database where the trace's output says it wrote them, so a new session lists, rekeyed to the
//! id agy minted, as a live one does.

use std::path::Path;

use ccm_core::testkit::{AgyStep, agy_appends};
use serde_json::Value;

use super::Replay;
use super::fixtures::FIXTURES;

/// The lines of one agy process, as `ccm-replay` plays them: `{"proc", "dir", "msg"}`, `out` what the client sent.
pub struct Trace(pub Vec<Value>);

/// One turn of a trace: its prompt's request id, the prompt's text, the reply's and whether a Stop ended it.
pub struct Turn {
    pub id: u64,
    pub prompt: String,
    pub reply: String,
    pub stopped: bool,
}

impl Trace {
    /// The first process of recorded trace `agy-wire/<name>.jsonl`.
    pub fn recorded(name: &str) -> Trace {
        let path = Path::new(FIXTURES).join(format!("agy-wire/{name}.jsonl"));
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let all: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{}: {e}", path.display()))).collect();
        let first = all.first().map(|v| v["proc"].clone()).unwrap_or_default();
        Trace(all.into_iter().filter(|v| v["proc"] == first).collect())
    }

    /// Whether line `at` is the client's `method`.
    pub fn sent(&self, at: usize, method: &str) -> bool {
        self.0[at]["dir"] == "out" && self.0[at]["msg"]["method"] == method
    }

    /// The indexes of the client's `session/prompt` lines.
    pub fn prompts(&self) -> Vec<usize> {
        (0..self.0.len()).filter(|&at| self.sent(at, "session/prompt")).collect()
    }

    /// The index of the answer to the request line `at` sent.
    pub fn answer(&self, at: usize) -> usize {
        let id = &self.0[at]["msg"]["id"];
        let answers = |j: &usize| self.0[*j]["dir"] == "in" && self.0[*j]["msg"]["id"] == *id && self.0[*j]["msg"].get("method").is_none();
        (at + 1..self.0.len()).find(answers).unwrap_or_else(|| panic!("no answer to request {id}"))
    }

    /// The session id agy minted: its `session/new` answer's.
    pub fn session(&self) -> String {
        let id = self.0.iter().find_map(|v| v["msg"]["result"]["sessionId"].as_str());
        id.unwrap_or_else(|| panic!("no session/new answer")).to_owned()
    }

    /// The turn the prompt at `at` starts: the reply is every message chunk before its answer.
    pub fn turn(&self, at: usize) -> Turn {
        let (prompt, end) = (&self.0[at]["msg"], self.answer(at));
        let updates = self.0[at..end].iter().map(|v| &v["msg"]["params"]["update"]);
        let chunks = updates.filter(|u| u["sessionUpdate"] == "agent_message_chunk");
        Turn {
            id: prompt["id"].as_u64().unwrap_or_else(|| panic!("a prompt's id: {prompt}")),
            prompt: prompt["params"]["prompt"][0]["text"].as_str().unwrap_or_default().to_owned(),
            reply: chunks.filter_map(|u| u["content"]["text"].as_str()).collect(),
            stopped: self.0[end]["msg"]["result"]["stopReason"] == "cancelled",
        }
    }

    /// Every Agy session's CLI in the run at `dir`, a new one included: this trace, written there, worked on in `cwd`,
    /// each of `appends`' steps copied into the session's conversation database before the output line holding its match.
    pub fn play(&self, dir: &Path, cwd: &Path, appends: &[(&[AgyStep], String)]) -> Replay {
        let path = dir.join("agy-trace.jsonl");
        let text: String = self.0.iter().map(|v| v.to_string() + "\n").collect();
        std::fs::write(&path, text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let batches: Vec<&[AgyStep]> = appends.iter().map(|(steps, _)| *steps).collect();
        let dbs = agy_appends(&dir.join("agy-appends"), &self.session(), cwd, &batches).unwrap_or_else(|e| panic!("{e}"));
        let flags: Vec<String> = dbs
            .iter()
            .zip(appends)
            .flat_map(|(db, (_, before))| ["--append".to_owned(), db.display().to_string(), "--before".to_owned(), before.clone()])
            .collect();
        Replay::new(&path.display().to_string()).flags(&flags.iter().map(String::as_str).collect::<Vec<_>>())
    }
}

/// What a turn's answer line holds that no other output line does: its request id, as `ccm-replay` writes it.
pub fn answering(turn: &Turn) -> String {
    format!("\"id\":{}", turn.id)
}
