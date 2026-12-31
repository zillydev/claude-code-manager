//! Read-only views of a session for agents: addressable turns and tool calls,
//! token-budgeted text, search over the rendered conversation, and chunk plans.

pub mod about;
pub mod address;
pub mod board;
mod child;
pub mod chunk;
mod collapse;
pub mod family;
pub mod fanout;
pub mod find;
mod kind;
pub mod marks;
mod models;
mod paging;
pub mod sections;
pub mod stats;
pub mod tool;
mod touch;
mod text;
pub mod tree;
pub mod view;
pub mod workflow;

pub use kind::{DocKind, Kind, Origin, Section};
pub use text::{chars_for, fmt_tok, one_line, tok, tokens};
pub use tool::{answer_text, call_path, call_summary, input_text, op, Op};

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Result};
use chrono::{DateTime, Utc};
use serde_json::Value;

use super::display;
use super::event::Event;
use super::render::{render_session, RenderedBlock, RenderedSession, RenderedTurn};
use super::Session;
use crate::store::agy::transcript::{Loaded, Reading};
use crate::store::recorded::read_recorded;
use crate::store::{paths, Provider};

#[derive(Debug, Clone)]
pub struct CallResult {
    pub text: String,
    pub is_error: bool,
    pub images: usize,
}

#[derive(Debug, Clone)]
pub struct Call {
    /// 1-based position among the turn's calls: the `k` of a `<turn>.<k>` address.
    pub k: usize,
    /// The API's tool-use id, which ties the call to its result line; empty for a `!` command or a task notice.
    pub id: String,
    pub name: String,
    pub input: Value,
    pub result: Option<CallResult>,
}

#[derive(Debug, Clone)]
pub enum Part {
    Text(String),
    /// A summary of the model's reasoning, shown only at full detail.
    Note(String),
    Call(Call),
    Image,
}

#[derive(Debug, Clone)]
pub struct Turn {
    /// 1-based ordinal across every segment.
    pub n: usize,
    /// Shortest prefix of the head uuid (8 or more hex digits) that names only this turn; empty when the turn has no uuid.
    pub id: String,
    pub uuids: Vec<String>,
    /// 1-based conversation tree; a compaction starts the next one.
    pub segment: usize,
    pub kind: Kind,
    pub ts: Option<DateTime<Utc>>,
    pub parts: Vec<Part>,
}

impl Turn {
    pub fn calls(&self) -> impl Iterator<Item = &Call> {
        self.parts.iter().filter_map(|p| match p {
            Part::Call(c) => Some(c),
            _ => None,
        })
    }

    pub fn call_count(&self) -> usize {
        self.calls().count()
    }

    /// The turn's text parts joined, without tool calls.
    pub fn prose(&self) -> String {
        let texts: Vec<&str> = self
            .parts
            .iter()
            .filter_map(|p| match p {
                Part::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        texts.join("\n")
    }

    /// How this turn is written in an address: its id, or its ordinal when it has none.
    pub fn addr(&self) -> String {
        if self.id.is_empty() {
            self.n.to_string()
        } else {
            self.id.clone()
        }
    }
}

/// A turn, or one tool call inside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Addr {
    /// Index into [`Doc::turns`].
    pub turn: usize,
    pub call: Option<usize>,
}

/// Parts `lo..hi` of one turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slice {
    pub turn: usize,
    pub lo: usize,
    pub hi: usize,
}

/// The smallest piece output is cut at: one tool call with the text leading up to it, or a
/// whole turn that has no calls. Text after a turn's last call belongs to that call's unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unit {
    pub turn: usize,
    pub lo: usize,
    pub hi: usize,
    pub call: Option<usize>,
}

/// What a [`Doc`] holds that its rendered session does not.
#[derive(Debug, Clone)]
pub struct DocMeta {
    pub path: PathBuf,
    pub file_bytes: u64,
    /// Uuids of the turns a compaction wrote as its recap.
    pub recaps: HashSet<String>,
    /// Messages on branches the session rewound away from.
    pub abandoned: usize,
}

/// How long an agent's title, cut from its first prompt, runs.
const TITLE_CHARS: usize = 100;

#[derive(Debug, Clone)]
pub struct Doc {
    pub session_id: String,
    pub provider: Provider,
    pub title: String,
    pub path: PathBuf,
    pub cwd: Option<String>,
    pub git_branch: Option<String>,
    pub models: Vec<String>,
    /// The reasoning efforts each of `models` ran at, most used first; a model that recorded none is left out.
    pub efforts: Vec<(String, Vec<String>)>,
    pub file_bytes: u64,
    pub segments: usize,
    /// Messages on branches the session rewound away from; they are not read.
    pub abandoned: usize,
    pub turns: Vec<Turn>,
    pub origin: Origin,
    /// The session this one was forked from, when its file holds none of that session's turns (a Codex fork's).
    pub forked_from: Option<String>,
}

