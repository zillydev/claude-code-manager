//! What a session's rows need beyond the reader's `Doc`, read from what each CLI records.
//! Each provider fills one [`Facts`]; [`crate::rows::build`] owns every rule the two share.

use std::collections::{BTreeSet, HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use claude_code_manager_core::session::event::{AssistantEvent, Block, Event, MessageContent, UserBlock};
use claude_code_manager_core::session::reader::{call_path, op, tool, Doc, Kind, Op, Turn};
use claude_code_manager_core::session::render::UsageOnce;
use claude_code_manager_core::session::{tree, Session};
use claude_code_manager_core::store::agy::transcript::{
    backgrounded, spawned_conversation, system_body, Loaded, Pairing, CANCELED_TEXT,
};
use claude_code_manager_core::store::agy::{split_model_effort, strip_step_timestamps, DbStep, Progress, StepKind, StepLine};
use claude_code_manager_core::store::paths;

use crate::derive;
use crate::rows::{iso, EventRow};

const EVENT_CAP: usize = 400;
/// The scalar facts of Claude Code's structured result that `calls.meta` keeps.
const META_KEYS: &[&str] = &[
    "interrupted",
    "timedOutAfterMs",
    "persistedOutputSize",
    "backgroundTaskId",
    "agentId",
    "resolvedModel",
    "isAsync",
    "workflowName",
    "userModified",
];

/// What a session's rows need beyond its `Doc`.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub cwd: Option<String>,
    pub branch: Option<String>,
    /// The session a fork names as its source.
    pub stamp: Option<String>,
    pub versions: Vec<String>,
    /// One per `Doc` turn, in order.
    pub turns: Vec<TurnFacts>,
    /// By the call's id.
    pub calls: HashMap<String, CallFacts>,
    /// Harness events, each after the turn it follows.
    pub events: Vec<EventRow>,
    /// Usage no turn carries (an Antigravity checkpoint's), added to the session's totals; a slot
    /// the provider does not report is `None`, and so is the session's total for it.
    pub tokens: [Option<u64>; 4],
}

#[derive(Debug, Clone, Default)]
pub struct TurnFacts {
    /// The content key's timestamp at full precision.
    pub key_ts: Option<DateTime<Utc>>,
    /// The key hashes the turn's text and calls too, as a timestamp that may repeat does not tell turns apart.
    pub key_content: bool,
    /// The turn is only an interrupt marker: its kind is `interrupt`.
    pub marker: bool,
    pub interrupted: bool,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub skill: Option<String>,
    pub version: Option<String>,
    pub source: Option<String>,
    /// input, output, cache write, cache read; `None` for a turn that is not the assistant's.
    pub tokens: Option<[Option<u64>; 4]>,
}

#[derive(Debug, Clone, Default)]
pub struct CallFacts {
    pub called: Option<DateTime<Utc>>,
    pub answered: Option<DateTime<Utc>>,
    /// `None` leaves it to the result's text.
    pub rejected: Option<bool>,
    pub meta: Map<String, Value>,
    /// One per question, in order; `None` where there is no answer.
    pub answers: Option<Vec<Option<String>>>,
}

/// Claude Code's structured result for each call whose line holds that result alone.
fn structured_results(events: &[Event]) -> HashMap<&str, &Value> {
    let mut out = HashMap::new();
    for ev in events {
        let Event::User(u) = ev else { continue };
        let MessageContent::Blocks(blocks) = &u.message.content else { continue };
        let ids: Vec<&str> = blocks
            .iter()
            .filter_map(|b| match b {
                UserBlock::ToolResult { tool_use_id, .. } => Some(tool_use_id.as_str()),
                _ => None,
            })
            .collect();
        for id in &ids {
            match u.tool_use_result.as_ref().filter(|_| ids.len() == 1) {
                Some(s) => out.insert(*id, s),
                None => out.remove(id),
            };
        }
    }
    out
}

