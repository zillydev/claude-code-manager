//! One rollout as the reader's `Doc`, with what `ccm sessions` stores beyond it.
//!
//! A typed prompt (`UserMessage` item) is a `user` turn. What its Codex turn does after it, up to the next prompt, is
//! one `assistant` turn named by Codex's `turn_id`: message text, reasoning summaries as notes, and a call per completed
//! item (`CommandExecution`, `FileChange` path, `ImageView`, web search) or per raw call other than `exec` and `wait`, in
//! the order they completed. Items name their turn, so one completing after its turn was stopped still lands in it.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, TimeZone, Utc};
use serde_json::{json, Value};

use super::meta::{meta_of, Meta};
use super::previews::Previews;
use super::results;
use super::secret::redact;
use super::{file_path, rollout_id, root_of, titles};
use crate::session::reader::{assign_ids, one_line, Call, CallResult, Doc, Kind, Origin, Part, Turn};
use crate::store::recorded::{CallRecord, Completion, Recorded, TurnRecord, Usage};
use crate::store::Provider;

const TITLE_CHARS: usize = 100;
/// The address a top-level session's own messages are sent to and from.
const ROOT_AGENT: &str = "/root";
/// Raw calls that are not calls of their own: `exec` runs a script whose tools complete as items, `wait` polls it.
const SCRIPT_CALLS: &[&str] = &["exec", "wait"];

/// What a rollout says of one `Doc` turn.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TurnInfo {
    /// `interrupted` marks the last turn of a Codex turn that was stopped.
    pub record: TurnRecord,
    pub fast: Option<bool>,
    /// Its last response's whole input that reported one: the context window that response filled.
    pub context: Option<u64>,
    /// It is the reply that ends a Codex turn that completed or was stopped: `thread/fork`'s `lastTurnId` keeps that
    /// whole turn, and a turn still running names no fork point.
    pub forks_here: bool,
    /// The Codex turn it belongs to.
    pub codex_turn: String,
    /// The rollout item ids it shows, in the order they completed: what a live item is matched against.
    pub items: Vec<String>,
    /// Each `Doc` part's timestamp, parallel to `turn.parts`.
    pub part_times: Vec<Option<DateTime<Utc>>>,
}

#[derive(Debug, Clone)]
pub struct Reading {
    pub doc: Doc,
    pub meta: Meta,
    /// One per `doc` turn.
    pub turns: Vec<TurnInfo>,
    /// By call id.
    pub calls: HashMap<String, CallRecord>,
    pub completions: Vec<Completion>,
    /// Whether its last Codex turn completed; `None` with none.
    pub ended: Option<bool>,
    /// Its last Codex turn neither completed nor was stopped.
    pub running: bool,
    /// The last response's whole input: the context the next one starts from.
    pub context: u64,
    /// The newest line's time.
    pub last_at: Option<DateTime<Utc>>,
}

impl Reading {
    pub fn into_recorded(self) -> (Doc, Recorded) {
        let Meta { cwd, branch, version, forked_from, .. } = self.meta;
        let turns = self.turns.into_iter().map(|t| t.record).collect();
        let (calls, completions, ended) = (self.calls, self.completions, self.ended);
        let recorded = Recorded { cwd, branch, version, forked_from, turns, calls, completions, ended, ..Recorded::default() };
        (self.doc, recorded)
    }
}

pub fn read(path: &Path) -> Result<Reading> {
    read_until(path, u64::MAX)
}

/// The rollout's lines below ordinal `end`: a fork's history in its parent.
pub fn read_until(path: &Path, end: u64) -> Result<Reading> {
    read_with_previews(path, end, None)
}