impl Doc {
    pub fn open(path: &Path) -> Result<Doc> {
        // An Agy session named by one of its exports is that session all the same.
        let path = paths::agy_db_from_transcript(path).unwrap_or_else(|| path.to_path_buf());
        match Provider::from_path(&path) {
            Provider::Agy => Ok(Doc::from_reading(crate::store::agy::transcript::read(&path)?).0),
            Provider::Codex | Provider::OpenCode => read_recorded(&path).map(|(doc, _)| doc),
            // Claude Code writes none, so another CLI did, and a database's path alone names no session in it.
            Provider::Claude if path.extension().is_some_and(|e| e == "db") => bail!(
                "{} is not one session: Antigravity CLI's are conversations/<uuid>.db, OpenCode's <database>/<session id>",
                path.display()
            ),
            Provider::Claude => match crate::store::agent_id(&path).map(str::to_string) {
                Some(agent) => Ok(Doc::from_agent(&crate::store::open_agent(path)?, agent)),
                None => Ok(Doc::from_session(&crate::store::open_session(path, String::new())?)),
            },
        }
    }

    /// An agent's transcript, named by its agentId. Every line is a sidechain's, which never names a session, so its
    /// first prompt is its title.
    fn from_agent(session: &Session, agent: String) -> Doc {
        let mut doc = Doc::from_session(session);
        doc.session_id = agent;
        if let Some(first) = doc.turns.iter().find(|t| t.kind == Kind::User) {
            doc.title = one_line(&first.prose(), TITLE_CHARS);
        }
        doc
    }

    pub fn from_session(session: &Session) -> Doc {
        let recaps: HashSet<String> = session
            .events
            .iter()
            .filter_map(|e| match e {
                Event::User(u) if u.is_compact_summary.unwrap_or(false) => u.uuid.map(|u| u.to_string()),
                _ => None,
            })
            .collect();
        let meta = DocMeta {
            path: session.file_path.clone(),
            file_bytes: session.bytes_read,
            recaps,
            abandoned: abandoned(session),
        };
        Doc::from_rendered(render_session(session), meta)
    }

    /// An Antigravity session's `Doc`, what it was read from, and each of its turns' step indices.
    pub fn from_reading(reading: Reading) -> (Doc, Loaded, Vec<Vec<u64>>) {
        let Reading { loaded, rendered, turn_steps } = reading;
        let steps: Vec<Vec<u64>> = rendered
            .turns
            .iter()
            .zip(turn_steps)
            .filter(|(t, _)| !matches!(t, RenderedTurn::Compaction { .. }))
            .map(|(_, s)| s)
            .collect();
        let meta = DocMeta { path: loaded.files.db.clone(), file_bytes: loaded.file_bytes(), recaps: HashSet::new(), abandoned: 0 };
        (Doc::from_rendered(rendered, meta), loaded, steps)
    }