fn call_facts(events: &[Event], doc: &Doc) -> HashMap<String, CallFacts> {
    let mut facts: HashMap<String, CallFacts> = HashMap::new();
    for ev in events {
        match ev {
            Event::Assistant(a) => {
                for b in &a.message.content {
                    if let Block::ToolUse { id, .. } = b {
                        facts.entry(id.clone()).or_default().called = a.timestamp;
                    }
                }
            }
            Event::User(u) => {
                let MessageContent::Blocks(blocks) = &u.message.content else { continue };
                for b in blocks {
                    if let UserBlock::ToolResult { tool_use_id, .. } = b {
                        facts.entry(tool_use_id.clone()).or_default().answered = u.timestamp;
                    }
                }
            }
            _ => {}
        }
    }
    let structured = structured_results(events);
    for c in doc.turns.iter().flat_map(Turn::calls) {
        let Some(s) = structured.get(c.id.as_str()).and_then(|s| s.as_object()) else { continue };
        let f = facts.entry(c.id.clone()).or_default();
        f.meta = META_KEYS.iter().filter_map(|k| Some((k.to_string(), s.get(*k).filter(|v| !v.is_null())?.clone()))).collect();
        let answers = s.get("answers").and_then(Value::as_object);
        let questions = c.input.get("questions").and_then(Value::as_array);
        if let Some(questions) = questions {
            f.answers = Some(
                questions
                    .iter()
                    .map(|q| {
                        let question = q.get("question").and_then(Value::as_str).unwrap_or_default();
                        answers.and_then(|a| a.get(question)).map(|a| match a {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        })
                    })
                    .collect(),
            );
        }
    }
    facts
}

/// The harness event a raw line records, as its type and fields.
fn harness_event(ev: &Event) -> Option<(&'static str, Value)> {
    match ev {
        Event::System(s) => match s.subtype.as_deref()? {
            "turn_duration" => Some(("turn_duration", json!({ "durationMs": s.duration_ms, "messageCount": s.message_count }))),
            "stop_hook_summary" => Some((
                "stop_hook",
                json!({
                    "hookInfos": s.hook_infos,
                    "hookErrors": s.hook_errors,
                    "preventedContinuation": s.prevented_continuation,
                    "stopReason": s.stop_reason,
                }),
            )),
            "compact_boundary" => {
                let c = s.compact.as_ref();
                Some((
                    "compaction",
                    json!({
                        "trigger": c.and_then(|c| c.trigger.clone()),
                        "preTokens": c.and_then(|c| c.pre_tokens),
                        "postTokens": c.and_then(|c| c.post_tokens),
                        "durationMs": c.and_then(|c| c.duration_ms),
                    }),
                ))
            }
            "model_refusal_fallback" | "model_refusal_no_fallback" => Some((
                "refusal",
                json!({
                    "originalModel": s.original_model,
                    "fallbackModel": s.fallback_model,
                    "category": s.refusal_category,
                    "explanation": s.refusal_explanation,
                }),
            )),
            _ => None,
        },
        Event::Attachment(a) => {
            let kind = a.attachment.get("type").and_then(Value::as_str)?;
            let field = |k: &str| a.attachment.get(k).cloned().unwrap_or(Value::Null);
            match kind {
                "plan_mode_exit" => Some(("plan_exit", json!({ "planFilePath": field("planFilePath"), "planExists": field("planExists") }))),
                "edited_text_file" => Some(("edited_file", json!({ "filename": field("filename") }))),
                // The context a hook injected is the conversation's, not an event's.
                "hook_additional_context" => None,
                _ => {
                    let outcome = kind.strip_prefix("hook_")?;
                    let mut data = a.attachment.as_object()?.clone();
                    data.remove("type");
                    data.insert("outcome".to_string(), json!(outcome));
                    Some(("hook", Value::Object(data)))
                }
            }
        }
        Event::PrLink(p) => Some(("pr_link", json!({ "prNumber": p.number, "prUrl": p.url, "prRepository": p.repository }))),
        _ => None,
    }
}

/// A message the session rewound away from, as the reader counts them.
fn rewound(ev: &Event, on_path: &HashSet<Uuid>) -> bool {
    let message = match ev {
        Event::Assistant(a) => !a.is_sidechain,
        Event::User(u) => {
            let results_only = matches!(&u.message.content, MessageContent::Blocks(b)
                if !b.is_empty() && b.iter().all(|b| matches!(b, UserBlock::ToolResult { .. })));
            !u.is_sidechain && !ev.hidden_from_transcript() && !results_only
        }
        _ => false,
    };
    message && ev.uuid().is_some_and(|u| !on_path.contains(&u))
}