pub(super) fn read_with_previews(path: &Path, end: u64, mut previews: Option<&mut Previews>) -> Result<Reading> {
    let id = rollout_id(path).ok_or_else(|| anyhow!("{} is not a Codex rollout (rollout-<time>-<uuid>.jsonl)", path.display()))?;
    let bytes = std::fs::read(path).with_context(|| format!("could not read {}", path.display()))?;
    let mut meta: Option<Meta> = None;
    let mut b = Builder { own: ROOT_AGENT.to_string(), ..Builder::default() };
    let mut last: &[u8] = &[];
    for raw in bytes.split(|c| *c == b'\n') {
        // A prompt can refer to the preceding raw message, which the bulk filter skips.
        let previous = std::mem::replace(&mut last, raw);
        if !wanted(raw) {
            continue;
        }
        // A half-written last line waits for the next read.
        let Ok(line) = serde_json::from_slice::<Value>(raw) else { continue };
        let kind = line.get("type").and_then(Value::as_str).unwrap_or_default();
        let payload = line.get("payload").unwrap_or(&Value::Null);
        if kind == "session_meta" {
            if meta.is_none() {
                let m = meta_of(payload);
                b.own = m.agent.as_ref().map_or(ROOT_AGENT, |a| a.path.as_str()).to_string();
                meta = Some(m);
            }
            continue;
        }
        let history_start = meta.as_ref().and_then(|m| m.agent.as_ref()).map_or(0, |a| a.history_start);
        let ordinal = line.get("ordinal").and_then(Value::as_u64);
        if ordinal.is_some_and(|o| o < history_start || o >= end) {
            continue;
        }
        let at = line.get("timestamp").and_then(Value::as_str).and_then(|t| t.parse::<DateTime<Utc>>().ok());
        b.last_at = at.or(b.last_at);
        if let Some(images) = &mut previews {
            let input = payload["call_id"].as_str().and_then(|id| b.pending.get(id)).map(|c| &c.input);
            let prior = ordinal.filter(|&o| o > history_start).map(|o| (previous, o - 1));
            images.observe(kind, payload, input, prior);
        }
        b.line(kind, payload, at);
    }
    let mut meta = meta.unwrap_or_default();
    if meta.id.is_empty() {
        meta.id = id.to_string();
    }
    let title = root_of(path).and_then(|root| titles(&root).remove(&meta.id)).or_else(|| b.first_prompt.as_deref().map(first_line)).unwrap_or_default();
    Ok(b.finish(meta, title, path, bytes.len() as u64))
}