    /// The reader's view of a rendered session, whichever provider it came from.
    pub fn from_rendered(rendered: RenderedSession, meta: DocMeta) -> Doc {
        let recaps = &meta.recaps;
        let mut turns: Vec<Turn> = Vec::new();
        let mut segment = 1usize;
        for rt in rendered.turns {
            let (kind, ts, uuids, parts) = match rt {
                RenderedTurn::Compaction { .. } => {
                    segment += 1;
                    continue;
                }
                RenderedTurn::User { timestamp, text, images, uuids, .. } => {
                    let kind = if uuids.iter().any(|u| recaps.contains(u)) { Kind::Recap } else { Kind::User };
                    let mut parts = vec![Part::Text(text)];
                    parts.extend(images.iter().map(|_| Part::Image));
                    (kind, timestamp, uuids, parts)
                }
                RenderedTurn::Assistant { timestamp, blocks, uuids, .. } => {
                    (Kind::Assistant, timestamp, uuids, assistant_parts(blocks))
                }
                RenderedTurn::Command { timestamp, command, output, uuids } => {
                    let output = output.map(|o| clean(o.trim())).filter(|o| !o.is_empty());
                    (Kind::Command, timestamp, uuids, std::iter::once(command).chain(output).map(Part::Text).collect())
                }
                // As in the app: an output whose command is off this path draws nowhere.
                RenderedTurn::CommandOutput { .. } => continue,
                RenderedTurn::Bash { timestamp, command, stdout, stderr, uuids } => {
                    let command = command.unwrap_or_default();
                    let text = match (stdout.is_empty(), stderr.is_empty()) {
                        (_, true) => stdout,
                        (true, false) => stderr,
                        (false, false) => format!("{stdout}\n{stderr}"),
                    };
                    let call = Call {
                        k: 1,
                        id: String::new(),
                        name: "!".to_string(),
                        input: serde_json::json!({ "command": command }),
                        result: Some(CallResult { text: clean(&text), is_error: false, images: 0 }),
                    };
                    (Kind::Bash, timestamp, uuids, vec![Part::Call(call)])
                }
                RenderedTurn::TaskNotification { timestamp, uuid, status, summary, result } => {
                    let call = Call {
                        k: 1,
                        id: String::new(),
                        name: "task".to_string(),
                        input: serde_json::json!({ "summary": format!("{status} · {summary}") }),
                        result: Some(CallResult { text: result, is_error: false, images: 0 }),
                    };
                    let uuids = if uuid.is_empty() { Vec::new() } else { vec![uuid] };
                    (Kind::Task, timestamp, uuids, vec![Part::Call(call)])
                }
                RenderedTurn::PeerMessage { timestamp, uuid, kind, from, tag, body, .. } => {
                    let about = tag.map_or(kind.label().to_string(), |t| format!("{} · {t}", kind.label()));
                    let uuids = if uuid.is_empty() { Vec::new() } else { vec![uuid] };
                    (Kind::Peer, timestamp, uuids, vec![Part::Text(format!("{from} ({about}): {body}"))])
                }
                RenderedTurn::ApiError { timestamp, text } => {
                    (Kind::ApiError, timestamp, Vec::new(), vec![Part::Text(text)])
                }
                RenderedTurn::Interrupted { timestamp, uuids, text } => (Kind::Interrupt, timestamp, uuids, vec![Part::Text(text)]),
                RenderedTurn::System { timestamp, content } => {
                    let text = display::command_label(&content).unwrap_or(content);
                    (Kind::System, timestamp, Vec::new(), vec![Part::Text(text)])
                }
                // Every other CLI's summary is a compaction's, which repeats earlier turns as Claude Code's recap does.
                RenderedTurn::Summary { timestamp, content } => {
                    let kind = if rendered.provider == Provider::Claude { Kind::Summary } else { Kind::Recap };
                    (kind, timestamp, Vec::new(), vec![Part::Text(content)])
                }
            };
            let uuids: Vec<String> = uuids.into_iter().filter(|u| !u.is_empty()).collect();
            turns.push(Turn { n: turns.len() + 1, id: String::new(), uuids, segment, kind, ts, parts });
        }
        assign_ids(&mut turns);
        let models: Vec<_> = rendered.stats.models.into_iter().filter(|m| !m.model.starts_with('<')).collect();

        Doc {
            session_id: rendered.id,
            provider: rendered.provider,
            title: rendered.title,
            path: meta.path,
            cwd: rendered.stats.cwd,
            git_branch: rendered.stats.git_branch,
            efforts: models
                .iter()
                .filter(|m| !m.efforts.is_empty())
                .map(|m| (m.model.clone(), m.efforts.iter().map(|e| e.effort.clone()).collect()))
                .collect(),
            models: models.into_iter().map(|m| m.model).collect(),
            file_bytes: meta.file_bytes,
            segments: segment,
            abandoned: meta.abandoned,
            turns,
            origin: Origin::default(),
            forked_from: None,
        }
    }

    /// The calls the model made: each assistant turn's, and each workflow phase's agents.
    pub fn model_calls(&self) -> impl Iterator<Item = &Call> {
        self.turns.iter().filter(|t| matches!(t.kind, Kind::Assistant | Kind::Phase)).flat_map(|t| t.calls())
    }

    /// Where the latest exchange starts, as an index into `turns`: the last prompt, or the last slash command that was
    /// replied to (one the CLI answers itself, like `/model`, holds that output and starts none).
    pub fn last_prompt(&self) -> Option<usize> {
        let mut replied = false;
        self.turns.iter().rposition(|t| {
            replied |= t.kind == Kind::Assistant;
            t.kind == Kind::User || (t.kind == Kind::Command && replied && t.parts.len() == 1)
        })
    }

    /// Resolve `<turn>` or `<turn>.<k>`, where `<turn>` is an ordinal (up to 6 digits) or a prefix of any uuid in the turn.
    pub fn resolve(&self, s: &str) -> Result<Addr> {
        let s = s.trim();
        let (head, call) = match s.split_once('.') {
            Some((h, k)) => {
                let k: usize = k.parse().map_err(|_| anyhow!("'{s}': the part after '.' must be a tool call number"))?;
                (h, Some(k))
            }
            None => (s, None),
        };
        let turn = if !head.is_empty() && head.len() <= 6 && head.bytes().all(|b| b.is_ascii_digit()) {
            let n: usize = head.parse()?;
            if n == 0 || n > self.turns.len() {
                bail!("no turn #{n}: the session has {} turns", self.turns.len());
            }
            n - 1
        } else {
            self.resolve_id(head)?
        };
        if let Some(k) = call {
            let have = self.turns[turn].call_count();
            if k == 0 || k > have {
                bail!("turn #{} has {have} tool calls, so there is no call {k}", self.turns[turn].n);
            }
        }
        Ok(Addr { turn, call })
    }