/// Harness events in file order, each placed after the turn it follows. Events on a rewound branch are left out.
fn event_rows(session: &Session, doc: &Doc) -> Vec<EventRow> {
    let turn_of: HashMap<Uuid, usize> =
        doc.turns.iter().flat_map(|t| t.uuids.iter().filter_map(|u| Some((Uuid::parse_str(u).ok()?, t.n)))).collect();
    let by_uuid: HashMap<Uuid, &Event> = session.events.iter().filter_map(|e| Some((e.uuid()?, e))).collect();
    let on_path: HashSet<Uuid> =
        tree::segments_with_leaf(&session.events, session.leaf).iter().flatten().filter_map(|e| e.uuid()).collect();
    let parent = |ev: &Event| match ev {
        Event::System(s) => s.parent_uuid.or(s.logical_parent_uuid),
        other => other.parent_uuid(),
    };

    let mut rows: Vec<EventRow> = Vec::new();
    let mut seen_prs: HashSet<String> = HashSet::new();
    let mut last_n: Option<usize> = None;
    for ev in &session.events {
        if let Some(n) = ev.uuid().and_then(|u| turn_of.get(&u)) {
            last_n = Some(*n);
        }
        let Some((kind, data)) = harness_event(ev) else { continue };
        if let Event::PrLink(p) = ev {
            if !seen_prs.insert(p.url.clone().unwrap_or_default()) {
                continue;
            }
        }
        // Walk up to the nearest line a turn shows; a rewound message on the way means the event went with it.
        let mut n = last_n;
        let mut cur = parent(ev);
        let mut dropped = false;
        for _ in 0..10_000 {
            let Some(u) = cur else { break };
            if let Some(found) = turn_of.get(&u) {
                n = Some(*found);
                break;
            }
            let Some(up) = by_uuid.get(&u) else { break };
            if rewound(up, &on_path) {
                dropped = true;
                break;
            }
            cur = parent(up);
        }
        if dropped {
            continue;
        }
        let ts = match ev {
            Event::PrLink(p) => p.timestamp,
            other => other.timestamp(),
        };
        rows.push(EventRow { n, ts: ts.map(iso), kind, data: derive::cap_strings(&data, EVENT_CAP).to_string() });
    }
    rows
}

/// The directory the session was started in: the cwd whose encoding names its project directory.
fn started_in(events: &[Event], dir_name: &str) -> Option<String> {
    let mut first: Option<&str> = None;
    let mut seen: HashSet<&str> = HashSet::new();
    for cwd in events.iter().filter_map(Event::cwd) {
        if !seen.insert(cwd) {
            continue;
        }
        if paths::encode_project_dir(cwd) == dir_name {
            return Some(cwd.to_string());
        }
        first.get_or_insert(cwd);
    }
    first.map(str::to_string)
}

fn first_assistant<'a, T>(events: &[&'a AssistantEvent], pick: impl Fn(&'a AssistantEvent) -> Option<T>) -> Option<T> {
    events.iter().find_map(|a| pick(a))
}