/// Whether a line is one of the kinds read, judged from its head without parsing it. A head laid out some other way
/// is parsed and judged by its fields.
fn wanted(raw: &[u8]) -> bool {
    let head = &raw[..raw.len().min(160)];
    let has = |s: &str| head.windows(s.len()).any(|w| w == s.as_bytes());
    if !has(r#""type":""#) {
        return !raw.is_empty();
    }
    let kinds = [r#""type":"session_meta""#, r#""type":"turn_context""#, r#""type":"token_usage_record""#, r#""type":"event_msg""#, r#""type":"response_item""#];
    // Instructions and encrypted reasoning are the bulk of a rollout and say nothing read here.
    let bulk = [r#""payload":{"type":"message""#, r#""payload":{"type":"reasoning""#, r#""payload":{"type":"additional_tools""#, r#""payload":{"type":"token_count""#];
    kinds.iter().any(|k| has(k)) && !bulk.iter().any(|k| has(k))
}

fn first_line(prompt: &str) -> String {
    one_line(prompt.lines().find(|l| !l.trim().is_empty()).unwrap_or_default(), TITLE_CHARS)
}

/// The agent card reads `prompt`. A rollout's `message` can be a Fernet token or structured encrypted content.
pub fn spawn_input(input: Value) -> Value {
    let Value::Object(mut args) = input else { return json!({}) };
    // The generic reader's unparsed argument fallbacks can contain the whole encrypted call.
    args.retain(|key, _| !matches!(key.as_str(), "arguments" | "input" | "encrypted_content"));
    let briefs = [args.remove("prompt"), args.remove("message")];
    let readable = |v: &Value| v.as_str().map(str::trim).is_some_and(|s| !s.is_empty() && !s.starts_with("gAAAA"));
    if let Some(brief) = briefs.into_iter().flatten().find(readable) {
        args.insert("prompt".into(), brief);
    }
    Value::Object(args)
}

/// One Codex turn as it is read.
#[derive(Default)]
struct CodexTurn {
    /// The assistant turn its next content goes in; `None` until it has some since its last prompt.
    part: Option<usize>,
    /// Assistant turns made for it: only the first is named by its id.
    parts: usize,
    /// Its last `Doc` turn.
    last: Option<usize>,
    model: Option<String>,
    effort: Option<String>,
    fast: Option<bool>,
    aborted: bool,
    completed: bool,
}

/// A raw call waiting for its output.
struct Pending {
    turn: String,
    name: String,
    input: Value,
    at: Option<DateTime<Utc>>,
}

#[derive(Default)]
struct Builder {
    /// This thread's agent address, which messages to it are sent to.
    own: String,
    turns: Vec<Turn>,
    info: Vec<TurnInfo>,
    /// The Codex turn each `Doc` turn belongs to.
    turn_of: Vec<String>,
    codex: HashMap<String, CodexTurn>,
    /// Codex turns in the order they started.
    order: Vec<String>,
    /// The Codex turn running: a raw call's line does not name its turn.
    active: Option<String>,
    pending: HashMap<String, Pending>,
    calls: HashMap<String, CallRecord>,
    /// Each spawned agent's address, with the `spawn_agent` call that started it.
    spawned: HashMap<String, String>,
    /// Where each raw call was placed, as (turn, part).
    placed: HashMap<String, (usize, usize)>,
    responses: HashSet<String>,
    completions: Vec<(String, Option<DateTime<Utc>>, i64)>,
    models: Vec<String>,
    first_prompt: Option<String>,
    context: u64,
    last_at: Option<DateTime<Utc>>,
    step_usage: results::StepUsage,
}

impl Builder {
    /// Each model's efforts over the Codex turns that named both, most used first.
    fn efforts(&self) -> Vec<(String, Vec<String>)> {
        self.models
            .iter()
            .filter_map(|model| {
                let mut counts: HashMap<&str, usize> = HashMap::new();
                for ct in self.codex.values().filter(|ct| ct.model.as_ref() == Some(model)) {
                    if let Some(e) = &ct.effort {
                        *counts.entry(e).or_default() += 1;
                    }
                }
                let mut efforts: Vec<(&str, usize)> = counts.into_iter().collect();
                efforts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
                (!efforts.is_empty()).then(|| (model.clone(), efforts.into_iter().map(|(e, _)| e.to_string()).collect()))
            })
            .collect()
    }

    fn line(&mut self, kind: &str, p: &Value, at: Option<DateTime<Utc>>) {
        let s = |k: &str| p.get(k).and_then(Value::as_str).map(str::to_string);
        match (kind, p.get("type").and_then(Value::as_str).unwrap_or_default()) {
            ("turn_context", _) => {
                let Some(t) = s("turn_id") else { return };
                let model = s("model").filter(|m| !m.is_empty());
                if let Some(m) = model.clone().filter(|m| !self.models.contains(m)) {
                    self.models.push(m);
                }
                let ct = self.codex.entry(t).or_default();
                ct.model = model;
                ct.effort = s("effort").filter(|e| !e.is_empty());
                ct.fast = match s("service_tier").as_deref() {
                    Some("priority") => Some(true),
                    Some("default" | "standard" | "flex") => Some(false),
                    _ => None,
                };
            }
            ("token_usage_record", _) => {
                let (Some(t), Some(r)) = (s("turn_id"), s("response_id")) else { return };
                if self.responses.insert(r) {
                    // A record with no input measured nothing and keeps the last context size.
                    let input = p.pointer("/usage/input_tokens").and_then(Value::as_u64).filter(|&n| n > 0);
                    let i = self.assistant(&t, at);
                    self.info[i].record.usage.get_or_insert_default().add(results::usage(p.get("usage").unwrap_or(&Value::Null)));
                    if let Some(n) = input {
                        self.step_usage.on_usage(t, n, &self.turns, &mut self.calls);
                        self.context = n;
                        self.info[i].context = Some(n);
                    }
                }
            }
            ("event_msg", "task_started") => {
                let Some(t) = s("turn_id") else { return };
                self.codex.entry(t.clone()).or_default();
                self.order.push(t.clone());
                self.active = Some(t);
            }
            ("event_msg", "task_complete") => {
                let Some(t) = s("turn_id") else { return };
                self.codex.entry(t.clone()).or_default().completed = true;
                self.completions.push((t, at, p.get("duration_ms").and_then(Value::as_i64).unwrap_or(0)));
            }
            ("event_msg", "turn_aborted") => {
                if let Some(t) = s("turn_id") {
                    self.codex.entry(t).or_default().aborted = true;
                }
            }
            ("event_msg", "item_completed") => {
                let (Some(t), Some(item)) = (s("turn_id"), p.get("item")) else { return };
                self.item(&t, item, at);
            }
            ("response_item", "function_call" | "custom_tool_call") => self.raw_call(p, at),
            ("response_item", "function_call_output" | "custom_tool_call_output") => self.raw_output(p, at),
            ("response_item", "agent_message") => self.agent_message(p, at),
            _ => {}
        }
    }

    fn push(&mut self, turn: &str, kind: Kind, uuid: Option<String>, at: Option<DateTime<Utc>>, parts: Vec<Part>) -> usize {
        let i = self.turns.len();
        self.turns.push(Turn { n: i + 1, id: String::new(), uuids: uuid.into_iter().collect(), segment: 1, kind, ts: at, parts });
        let usage = (kind == Kind::Assistant).then(Usage::default);
        let record = TurnRecord { usage, ..TurnRecord::default() };
        self.info.push(TurnInfo { record, codex_turn: turn.to_string(), ..TurnInfo::default() });
        self.turn_of.push(turn.to_string());
        self.codex.entry(turn.to_string()).or_default().last = Some(i);
        i
    }

    /// A prompt, or a message handing this agent its task: the Codex turn's next content starts a new assistant turn.
    fn prompt(&mut self, turn: &str, uuid: Option<String>, at: Option<DateTime<Utc>>, parts: Vec<Part>) {
        self.step_usage.reset();
        self.push(turn, Kind::User, uuid, at, parts);
        self.codex.entry(turn.to_string()).or_default().part = None;
    }

    /// The assistant turn `turn`'s content goes in, started here when it has none since its last prompt.
    fn assistant(&mut self, turn: &str, at: Option<DateTime<Utc>>) -> usize {
        let ct = self.codex.entry(turn.to_string()).or_default();
        if let Some(i) = ct.part {
            return i;
        }
        ct.parts += 1;
        let uuid = (ct.parts == 1).then(|| turn.to_string());
        let i = self.push(turn, Kind::Assistant, uuid, at, Vec::new());
        self.codex.entry(turn.to_string()).or_default().part = Some(i);
        i
    }

    fn add(&mut self, turn: &str, at: Option<DateTime<Utc>>, part: Part) -> (usize, usize) {
        let i = self.assistant(turn, at);
        self.turns[i].parts.push(part);
        self.info[i].part_times.push(at);
        (i, self.turns[i].parts.len() - 1)
    }

    /// Record that turn `i` shows the rollout item `id`.
    fn carry(&mut self, i: usize, id: &str) {
        let items = &mut self.info[i].items;
        if !id.is_empty() && !items.iter().any(|have| have == id) {
            items.push(id.to_string());
        }
    }

    /// Place `call` last in `turn`'s assistant turn, numbered after the calls already there.
    fn call(&mut self, turn: &str, at: Option<DateTime<Utc>>, mut call: Call, info: CallRecord) -> (usize, usize) {
        let i = self.assistant(turn, at);
        call.k = self.turns[i].call_count() + 1;
        let id = call.id.clone();
        self.calls.insert(id.clone(), info);
        let placed = self.add(turn, at, Part::Call(call));
        self.step_usage.push_call(placed.0, placed.1, id);
        placed
    }

    fn item(&mut self, turn: &str, item: &Value, at: Option<DateTime<Utc>>) {
        let s = |k: &str| item.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let id = s("id");
        let failed = results::failed(item);
        let done = item.get("completed_at_ms").and_then(Value::as_i64).and_then(|ms| Utc.timestamp_millis_opt(ms).single()).or(at);
        let started = item.get("started_at_ms").and_then(Value::as_i64).and_then(|ms| Utc.timestamp_millis_opt(ms).single());
        let call = |id: String, name: &str, input: Value, text: String, images: usize| Call {
            k: 0,
            id,
            name: name.to_string(),
            input,
            result: Some(CallResult { text, is_error: failed, images }),
        };
        match s("type").as_str() {
            "UserMessage" => {
                let parts = user_parts(item.get("content"));
                let text: Vec<&str> = parts.iter().filter_map(|p| if let Part::Text(t) = p { Some(t.as_str()) } else { None }).collect();
                self.first_prompt.get_or_insert_with(|| text.join("\n"));
                self.prompt(turn, Some(id.clone()).filter(|i| !i.is_empty()), at, parts);
                self.carry(self.turns.len() - 1, &id);
            }
            // The question draws as its call: the raw one, or one a script made, which is on disk only as this item.
            "AgentMessage" if let Some(input) = super::ask_input(item) => {
                if !self.pending.contains_key(&id) && !self.placed.contains_key(&id) {
                    let info = CallRecord { started, completed: done, ..CallRecord::default() };
                    let (i, _) = self.call(turn, at, call(id.clone(), super::ASK_ASYNC, input, String::new(), 0), info);
                    self.carry(i, &id);
                }
            }
            "AgentMessage" => {
                // The message is what the user reads of the call that sent it.
                if self.pending.get(&id).is_some_and(|c| c.name == super::MESSAGE_ASYNC) {
                    self.pending.remove(&id);
                }
                let text = texts(item.get("content"), "Text");
                if !text.trim().is_empty() {
                    self.step_usage.add_prose(text.len());
                    let (i, _) = self.add(turn, at, Part::Text(text));
                    self.carry(i, &id);
                }
            }
            "Reasoning" => {
                let summary: Vec<&str> = item.get("summary_text").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
                if !summary.is_empty() {
                    let (i, _) = self.add(turn, at, Part::Note(summary.join("\n")));
                    self.carry(i, &id);
                }
            }
            "CommandExecution" => {
                let argv: Vec<&str> = item.get("command").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
                let cmd = match argv.as_slice() {
                    [_, flag, script] if flag.starts_with('-') => script.to_string(),
                    _ => argv.join(" "),
                };
                let input = json!({ "cmd": cmd, "cwd": file_path(&s("cwd")) });
                let took = item.get("duration").map(|d| {
                    let n = |k: &str| d.get(k).and_then(Value::as_i64).unwrap_or(0);
                    chrono::Duration::milliseconds(n("secs") * 1000 + n("nanos") / 1_000_000)
                });
                let info = CallRecord { started: done.zip(took).map(|(d, t)| d - t).or(started), completed: done, exit_code: results::exit_code(item), ..CallRecord::default() };
                let (i, _) = self.call(turn, at, call(id.clone(), "exec_command", input, results::text(item, ""), 0), info);
                self.carry(i, &id);
            }
            "FileChange" => {
                let out = results::text(item, "");
                let changes = item.get("changes").and_then(Value::as_object).cloned().unwrap_or_default();
                for (k, (path, change)) in changes.iter().enumerate() {
                    let field = |f: &str| change.get(f).and_then(Value::as_str).unwrap_or_default();
                    let diff = [field("unified_diff"), field("content")].into_iter().find(|d| !d.is_empty()).unwrap_or_default();
                    let input = json!({ "path": path, "kind": field("type"), "unified_diff": diff });
                    let info = CallRecord { started, completed: done, ..CallRecord::default() };
                    let (i, _) = self.call(turn, at, call(format!("{id}#{}", k + 1), "apply_patch", input, out.clone(), 0), info);
                    self.carry(i, &id);
                }
            }
            "ImageView" => {
                let info = CallRecord { started, completed: done, ..CallRecord::default() };
                let input = json!({ "path": file_path(&s("path")) });
                let (i, _) = self.call(turn, at, call(id.clone(), "view_image", input, results::text(item, ""), 1), info);
                self.carry(i, &id);
            }
            "ImageGeneration" => {
                let info = CallRecord { started, completed: done, ..CallRecord::default() };
                let input = results::image_gen_input(item);
                let has_image = !failed && (!s("saved_path").is_empty() || !s("result").is_empty());
                let (i, _) = self.call(turn, at, call(id.clone(), "image_generation", input, results::text(item, ""), usize::from(has_image)), info);
                self.carry(i, &id);
            }
            "Extension" if s("kind") == "web.search" => {
                let input = super::web_input(item);
                let info = CallRecord { started, completed: done, ..CallRecord::default() };
                let (i, _) = self.call(turn, at, call(id.clone(), "web__run", input, results::text(item, ""), 0), info);
                self.carry(i, &id);
            }
            // A tool a script called through `exec` is on disk only as this item; a raw call of the same id draws itself.
            "McpToolCall" if !self.pending.contains_key(&id) && !self.placed.contains_key(&id) => {
                let text = results::text(item, "");
                let input = item.get("arguments").cloned().unwrap_or(Value::Null);
                let info = CallRecord { started, completed: done, ..CallRecord::default() };
                let (i, _) = self.call(turn, at, call(id.clone(), &format!("mcp__{}__{}", s("server"), s("tool")), input, text, 0), info);
                self.carry(i, &id);
            }
            // `SubAgentActivity` and `CollabAgentToolCall` link or repeat a raw call.
            _ => {}
        }
    }

    fn raw_call(&mut self, p: &Value, at: Option<DateTime<Utc>>) {
        let s = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let name = s("name");
        let (Some(turn), false) = (self.active.clone(), SCRIPT_CALLS.contains(&name.as_str())) else { return };
        let input = match (p.get("arguments").and_then(Value::as_str), p.get("input")) {
            (Some(args), _) => serde_json::from_str::<Value>(args).unwrap_or_else(|_| json!({ "arguments": args })),
            (None, Some(Value::String(text))) => json!({ "input": text }),
            (None, Some(v)) => v.clone(),
            (None, None) => Value::Null,
        };
        let input = if name == "spawn_agent" { spawn_input(input) } else { input };
        self.pending.insert(s("call_id"), Pending { turn, name, input, at });
    }

    fn raw_output(&mut self, p: &Value, at: Option<DateTime<Utc>>) {
        let Some(call_id) = p.get("call_id").and_then(Value::as_str) else { return };
        let Some(c) = self.pending.remove(call_id) else { return };
        let text = match p.get("output") {
            Some(Value::String(t)) => t.clone(),
            Some(v @ Value::Array(_)) => texts(Some(v), "input_text"),
            Some(v) => v.to_string(),
            None => String::new(),
        };
        // Its result is a receipt (`{"accepted":true}`): the user's answer is a prompt of its own.
        let text = if c.name == super::ASK_ASYNC { String::new() } else { redact(&c.input, text) };
        if c.name == "spawn_agent" {
            let task = serde_json::from_str::<Value>(&text).ok().and_then(|v| v.get("task_name")?.as_str().map(str::to_string));
            if let Some(task) = task {
                self.spawned.insert(task, call_id.to_string());
            }
        }
        let info = CallRecord { started: c.at, completed: at, ..CallRecord::default() };
        let call = Call { k: 0, id: call_id.to_string(), name: c.name, input: c.input, result: Some(CallResult { text, is_error: false, images: 0 }) };
        let at_part = self.call(&c.turn, at, call, info);
        self.carry(at_part.0, call_id);
        self.placed.insert(call_id.to_string(), at_part);
    }

    /// A message between agents: a task or message to this one is a prompt; a spawned agent's final answer is the
    /// result of the call that spawned it.
    fn agent_message(&mut self, p: &Value, at: Option<DateTime<Utc>>) {
        let s = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let (author, recipient) = (s("author"), s("recipient"));
        if recipient != self.own {
            return;
        }
        let header = texts(p.get("content"), "input_text");
        let field = |name: &str| header.lines().find_map(|l| l.strip_prefix(name)).map(str::trim).unwrap_or_default().to_string();
        let payload = header.split_once("Payload:\n").map(|(_, rest)| rest.trim().to_string()).unwrap_or_default();
        let encrypted = p.get("content").and_then(Value::as_array).into_iter().flatten().any(|c| c.get("type").and_then(Value::as_str) == Some("encrypted_content"));
        let kind = field("Message Type:");
        if kind == "FINAL_ANSWER" {
            let place = self.spawned.get(&author).and_then(|call| self.placed.get(call)).copied();
            if let Some((i, j)) = place {
                if let Part::Call(Call { result: Some(r), .. }) = &mut self.turns[i].parts[j] {
                    r.text = payload;
                }
            }
            return;
        }
        let Some(turn) = self.active.clone() else { return };
        let what = if kind == "NEW_TASK" { "task" } else { "message" };
        let text = match (encrypted, payload.is_empty()) {
            (false, false) => payload,
            _ => format!("[{what} from {author} · text encrypted on disk]"),
        };
        let uuid = s("id").strip_prefix("amsg_").map(str::to_string);
        self.prompt(&turn, uuid, at, vec![Part::Text(text)]);
    }

    fn finish(mut self, meta: Meta, title: String, path: &Path, file_bytes: u64) -> Reading {
        // Calls still waiting for output are listed last in their turn, unanswered.
        let mut waiting: Vec<(String, Pending)> = self.pending.drain().collect();
        waiting.sort_by_key(|(_, c)| c.at);
        for (id, c) in waiting {
            let i = self.assistant(&c.turn, c.at);
            let k = self.turns[i].call_count() + 1;
            self.calls.insert(id.clone(), CallRecord { started: c.at, ..CallRecord::default() });
            self.turns[i].parts.push(Part::Call(Call { k, id, name: c.name, input: c.input, result: None }));
            self.info[i].part_times.push(c.at);
        }
        for (i, t) in self.turn_of.iter().enumerate() {
            let Some(ct) = self.codex.get(t) else { continue };
            if self.turns[i].kind == Kind::Assistant {
                self.info[i].record.model = ct.model.clone();
                self.info[i].record.effort = ct.effort.clone();
                self.info[i].fast = ct.fast;
            }
        }
        for ct in self.codex.values() {
            let Some(last) = ct.last else { continue };
            self.info[last].record.interrupted |= ct.aborted;
            self.info[last].forks_here = (ct.completed || ct.aborted) && self.turns[last].kind == Kind::Assistant;
        }
        let completions = self
            .completions
            .iter()
            .filter_map(|(t, at, ms)| Some(Completion { turn: self.codex.get(t)?.last?, at: *at, duration_ms: *ms }))
            .collect();
        let last = self.order.last().and_then(|t| self.codex.get(t));
        let ended = last.map(|ct| ct.completed);
        let running = last.is_some_and(|ct| !ct.completed && !ct.aborted);
        let efforts = self.efforts();
        assign_ids(&mut self.turns);
        let doc = Doc {
            session_id: meta.id.clone(),
            provider: Provider::Codex,
            title,
            path: path.to_path_buf(),
            cwd: meta.cwd.clone(),
            git_branch: meta.branch.clone(),
            models: self.models,
            efforts,
            file_bytes,
            segments: 1,
            abandoned: 0,
            turns: self.turns,
            origin: Origin::default(),
            forked_from: meta.forked_from.clone(),
        };
        let (context, last_at) = (self.context, self.last_at);
        Reading { doc, meta, turns: self.info, calls: self.calls, completions, ended, running, context, last_at }
    }
}

/// The `type: kind` parts' text, joined.
fn texts(content: Option<&Value>, kind: &str) -> String {
    let parts = content.and_then(Value::as_array).into_iter().flatten();
    let text: Vec<&str> = parts.filter(|c| c.get("type").and_then(Value::as_str) == Some(kind)).filter_map(|c| c.get("text")?.as_str()).collect();
    text.join("")
}

pub(super) fn image_parts(content: Option<&Value>) -> impl Iterator<Item = &Value> {
    content.and_then(Value::as_array).into_iter().flatten()
        .filter(|part| matches!(part["type"].as_str(), Some("local_image" | "image" | "input_image")))
}

/// A prompt's text, then a part per image it attached.
fn user_parts(content: Option<&Value>) -> Vec<Part> {
    let all = content.and_then(Value::as_array).into_iter().flatten();
    let text: Vec<_> = all.filter(|p| p["type"] == "text").filter_map(|p| p["text"].as_str()).collect();
    std::iter::once(Part::Text(text.join("\n"))).chain(image_parts(content).map(|_| Part::Image)).collect()
}