    fn resolve_id(&self, prefix: &str) -> Result<usize> {
        let p = prefix.to_ascii_lowercase();
        if p.len() < 4 || !p.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
            bail!("'{prefix}' is not a message id (4 or more hex digits) or a turn number");
        }
        let mut hits: Vec<usize> = Vec::new();
        for (i, t) in self.turns.iter().enumerate() {
            if t.uuids.contains(&p) {
                return Ok(i);
            }
            if t.uuids.iter().any(|u| u.starts_with(&p)) {
                hits.push(i);
            }
        }
        match hits.len() {
            1 => Ok(hits[0]),
            0 => Err(anyhow!(
                "no message id matches '{prefix}' in the turns this session shows (it may be on an abandoned branch, or a hidden line)"
            )),
            n => Err(anyhow!("id prefix '{prefix}' matches {n} turns: use more characters")),
        }
    }

    /// How `a` is written: `<turn>` or `<turn>.<k>`.
    pub fn addr_str(&self, a: Addr) -> String {
        let t = self.turns[a.turn].addr();
        match a.call {
            Some(k) => format!("{t}.{k}"),
            None => t,
        }
    }

    /// The inclusive range `from..=to` as per-turn slices. A call address cuts inside its turn,
    /// on [`Unit`] boundaries: `from` starts that call's unit and `to` ends it.
    pub fn slices(&self, from: Option<Addr>, to: Option<Addr>) -> Result<Vec<Slice>> {
        if self.turns.is_empty() {
            return Ok(Vec::new());
        }
        let last = self.turns.len() - 1;
        let (st, slo) = match from {
            Some(a) => (a.turn, a.call.map_or(Ok(0), |k| self.unit_lo(a.turn, k))?),
            None => (0, 0),
        };
        let (et, ehi) = match to {
            Some(a) => (a.turn, a.call.map_or(Ok(self.turns[a.turn].parts.len()), |k| self.unit_hi(a.turn, k))?),
            None => (last, self.turns[last].parts.len()),
        };
        if st > et || (st == et && slo > ehi) {
            bail!("--from comes after --to");
        }
        Ok((st..=et)
            .map(|i| Slice {
                turn: i,
                lo: if i == st { slo } else { 0 },
                hi: if i == et { ehi } else { self.turns[i].parts.len() },
            })
            .collect())
    }

    fn call_index(&self, turn: usize, k: usize) -> Result<usize> {
        let t = &self.turns[turn];
        t.parts.iter().position(|p| matches!(p, Part::Call(c) if c.k == k)).ok_or_else(|| anyhow!("{} has no call {k}", t.addr()))
    }

    fn unit_lo(&self, turn: usize, k: usize) -> Result<usize> {
        if k <= 1 {
            Ok(0)
        } else {
            Ok(self.call_index(turn, k - 1)? + 1)
        }
    }

    fn unit_hi(&self, turn: usize, k: usize) -> Result<usize> {
        if k == self.turns[turn].call_count() {
            Ok(self.turns[turn].parts.len())
        } else {
            Ok(self.call_index(turn, k)? + 1)
        }
    }

    pub fn units(&self, slices: &[Slice]) -> Vec<Unit> {
        let mut out: Vec<Unit> = Vec::new();
        for s in slices {
            let parts = &self.turns[s.turn].parts;
            let first = out.len();
            let mut lo = s.lo;
            for (i, part) in parts.iter().enumerate().take(s.hi).skip(s.lo) {
                if let Part::Call(c) = part {
                    out.push(Unit { turn: s.turn, lo, hi: i + 1, call: Some(c.k) });
                    lo = i + 1;
                }
            }
            match out[first..].last_mut() {
                Some(last) => last.hi = s.hi,
                None => out.push(Unit { turn: s.turn, lo: s.lo, hi: s.hi, call: None }),
            }
        }
        out
    }

    /// Where `u` starts, as an address a later `--from` accepts.
    pub fn unit_start(&self, u: &Unit) -> String {
        let t = self.turns[u.turn].addr();
        match (u.lo, u.call) {
            (0, _) | (_, None) => t,
            (_, Some(k)) => format!("{t}.{k}"),
        }
    }

    /// Where `u` ends, as an address a later `--to` accepts.
    pub fn unit_end(&self, u: &Unit) -> String {
        let turn = &self.turns[u.turn];
        match u.call {
            Some(k) if u.hi < turn.parts.len() => format!("{}.{k}", turn.addr()),
            _ => turn.addr(),
        }
    }
}

fn assistant_parts(blocks: Vec<RenderedBlock>) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut k = 0usize;
    for b in blocks {
        match b {
            RenderedBlock::Text { text } => {
                if !text.trim().is_empty() {
                    parts.push(Part::Text(text));
                }
            }
            RenderedBlock::Thinking { .. } => {}
            RenderedBlock::Narration { text } | RenderedBlock::ThinkingSummary { text } => parts.push(Part::Note(text)),
            RenderedBlock::ToolCall { id, name, input_full, result, .. } => {
                k += 1;
                let result = result.map(|r| CallResult {
                    text: clean(&r.text),
                    is_error: r.is_error,
                    images: r.images.len(),
                });
                parts.push(Part::Call(Call { k, id, name, input: input_full, result }));
            }
        }
    }
    parts
}

fn clean(s: &str) -> String {
    display::strip_ansi(s).into_owned()
}