/// What Claude Code's raw lines say. `dir_name` is the session's project directory's name.
pub fn claude(session: &Session, doc: &Doc, dir_name: &str) -> Facts {
    let by_uuid: HashMap<Uuid, &Event> = session.events.iter().filter_map(|e| Some((e.uuid()?, e))).collect();
    let mut usage = UsageOnce::default();
    let turns = doc
        .turns
        .iter()
        .map(|turn| {
            let lines: Vec<&Event> = turn.uuids.iter().filter_map(|u| by_uuid.get(&Uuid::parse_str(u).ok()?).copied()).collect();
            let head = lines.first().copied();
            let assistants: Vec<&AssistantEvent> = lines
                .iter()
                .filter_map(|e| match e {
                    Event::Assistant(a) => Some(a),
                    _ => None,
                })
                .collect();
            let marker = turn.kind == Kind::User && turn.prose().starts_with("[Request interrupted by user");
            let tokens = (turn.kind == Kind::Assistant).then(|| {
                let mut sum = [0u64; 4];
                for u in assistants.iter().filter_map(|a| usage.take(a)) {
                    let line = [u.input_tokens, u.output_tokens, u.cache_creation_input_tokens, u.cache_read_input_tokens];
                    for i in 0..4 {
                        sum[i] += line[i];
                    }
                }
                sum.map(Some)
            });
            let source = match head {
                Some(Event::User(u)) if turn.kind.is_user_side() && !marker => u.prompt_source.clone(),
                // A prompt typed while the agent worked is delivered as a queued attachment, with no source of its own.
                Some(Event::Attachment(_)) if turn.kind.is_user_side() => Some("queued".to_string()),
                _ => None,
            };
            let version = match head {
                Some(Event::User(u)) => u.version.clone(),
                Some(Event::Assistant(a)) => a.version.clone(),
                _ => None,
            };
            TurnFacts {
                key_ts: turn.ts,
                key_content: true,
                marker,
                interrupted: marker,
                model: first_assistant(&assistants, |a| a.message.model.clone()),
                effort: first_assistant(&assistants, |a| a.turn_effort().map(str::to_string)),
                skill: assistants.first().and_then(|a| a.attribution_skill.clone()),
                version,
                source,
                tokens,
            }
        })
        .collect();
    let versions: BTreeSet<&str> = session
        .events
        .iter()
        .filter_map(|e| match e {
            Event::User(u) => u.version.as_deref(),
            Event::Assistant(a) => a.version.as_deref(),
            _ => None,
        })
        .collect();
    Facts {
        cwd: started_in(&session.events, dir_name),
        branch: session.events.iter().rev().filter_map(Event::git_branch).find(|b| !b.is_empty() && *b != "HEAD").map(str::to_string),
        stamp: session.events.iter().rev().find_map(Event::forked_from_session).map(str::to_string),
        versions: versions.into_iter().map(str::to_string).collect(),
        turns,
        calls: call_facts(&session.events, doc),
        events: event_rows(session, doc),
        tokens: [Some(0); 4],
    }
}

/// One Antigravity step: its exported line, its database row, or both.
#[derive(Clone, Copy, Default)]
struct AgyStep<'a> {
    line: Option<&'a StepLine>,
    row: Option<&'a DbStep>,
}

impl AgyStep<'_> {
    fn kind(&self) -> Option<StepKind> {
        self.line.map(StepLine::step_kind).or_else(|| self.row.map(DbStep::kind))
    }

    /// The database's creation time to the nanosecond, else the export's to the second.
    fn created(&self) -> Option<DateTime<Utc>> {
        self.row.and_then(|r| r.created_at).or_else(|| self.line.and_then(|l| l.created_at))
    }

    /// The row is updated in place after the line was exported, so where it has settled it wins.
    fn progress(&self) -> Progress {
        match self.row.map(|r| Progress::of_db(r.status)) {
            Some(p) if p != Progress::Pending => p,
            _ => self.line.map_or(Progress::Pending, |l| Progress::of_line(&l.status)),
        }
    }
}

/// What `agy` writes when the user declines a call at the permission prompt; the reason they type is their next prompt.
const DECLINED: &str = "user denied permission to ";
/// The first line of a system step a hook injected: `… injected by a <event> hook:`.
const HOOK_INJECTED: &str = "The following system message was injected by a ";

fn skill_read(path: &str) -> Option<&str> {
    let dir = path.strip_suffix("/SKILL.md")?;
    let (parent, name) = dir.rsplit_once('/')?;
    (parent.ends_with("/skills") && !name.is_empty()).then_some(name)
}