/// Give each turn the shortest prefix of its head uuid (from 8 digits) that no other turn's uuids share.
pub(crate) fn assign_ids(turns: &mut [Turn]) {
    let mut by8: HashMap<String, HashSet<usize>> = HashMap::new();
    for (i, t) in turns.iter().enumerate() {
        for u in &t.uuids {
            by8.entry(u.chars().take(8).collect()).or_default().insert(i);
        }
    }
    let ids: Vec<String> = turns
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let Some(head) = t.uuids.first() else { return String::new() };
            let short: String = head.chars().take(8).collect();
            let rivals: Vec<usize> = by8.get(&short).into_iter().flatten().copied().filter(|j| *j != i).collect();
            if rivals.is_empty() {
                return short;
            }
            (9..=head.len())
                .map(|len| &head[..len])
                .find(|p| !rivals.iter().any(|j| turns[*j].uuids.iter().any(|u| u.starts_with(p))))
                .unwrap_or(head)
                .to_string()
        })
        .collect();
    for (t, id) in turns.iter_mut().zip(ids) {
        t.id = id;
    }
}

fn abandoned(session: &Session) -> usize {
    let on_path: HashSet<uuid::Uuid> = super::tree::segments_with_leaf(&session.events, session.leaf)
        .iter()
        .flatten()
        .filter_map(|e| e.uuid())
        .collect();
    session.events.iter().filter(|e| rewound(e, &on_path)).count()
}

/// A message the session rewound away from: one of its own off `on_path`, the lines its trees show. A sidechain's
/// lines are its agent's, and a parallel call's result is a sibling off the path, not a rewound message.
pub fn rewound(ev: &Event, on_path: &HashSet<uuid::Uuid>) -> bool {
    let message = match ev {
        Event::Assistant(a) => !a.is_sidechain,
        Event::User(u) => !u.is_sidechain && !ev.hidden_from_transcript() && !ev.is_tool_results_only(),
        _ => false,
    };
    message && ev.uuid().is_some_and(|u| !on_path.contains(&u))
}

#[cfg(test)]
pub(crate) mod testkit {
    use super::*;

    /// uuid whose first group is `tag` repeated, so tests can write ids by hand.
    pub fn uid(tag: &str) -> String {
        let hex: String = tag.chars().cycle().take(8).collect();
        format!("{hex}-0000-0000-0000-000000000000")
    }

    pub struct Lines {
        out: Vec<String>,
        last: Option<String>,
        ts: u32,
        /// The API message the next assistant lines belong to; `None` writes no message id.
        message: Option<String>,
        /// The reasoning effort the next assistant lines ran at; `None` writes none.
        effort: Option<String>,
        /// Every line is an agent's: `isSidechain`, as in an `agent-<id>.jsonl`.
        pub sidechain: bool,
    }

    impl Lines {
        pub fn new() -> Self {
            Lines { out: Vec::new(), last: None, ts: 0, message: None, effort: None, sidechain: false }
        }

        /// The next assistant lines are content blocks of API message `id`.
        pub fn message(&mut self, id: &str) -> &mut Self {
            self.message = Some(id.to_string());
            self
        }

        /// The next assistant lines ran at reasoning effort `effort`.
        pub fn effort(&mut self, effort: &str) -> &mut Self {
            self.effort = Some(effort.to_string());
            self
        }

        fn push(&mut self, kind: &str, id: &str, rest: Value) -> &mut Self {
            let mut v = serde_json::json!({
                "type": kind,
                "uuid": uid(id),
                "parentUuid": self.last,
                "timestamp": format!("2026-03-01T{:02}:{:02}:00Z", 10 + self.ts / 60, self.ts % 60),
                "cwd": "/work/app",
                "isSidechain": self.sidechain,
            });
            v.as_object_mut().unwrap().extend(rest.as_object().unwrap().clone());
            self.out.push(v.to_string());
            self.last = Some(uid(id));
            self.ts += 1;
            self
        }

        pub fn user(&mut self, id: &str, text: &str) -> &mut Self {
            self.push("user", id, serde_json::json!({ "message": { "role": "user", "content": text } }))
        }

        /// An assistant line: `text` (when not empty) followed by one tool_use per `(tool_use_id, name, input)`.
        pub fn assistant(&mut self, id: &str, text: &str, calls: &[(&str, &str, Value)]) -> &mut Self {
            let mut content: Vec<Value> = Vec::new();
            if !text.is_empty() {
                content.push(serde_json::json!({ "type": "text", "text": text }));
            }
            for (tid, name, input) in calls {
                content.push(serde_json::json!({ "type": "tool_use", "id": tid, "name": name, "input": input }));
            }
            let message = serde_json::json!({ "id": self.message, "role": "assistant", "model": "claude-test", "content": content });
            self.push("assistant", id, serde_json::json!({ "message": message, "effort": self.effort }))
        }

        pub fn result(&mut self, id: &str, tid: &str, text: &str, is_error: bool) -> &mut Self {
            self.push(
                "user",
                id,
                serde_json::json!({ "message": { "role": "user", "content": [
                    { "type": "tool_result", "tool_use_id": tid, "content": text, "is_error": is_error }
                ] } }),
            )
        }

        /// A system-reminder line, which ends the assistant turn it follows.
        pub fn attachment(&mut self, id: &str) -> &mut Self {
            self.push("attachment", id, serde_json::json!({ "attachment": { "type": "output_style" } }))
        }

        /// The next line's parent: `id`, which may name no line.
        pub fn under(&mut self, id: &str) -> &mut Self {
            self.last = Some(uid(id));
            self
        }

        /// Start a new tree the way a compaction does: a null-parent recap line.
        pub fn compact(&mut self, id: &str, recap: &str) -> &mut Self {
            self.last = None;
            self.push(
                "user",
                id,
                serde_json::json!({ "isCompactSummary": true, "message": { "role": "user", "content": recap } }),
            )
        }

        pub fn write(&self, path: &Path) {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, self.out.join("\n") + "\n").unwrap();
        }

        pub fn doc(&self) -> Doc {
            let dir = std::env::temp_dir().join(format!("ccm-reader-{}-{}", std::process::id(), uuid::Uuid::new_v4()));
            let path = dir.join("11111111-2222-3333-4444-555555555555.jsonl");
            self.write(&path);
            let doc = Doc::open(&path).unwrap();
            std::fs::remove_dir_all(&dir).ok();
            doc
        }
    }

    /// Prompt, a reply with three calls (one failing) and closing text, a second prompt and reply.
    pub fn sample() -> Doc {
        let mut l = Lines::new();
        l.user("a1", "fix the failing test")
            .assistant("b1", "Looking at the test first.", &[("t1", "Read", serde_json::json!({ "file_path": "/work/app/src/lib.rs" }))])
            .result("c1", "t1", "fn add(a: i32, b: i32) -> i32 { a - b }", false)
            .assistant("b2", "", &[("t2", "Bash", serde_json::json!({ "command": "cargo test" }))])
            .result("c2", "t2", "running 1 test\ntest add ... FAILED\nassertion failed: add(2, 2) == 4", true)
            .assistant(
                "b3",
                "The operator is wrong.",
                &[("t3", "Edit", serde_json::json!({ "file_path": "/work/app/src/lib.rs", "old_string": "a - b", "new_string": "a + b" }))],
            )
            .result("c3", "t3", "The file has been updated.", false)
            .assistant("b4", "Fixed: `add` subtracted instead of adding.", &[])
            .user("a2", "thanks, now commit it")
            .assistant("b5", "Committed as abc123.", &[]);
        l.doc()
    }
}

#[cfg(test)]
pub(crate) mod treekit;

#[cfg(test)]
mod tests {
    use super::testkit::*;
    use super::*;

    #[test]
    fn turns_merge_a_reply_and_number_its_calls() {
        let doc = sample();
        let kinds: Vec<Kind> = doc.turns.iter().map(|t| t.kind).collect();
        assert_eq!(kinds, vec![Kind::User, Kind::Assistant, Kind::User, Kind::Assistant]);
        let reply = &doc.turns[1];
        assert_eq!(reply.id, "b1b1b1b1");
        assert_eq!(reply.calls().map(|c| (c.k, c.name.as_str())).collect::<Vec<_>>(), vec![(1, "Read"), (2, "Bash"), (3, "Edit")]);
        assert!(reply.calls().nth(1).unwrap().result.as_ref().unwrap().is_error);
    }

    #[test]
    fn an_interrupt_is_its_own_kind_on_the_user_s_side_and_reads_as_written() {
        let mut l = Lines::new();
        l.user("a1", "go").assistant("b1", "half", &[]).user("a2", "[Request interrupted by user for tool use]");
        let doc = l.doc();
        let t = &doc.turns[2];
        assert_eq!((t.kind, t.kind.label(), t.kind.is_user_side()), (Kind::Interrupt, "interrupt", true));
        assert_eq!(t.prose(), "[Request interrupted by user for tool use]");
        assert_eq!(doc.resolve(&uid("a2")).unwrap().turn, 2);
    }

    #[test]
    fn an_address_is_an_ordinal_or_any_uuid_prefix_in_the_turn() {
        let doc = sample();
        assert_eq!(doc.resolve("2").unwrap(), Addr { turn: 1, call: None });
        assert_eq!(doc.resolve("b1b1b1b1").unwrap(), Addr { turn: 1, call: None });
        // c2 is the tool_result line the reply absorbed.
        assert_eq!(doc.resolve("c2c2").unwrap(), Addr { turn: 1, call: None });
        assert_eq!(doc.resolve("b1b1b1b1.3").unwrap(), Addr { turn: 1, call: Some(3) });
        assert_eq!(doc.resolve(&uid("a2")).unwrap().turn, 2);
        assert!(doc.resolve("2.4").unwrap_err().to_string().contains("3 tool calls"));
        assert!(doc.resolve("9").unwrap_err().to_string().contains("4 turns"));
        assert!(doc.resolve("ffff0000").unwrap_err().to_string().contains("no message id"));
    }