/// What an Antigravity session's database and export say. `turn_steps` holds each `Doc` turn's step indices.
pub fn agy(loaded: &Loaded, doc: &Doc, turn_steps: &[Vec<u64>]) -> Facts {
    let mut steps: std::collections::BTreeMap<u64, AgyStep> = std::collections::BTreeMap::new();
    for line in &loaded.lines {
        steps.entry(line.step_index).or_default().line = Some(line);
    }
    for (idx, row) in loaded.db.iter().flat_map(|d| &d.steps) {
        steps.entry(*idx).or_default().row = Some(row);
    }
    let step = |idx: &u64| steps.get(idx).copied().unwrap_or_default();
    let usage = |l: &StepLine| [Some(l.input_tokens), Some(l.output_tokens), None, Some(l.cache_read_tokens)];
    let add = |sum: &mut [Option<u64>; 4], u: [Option<u64>; 4]| {
        for (s, n) in sum.iter_mut().zip(u) {
            *s = match (*s, n) {
                (Some(a), Some(b)) => Some(a + b),
                _ => None,
            };
        }
    };

    let mut skill: Option<String> = None;
    let mut turns: Vec<TurnFacts> = Vec::with_capacity(doc.turns.len());
    for (turn, idxs) in doc.turns.iter().zip(turn_steps.iter().chain(std::iter::repeat(&Vec::new()))) {
        let of = || idxs.iter().map(step);
        let planners = || of().filter(|s| s.kind() == Some(StepKind::Planner)).filter_map(|s| s.line);
        if turn.kind.is_user_side() || turn.kind.is_notice() {
            skill = None;
        }
        let read_skills: Vec<&str> = turn
            .calls()
            .filter(|c| op(&c.name) == Some(Op::Read))
            .filter_map(|c| skill_read(call_path(&c.input)?))
            .collect();
        let turn_skill = (turn.kind == Kind::Assistant).then(|| read_skills.first().map(|s| s.to_string()).or(skill.clone())).flatten();
        if let Some(last) = read_skills.last() {
            skill = Some(last.to_string());
        }
        let model = planners().map(|l| l.model.as_str()).find(|m| !m.is_empty()).map(split_model_effort);
        let head = of().next();
        // A fork copies a step with its creation time to the nanosecond, so that time names the turn it starts in any
        // session, even where the fork cut the turn short. Only the export's time, cut to the second, may repeat.
        let db_time = head.and_then(|s| s.row).and_then(|r| r.created_at);
        turns.push(TurnFacts {
            key_ts: db_time.or_else(|| head.and_then(|s| s.created())),
            key_content: db_time.is_none(),
            marker: turn.kind == Kind::ApiError && turn.prose() == CANCELED_TEXT,
            // Declining a call stops the reply as Esc does.
            interrupted: of().any(|s| s.progress() == Progress::Canceled)
                || turn.calls().any(|c| c.result.as_ref().is_some_and(|r| r.is_error && r.text.contains(DECLINED))),
            model: model.map(|(m, _)| m.to_string()).filter(|m| !m.is_empty()),
            effort: model.and_then(|(_, e)| e).map(str::to_string),
            skill: turn_skill,
            version: None,
            source: head.filter(|_| turn.kind.is_user_side()).and_then(|s| match s.line?.source.as_str() {
                _ if s.row.is_some_and(|r| r.injected) => Some("queued".to_string()),
                "USER_EXPLICIT" => Some("typed".to_string()),
                _ => None,
            }),
            tokens: (turn.kind == Kind::Assistant).then(|| {
                let mut sum = [Some(0); 4];
                for l in planners() {
                    add(&mut sum, usage(l));
                }
                sum
            }),
        });
    }

    let pairing = Pairing::of(loaded);
    let background = backgrounded(loaded);
    let mut calls: HashMap<String, CallFacts> = HashMap::new();
    for (planner, ids) in &pairing.call_ids {
        for id in ids {
            calls.entry(id.clone()).or_default().called = step(planner).created();
        }
    }
    for (result, id) in &pairing.result_call {
        let s = step(result);
        let f = calls.entry(id.clone()).or_default();
        f.called = s.created().or(f.called);
        f.answered = s.row.and_then(|r| r.completed_at);
        if s.progress() == Progress::Canceled {
            f.rejected = Some(true);
        }
        // The export's line says so the moment the command goes on in the background; a task notice, once it ends.
        let went_on = s.line.is_some_and(|l| strip_step_timestamps(&l.content).starts_with("Tool is running as a background task"));
        if went_on || background.contains(result) {
            f.meta.insert("isAsync".to_string(), json!(true));
        }
    }
    for c in doc.turns.iter().flat_map(Turn::calls) {
        let Some(result) = &c.result else { continue };
        let f = calls.entry(c.id.clone()).or_default();
        if result.is_error && result.text.contains(DECLINED) {
            f.rejected = Some(true);
        }
        match op(&c.name) {
            Some(Op::Agent) => {
                if let Some(child) = spawned_conversation(&result.text) {
                    f.meta.insert("agentId".to_string(), json!(child));
                }
            }
            Some(Op::Ask) => {
                let questions: Vec<&str> = c
                    .input
                    .get("questions")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|q| q.get("question").and_then(Value::as_str).unwrap_or_default())
                    .collect();
                let answers = tool::answers(&result.text, &questions);
                if answers.skipped {
                    f.rejected = Some(true);
                }
                f.answers = Some(answers.values);
            }
            _ => {}
        }
    }

    // Each event follows the turn holding the last step before it.
    let turn_of: HashMap<u64, usize> =
        doc.turns.iter().zip(turn_steps).flat_map(|(t, idxs)| idxs.iter().map(move |i| (*i, t.n))).collect();
    let before = |idx: u64| steps.range(..idx).rev().find_map(|(i, _)| turn_of.get(i).copied());
    let mut events: Vec<EventRow> = Vec::new();
    let mut runs: Vec<(String, Vec<u64>)> = Vec::new();
    for (idx, s) in &steps {
        let Some(run) = s.row.and_then(|r| r.execution.as_ref()) else { continue };
        match runs.iter_mut().find(|(r, _)| r == run) {
            Some((_, idxs)) => idxs.push(*idx),
            None => runs.push((run.clone(), vec![*idx])),
        }
    }
    let triggers: HashSet<usize> = doc.turns.iter().filter(|t| t.kind.is_user_side() || t.kind.is_notice()).map(|t| t.n).collect();
    for (_, idxs) in &runs {
        // A run starts at a prompt, or at the notice a background task, subagent or peer sent.
        let Some(trigger) = idxs.iter().find(|i| turn_of.get(i).is_some_and(|n| triggers.contains(n))) else { continue };
        let first = idxs.iter().filter_map(|i| step(i).created()).min();
        let last = idxs.iter().filter_map(|i| step(i).row.and_then(|r| r.completed_at).or_else(|| step(i).created())).max();
        let (Some(first), Some(last)) = (first, last) else { continue };
        let data = json!({ "durationMs": (last - first).num_milliseconds(), "messageCount": idxs.len() });
        events.push(EventRow { n: turn_of.get(trigger).copied(), ts: Some(iso(last)), kind: "turn_duration", data: data.to_string() });
    }
    let mut extra = [Some(0), Some(0), None, Some(0)];
    let mut context: Option<u64> = None;
    for (idx, s) in &steps {
        let Some(line) = s.line else { continue };
        match line.step_kind() {
            StepKind::SystemMessage if line.source == "SYSTEM_SDK" => {
                let body = system_body(&line.content);
                let Some((event, text)) = body.strip_prefix(HOOK_INJECTED).and_then(|r| r.split_once(" hook:")) else { continue };
                let data = json!({ "hookName": event, "hookEvent": event, "outcome": "success", "stdout": text.trim() });
                let data = derive::cap_strings(&data, EVENT_CAP).to_string();
                events.push(EventRow { n: turn_of.get(idx).copied().or_else(|| before(*idx)), ts: s.created().map(iso), kind: "hook", data });
            }
            StepKind::Planner => context = Some(line.input_tokens + line.cache_read_tokens),
            StepKind::Checkpoint => {
                add(&mut extra, usage(line));
                let data = json!({ "trigger": null, "preTokens": context, "postTokens": null, "durationMs": null });
                events.push(EventRow { n: before(*idx), ts: s.created().map(iso), kind: "compaction", data: data.to_string() });
            }
            _ => {}
        }
    }
    events.sort_by(|a, b| a.ts.cmp(&b.ts));

    let meta = loaded.db.as_ref().map(|d| &d.meta);
    Facts {
        cwd: doc.cwd.clone(),
        branch: doc.git_branch.clone(),
        stamp: meta.and_then(|m| m.fork).map(|(parent, _)| parent.to_string()),
        versions: Vec::new(),
        turns,
        calls,
        events,
        tokens: extra,
    }
}