    #[test]
    fn an_id_grows_until_no_other_turn_shares_it() {
        let mut turns: Vec<Turn> = ["abcdef01-1111", "abcdef01-2222"]
            .iter()
            .enumerate()
            .map(|(i, u)| Turn {
                n: i + 1,
                id: String::new(),
                uuids: vec![u.to_string()],
                segment: 1,
                kind: Kind::User,
                ts: None,
                parts: Vec::new(),
            })
            .collect();
        assign_ids(&mut turns);
        assert_eq!(turns[0].id, "abcdef01-1");
        assert_eq!(turns[1].id, "abcdef01-2");
    }

    #[test]
    fn a_call_address_cuts_inside_its_turn() {
        let doc = sample();
        let parts = |s: &Slice| (s.turn, s.lo, s.hi);
        // Parts of the reply: text, Read, Bash, text, Edit, text.
        let from2 = doc.slices(Some(doc.resolve("2.2").unwrap()), Some(doc.resolve("2").unwrap())).unwrap();
        assert_eq!(from2.iter().map(parts).collect::<Vec<_>>(), vec![(1, 2, 6)]);
        let to2 = doc.slices(None, Some(doc.resolve("2.2").unwrap())).unwrap();
        assert_eq!(to2.iter().map(parts).collect::<Vec<_>>(), vec![(0, 0, 1), (1, 0, 3)]);
        // The last call's range runs to the end of the turn, taking the closing text.
        let to3 = doc.slices(None, Some(doc.resolve("2.3").unwrap())).unwrap();
        assert_eq!(parts(to3.last().unwrap()), (1, 0, 6));
        assert!(doc.slices(Some(doc.resolve("3").unwrap()), Some(doc.resolve("2").unwrap())).is_err());
        assert!(doc.slices(Some(Addr { turn: 1, call: Some(9) }), None).is_err(), "an unresolved call number errs");
    }

    #[test]
    fn units_are_calls_with_their_leading_text() {
        let doc = sample();
        let units = doc.units(&doc.slices(None, None).unwrap());
        let shape: Vec<(usize, usize, usize, Option<usize>)> = units.iter().map(|u| (u.turn, u.lo, u.hi, u.call)).collect();
        assert_eq!(
            shape,
            vec![(0, 0, 1, None), (1, 0, 2, Some(1)), (1, 2, 3, Some(2)), (1, 3, 6, Some(3)), (2, 0, 1, None), (3, 0, 1, None)]
        );
        assert_eq!(doc.unit_start(&units[2]), "b1b1b1b1.2");
        assert_eq!(doc.unit_end(&units[2]), "b1b1b1b1.2");
        assert_eq!(doc.unit_start(&units[1]), "b1b1b1b1");
        assert_eq!(doc.unit_end(&units[3]), "b1b1b1b1");
    }

    #[test]
    fn a_unit_address_round_trips_through_slices() {
        let doc = sample();
        let all = doc.units(&doc.slices(None, None).unwrap());
        for u in &all {
            let from = doc.resolve(&doc.unit_start(u)).unwrap();
            let to = doc.resolve(&doc.unit_end(u)).unwrap();
            let again = doc.units(&doc.slices(Some(from), Some(to)).unwrap());
            assert_eq!(again, vec![*u]);
        }
    }

    #[test]
    fn a_compaction_starts_a_segment_and_its_recap_is_marked() {
        let mut l = Lines::new();
        l.user("a1", "first").assistant("b1", "one", &[]).compact("d1", "This session is being continued").user("a2", "second");
        let doc = l.doc();
        assert_eq!(doc.segments, 2);
        assert_eq!(doc.turns.iter().map(|t| (t.kind, t.segment)).collect::<Vec<_>>(), vec![
            (Kind::User, 1),
            (Kind::Assistant, 1),
            (Kind::Recap, 2),
            (Kind::User, 2),
        ]);
    }

    #[test]
    fn a_command_reads_with_its_output_and_a_left_over_output_reads_as_nothing() {
        let context = "<command-name>/context</command-name>\n<command-message>context</command-message>\n<command-args></command-args>";
        let mut l = Lines::new();
        l.user("a1", context).user("a2", "<local-command-stdout>\u{1b}[1mContext usage\u{1b}[22m</local-command-stdout>");
        let doc = l.doc();
        assert_eq!(doc.turns.iter().map(|t| (t.kind, t.prose())).collect::<Vec<_>>(), vec![(
            Kind::Command,
            "/context\nContext usage".to_string()
        )]);

        let mut l = Lines::new();
        l.under("ff").user("a3", "<local-command-stdout>orphan</local-command-stdout>").user("a4", "next");
        let doc = l.doc();
        assert_eq!(doc.turns.iter().map(|t| (t.kind, t.prose())).collect::<Vec<_>>(), vec![(Kind::User, "next".to_string())]);
    }

    #[test]
    fn the_latest_exchange_starts_at_a_prompt_or_a_command_that_was_replied_to() {
        let command = |name: &str| format!("<command-name>/{name}</command-name>\n<command-message>{name}</command-message>\n<command-args></command-args>");
        let mut l = Lines::new();
        l.user("a1", "fix it").assistant("b1", "fixed", &[]);
        assert_eq!(l.doc().last_prompt(), Some(0));
        l.user("a2", &command("review")).assistant("b2", "looks right", &[]);
        let doc = l.doc();
        assert_eq!((doc.turns[2].kind, doc.last_prompt()), (Kind::Command, Some(2)));
        l.user("a3", &command("model")).user("a4", "<local-command-stdout>Set model</local-command-stdout>");
        let doc = l.doc();
        assert_eq!((doc.turns.last().unwrap().kind, doc.last_prompt()), (Kind::Command, Some(2)), "no reply follows /model");
        l.assistant("b3", "still reviewing", &[]);
        assert_eq!(l.doc().last_prompt(), Some(2), "a reply that goes on past /model is not an answer to it");
        l.user("a5", "and now?");
        let doc = l.doc();
        assert_eq!(doc.last_prompt(), Some(doc.turns.len() - 1), "a prompt still waiting for its reply");
        assert_eq!(Lines::new().doc().last_prompt(), None);
    }

    #[test]
    fn one_line_collapses_and_cuts() {
        assert_eq!(one_line("a  b\n\nc", 20), "a b c");
        assert_eq!(one_line("abcdefghij", 6), "abcde…");
    }

    #[test]
    fn an_agent_transcript_opens_by_its_agent_id_and_reads_like_a_session() {
        let mut l = Lines::new();
        l.sidechain = true;
        l.user("a1", "Review the top-up logic in core/deductions")
            .assistant("b1", "", &[("t1", "Bash", serde_json::json!({ "command": "go test ./..." }))])
            .result("c1", "t1", "ok", false)
            .assistant("b2", "No findings.", &[]);
        let dir = std::env::temp_dir().join(format!("ccm-agent-doc-{}", uuid::Uuid::new_v4()));
        let path = dir.join("s").join("subagents").join("agent-a65632894a80d0065.jsonl");
        l.write(&path);
        let doc = Doc::open(&path).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(doc.session_id, "a65632894a80d0065");
        assert_eq!(doc.title, "Review the top-up logic in core/deductions");
        assert_eq!(doc.models, ["claude-test"]);
        assert_eq!(doc.turns.iter().map(|t| t.kind).collect::<Vec<_>>(), [Kind::User, Kind::Assistant]);
        assert_eq!(doc.turns[1].call_count(), 1);
        assert_eq!((doc.abandoned, doc.origin.kind), (0, DocKind::Session));
    }

    /// A reply's calls run while it streams: its second call chains off the first call's line, through a hook line, and
    /// the first call's result, written last, carries the path on. Then a prompt the session rewound away from.
    fn parallel_calls(sidechain: bool) -> Lines {
        let mut l = Lines::new();
        l.sidechain = sidechain;
        l.user("a1", "survey the repo")
            .message("msg_1")
            .assistant("b1", "", &[("t1", "Read", serde_json::json!({ "file_path": "/work/app/README.md" }))])
            .assistant("b2", "", &[("t2", "Glob", serde_json::json!({ "pattern": "**/*.rs" }))])
            .result("c2", "t2", "src/lib.rs", false)
            .attachment("d2")
            .assistant("b3", "", &[("t3", "Read", serde_json::json!({ "file_path": "/work/app/src/lib.rs" }))])
            .result("c3", "t3", "fn add() {}", false)
            .under("b1")
            .result("c1", "t1", "# app", false)
            .message("msg_2")
            .assistant("b4", "One crate.", &[])
            .user("a2", "and the tests?")
            .message("msg_3")
            .assistant("b5", "None yet.", &[])
            .under("b4")
            .user("a3", "now the docs")
            .message("msg_4")
            .assistant("b6", "Only a README.", &[]);
        l
    }

    #[test]
    fn a_reply_s_parallel_calls_beside_the_path_are_its_calls_and_a_rewound_prompt_is_not() {
        for sidechain in [false, true] {
            let doc = parallel_calls(sidechain).doc();
            let calls: Vec<(&str, bool)> =
                doc.turns[1].calls().map(|c| (c.name.as_str(), c.result.is_some())).collect();
            assert_eq!(calls, [("Read", true), ("Glob", true), ("Read", true)], "in the order the reply made them");
            assert_eq!(
                doc.turns.iter().map(|t| (t.kind, t.prose())).collect::<Vec<_>>(),
                [(Kind::User, "survey the repo"), (Kind::Assistant, "One crate."), (Kind::User, "now the docs"), (Kind::Assistant, "Only a README.")]
                    .map(|(k, p)| (k, p.to_string()))
            );
            assert_eq!(doc.abandoned, if sidechain { 0 } else { 2 }, "the rewound prompt and its reply; an agent's lines are its own");
        }
    }

    #[test]
    fn only_an_agent_named_file_opens_without_a_uuid_stem() {
        let dir = std::env::temp_dir().join(format!("ccm-agent-stem-{}", uuid::Uuid::new_v4()));
        let mut l = Lines::new();
        l.user("a1", "hi");
        for name in ["notes.jsonl", "agent-.jsonl"] {
            let path = dir.join(name);
            l.write(&path);
            assert!(Doc::open(&path).is_err(), "{name}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
