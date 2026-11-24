//! One session's rows, built from the reader's `Doc` and the harness facts on the raw lines.
//! Everything here depends on that session's file alone.

use std::collections::{BTreeSet, HashMap, HashSet};

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use claude_code_manager_core::session::event::{AssistantEvent, Block, Event, MessageContent, UserBlock};
use claude_code_manager_core::session::reader::view::{self, Detail, Opts, Zone};
use claude_code_manager_core::session::reader::{call_summary, input_text, Doc, Kind, Part, Turn};
use claude_code_manager_core::session::render::UsageOnce;
use claude_code_manager_core::session::{tree, Session};
use claude_code_manager_core::store::paths;

use crate::derive;

const INPUT_CAP: usize = 500;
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

pub fn iso(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}

#[derive(Debug, Clone, PartialEq)]
pub struct TurnRow {
    pub n: usize,
    pub id: String,
    pub ts: Option<String>,
    pub kind: &'static str,
    pub text: String,
    pub chars: usize,
    pub key: Option<i64>,
    pub reply_n: Option<usize>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub skill: Option<String>,
    pub version: Option<String>,
    pub source: Option<String>,
    pub after_interrupt: Option<bool>,
    pub calls: usize,
    pub failed: usize,
    /// input, output, cache write, cache read; `None` for a turn that is not the assistant's.
    pub tokens: Option<[u64; 4]>,
    /// Where the turn's last text part starts in `text`, in characters.
    pub closing_at: Option<usize>,
    /// For a prompt: the assistant turn whose closing text it answers.
    pub prev_a: Option<usize>,
    /// For a prompt: the last call made in the reply it answers, as `(n, k)`.
    pub last_call: Option<(usize, usize)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CallRow {
    pub n: usize,
    pub k: usize,
    pub ts: Option<String>,
    pub tool: String,
    pub summary: String,
    pub input: String,
    pub input_chars: usize,
    pub program: Option<String>,
    pub programs: Option<String>,
    pub path: Option<String>,
    pub is_error: Option<bool>,
    pub rejected: bool,
    pub signature: Option<String>,
    pub result_head: Option<String>,
    pub result_tail: Option<String>,
    pub result_chars: Option<usize>,
    pub result_lines: Option<usize>,
    pub duration_ms: Option<i64>,
    pub meta: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReplyRow {
    /// The trigger's turn.
    pub n: usize,
    /// `prompt` or `task`.
    pub trigger: &'static str,
    pub turns: usize,
    pub calls: usize,
    pub failed: usize,
    pub out_tok: u64,
    pub duration_ms: Option<i64>,
    /// The last of its turns that holds text.
    pub closing_n: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QuestionRow {
    pub n: usize,
    pub k: usize,
    pub q: usize,
    pub ts: Option<String>,
    pub header: Option<String>,
    pub question: String,
    pub options: String,
    pub answer: Option<String>,
    pub rejected: bool,
    pub wait_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EventRow {
    /// The turn the event follows; `None` before the first turn.
    pub n: Option<usize>,
    pub ts: Option<String>,
    pub kind: &'static str,
    pub data: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SessionRows {
    pub cwd: Option<String>,
    pub project: Option<String>,
    pub branch: Option<String>,
    pub title: String,
    pub started: Option<String>,
    pub ended: Option<String>,
    pub prompts: usize,
    pub calls: usize,
    pub failed: usize,
    pub compactions: usize,
    pub abandoned: usize,
    pub subagents: usize,
    pub workflows: usize,
    pub tokens: [u64; 4],
    pub read_chars: usize,
    /// The session a `forkedFrom` stamp names.
    pub stamp: Option<String>,
    pub versions: Vec<String>,
    pub turn_rows: Vec<TurnRow>,
    pub call_rows: Vec<CallRow>,
    pub reply_rows: Vec<ReplyRow>,
    pub question_rows: Vec<QuestionRow>,
    pub event_rows: Vec<EventRow>,
}

/// What the raw lines say about one tool call beyond what the `Doc` holds.
#[derive(Default)]
struct CallFacts<'a> {
    called: Option<DateTime<Utc>>,
    answered: Option<DateTime<Utc>>,
    /// Claude Code's structured result, when its line holds this result alone.
    structured: Option<&'a Value>,
}

fn call_facts(events: &[Event]) -> HashMap<&str, CallFacts<'_>> {
    let mut facts: HashMap<&str, CallFacts> = HashMap::new();
    for ev in events {
        match ev {
            Event::Assistant(a) => {
                for b in &a.message.content {
                    if let Block::ToolUse { id, .. } = b {
                        facts.entry(id.as_str()).or_default().called = a.timestamp;
                    }
                }
            }
            Event::User(u) => {
                let MessageContent::Blocks(blocks) = &u.message.content else { continue };
                let ids: Vec<&str> = blocks
                    .iter()
                    .filter_map(|b| match b {
                        UserBlock::ToolResult { tool_use_id, .. } => Some(tool_use_id.as_str()),
                        _ => None,
                    })
                    .collect();
                for id in &ids {
                    let f = facts.entry(id).or_default();
                    f.answered = u.timestamp;
                    f.structured = u.tool_use_result.as_ref().filter(|_| ids.len() == 1);
                }
            }
            _ => {}
        }
    }
    facts
}

fn turn_text(turn: &Turn) -> String {
    match turn.kind {
        Kind::Bash => turn.calls().next().map(|c| input_text(&c.name, &c.input)).unwrap_or_default(),
        Kind::Task => {
            let Some(c) = turn.calls().next() else { return String::new() };
            let report = c.result.as_ref().map_or("", |r| r.text.as_str());
            format!("{}\n{report}", input_text(&c.name, &c.input)).trim_end().to_string()
        }
        _ => turn.prose(),
    }
}

/// Where the last text part starts in the turn's prose, and whether the turn ends on it.
fn closing(turn: &Turn) -> (Option<usize>, bool) {
    let mut at = None;
    let mut offset = 0usize;
    let mut ends_on_text = false;
    for part in &turn.parts {
        match part {
            Part::Text(t) => {
                if at.is_some() {
                    offset += 1;
                }
                at = Some(offset);
                offset += t.chars().count();
                ends_on_text = true;
            }
            Part::Call(_) => ends_on_text = false,
            Part::Note(_) | Part::Image => {}
        }
    }
    (at, ends_on_text)
}

fn call_row(turn: &Turn, c: &claude_code_manager_core::session::reader::Call, facts: Option<&CallFacts>) -> CallRow {
    let field = |k: &str| c.input.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
    let programs = (c.name == "Bash").then(|| derive::programs(field("command").unwrap_or_default()));
    let failed = c.result.as_ref().is_some_and(|r| r.is_error);
    let caps = c.result.as_ref().map(|r| derive::result_caps(&r.text, failed));
    let called = facts.and_then(|f| f.called).or(turn.ts);
    let duration_ms = facts.and_then(|f| Some((f.answered? - f.called?).num_milliseconds()));
    let meta: Map<String, Value> = facts
        .and_then(|f| f.structured)
        .and_then(Value::as_object)
        .map(|o| META_KEYS.iter().filter_map(|k| Some((k.to_string(), o.get(*k).filter(|v| !v.is_null())?.clone()))).collect())
        .unwrap_or_default();
    CallRow {
        n: turn.n,
        k: c.k,
        ts: called.map(iso),
        tool: c.name.clone(),
        summary: call_summary(&c.name, &c.input),
        input: derive::cap_strings(&c.input, INPUT_CAP).to_string(),
        input_chars: input_text(&c.name, &c.input).chars().count(),
        program: programs.as_deref().and_then(derive::program).map(str::to_string),
        programs: programs.as_ref().map(|p| json!(p).to_string()),
        path: field("file_path").or_else(|| field("notebook_path")).or_else(|| field("path")).map(str::to_string),
        is_error: c.result.as_ref().map(|r| r.is_error),
        rejected: c.result.as_ref().is_some_and(|r| derive::rejected(&r.text)),
        signature: c.result.as_ref().filter(|r| failed && !derive::rejected(&r.text)).and_then(|r| derive::signature(&r.text)),
        result_head: caps.as_ref().map(|(h, _)| h.clone()),
        result_tail: caps.and_then(|(_, t)| t),
        result_chars: c.result.as_ref().map(|r| r.text.chars().count()),
        result_lines: c.result.as_ref().map(|r| r.text.lines().count()),
        duration_ms,
        meta: (!meta.is_empty()).then(|| Value::Object(meta).to_string()),
    }
}

fn question_rows(call: &CallRow, input: &Value, structured: Option<&Value>) -> Vec<QuestionRow> {
    let answers = structured.and_then(|s| s.get("answers")).and_then(Value::as_object);
    let Some(questions) = input.get("questions").and_then(Value::as_array) else { return Vec::new() };
    questions
        .iter()
        .enumerate()
        .map(|(i, q)| {
            let question = q.get("question").and_then(Value::as_str).unwrap_or_default().to_string();
            let labels: Vec<&Value> =
                q.get("options").and_then(Value::as_array).into_iter().flatten().filter_map(|o| o.get("label")).collect();
            let answer = answers.and_then(|a| a.get(&question)).map(|a| match a {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            });
            QuestionRow {
                n: call.n,
                k: call.k,
                q: i + 1,
                ts: call.ts.clone(),
                header: q.get("header").and_then(Value::as_str).map(str::to_string),
                question,
                options: json!(labels).to_string(),
                answer,
                rejected: call.rejected,
                wait_ms: call.duration_ms,
            }
        })
        .collect()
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

/// Replies, and for each turn the trigger it answers; for each prompt, what it answers.
fn link_replies(turns: &mut [TurnRow], closings: &[(Option<usize>, bool)], last_calls: &[Option<usize>]) -> Vec<ReplyRow> {
    let mut replies: Vec<ReplyRow> = Vec::new();
    let mut open = false;
    // The reply since the last trigger: its last assistant turn (and whether that ended on text) and last call.
    let mut last_a: Option<(usize, bool)> = None;
    let mut last_call: Option<(usize, usize)> = None;
    let mut interrupted = false;
    for (i, t) in turns.iter_mut().enumerate() {
        let trigger = match t.kind {
            "user" | "command" | "bash" => Some("prompt"),
            "task" => Some("task"),
            _ => None,
        };
        if let Some(trigger) = trigger {
            if trigger == "prompt" {
                t.after_interrupt = Some(interrupted);
                t.prev_a = last_a.filter(|(_, ends_on_text)| *ends_on_text).map(|(n, _)| n);
                t.last_call = last_call;
            }
            replies.push(ReplyRow { n: t.n, trigger, turns: 0, calls: 0, failed: 0, out_tok: 0, duration_ms: None, closing_n: None });
            (open, last_a, last_call, interrupted) = (true, None, None, false);
            continue;
        }
        if t.kind == "interrupt" {
            interrupted = true;
        }
        if !open {
            continue;
        }
        let reply = replies.last_mut().expect("open means a reply was pushed");
        t.reply_n = Some(reply.n);
        if t.kind == "assistant" {
            reply.turns += 1;
            reply.calls += t.calls;
            reply.failed += t.failed;
            reply.out_tok += t.tokens.map_or(0, |u| u[1]);
            if closings[i].0.is_some() {
                reply.closing_n = Some(t.n);
            }
            last_a = Some((t.n, closings[i].1));
            if let Some(k) = last_calls[i] {
                last_call = Some((t.n, k));
            }
            interrupted = false;
        }
    }
    replies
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

/// Every row of one session. `dir_name` is its project directory's name.
pub fn build(session: &Session, dir_name: &str) -> SessionRows {
    let doc = Doc::from_session(session);
    let by_uuid: HashMap<Uuid, &Event> = session.events.iter().filter_map(|e| Some((e.uuid()?, e))).collect();
    let facts = call_facts(&session.events);
    let mut usage = UsageOnce::default();

    let mut turn_rows: Vec<TurnRow> = Vec::with_capacity(doc.turns.len());
    let mut call_rows: Vec<CallRow> = Vec::new();
    let mut question_rows_all: Vec<QuestionRow> = Vec::new();
    let mut closings: Vec<(Option<usize>, bool)> = Vec::with_capacity(doc.turns.len());
    let mut last_calls: Vec<Option<usize>> = Vec::with_capacity(doc.turns.len());
    let mut totals = [0u64; 4];
    for turn in &doc.turns {
        let lines: Vec<&Event> = turn.uuids.iter().filter_map(|u| by_uuid.get(&Uuid::parse_str(u).ok()?).copied()).collect();
        let head = lines.first().copied();
        let assistants: Vec<&AssistantEvent> = lines
            .iter()
            .filter_map(|e| match e {
                Event::Assistant(a) => Some(a),
                _ => None,
            })
            .collect();
        let text = turn_text(turn);
        let interrupt = turn.kind == Kind::User && text.starts_with("[Request interrupted by user");
        let kind = if interrupt { "interrupt" } else { turn.kind.label() };

        let (mut calls, mut failed) = (0usize, 0usize);
        if turn.kind == Kind::Assistant {
            for c in turn.calls() {
                let f = facts.get(c.id.as_str());
                let row = call_row(turn, c, f);
                calls += 1;
                failed += usize::from(row.is_error == Some(true) && !row.rejected);
                if c.name == "AskUserQuestion" {
                    question_rows_all.extend(question_rows(&row, &c.input, f.and_then(|f| f.structured)));
                }
                call_rows.push(row);
            }
        }
        let tokens = (turn.kind == Kind::Assistant).then(|| {
            let mut sum = [0u64; 4];
            for u in assistants.iter().filter_map(|a| usage.take(a)) {
                let line = [u.input_tokens, u.output_tokens, u.cache_creation_input_tokens, u.cache_read_input_tokens];
                for i in 0..4 {
                    sum[i] += line[i];
                    totals[i] += line[i];
                }
            }
            sum
        });
        let tool_ids: Vec<&str> = turn.calls().map(|c| c.id.as_str()).collect();
        let source = match head {
            Some(Event::User(u)) if turn.kind.is_user_side() && !interrupt => u.prompt_source.clone(),
            // A prompt typed while the agent worked is delivered as a queued attachment, with no source of its own.
            Some(Event::Attachment(_)) if turn.kind.is_user_side() => Some("queued".to_string()),
            _ => None,
        };
        let version = match head {
            Some(Event::User(u)) => u.version.clone(),
            Some(Event::Assistant(a)) => a.version.clone(),
            _ => None,
        };
        closings.push(if turn.kind == Kind::Assistant { closing(turn) } else { (None, false) });
        last_calls.push((turn.kind == Kind::Assistant).then(|| turn.call_count()).filter(|n| *n > 0));
        turn_rows.push(TurnRow {
            n: turn.n,
            id: turn.id.clone(),
            ts: turn.ts.map(iso),
            kind,
            chars: text.chars().count(),
            key: turn.ts.and_then(|t| t.timestamp_nanos_opt()).map(|ns| derive::content_key(ns, kind, &text, &tool_ids)),
            text,
            reply_n: None,
            model: first_assistant(&assistants, |a| a.message.model.clone()),
            effort: first_assistant(&assistants, |a| a.turn_effort().map(str::to_string)),
            skill: assistants.first().and_then(|a| a.attribution_skill.clone()),
            version,
            source,
            after_interrupt: None,
            calls,
            failed,
            tokens,
            closing_at: closings.last().and_then(|c| c.0),
            prev_a: None,
            last_call: None,
        });
    }

    let mut reply_rows = link_replies(&mut turn_rows, &closings, &last_calls);
    let event_rows = event_rows(session, &doc);
    // A turn's reply is its trigger; a trigger's reply is itself.
    let reply_of: HashMap<usize, usize> = turn_rows.iter().map(|t| (t.n, t.reply_n.unwrap_or(t.n))).collect();
    let index: HashMap<usize, usize> = reply_rows.iter().enumerate().map(|(i, r)| (r.n, i)).collect();
    for e in event_rows.iter().filter(|e| e.kind == "turn_duration") {
        let ms = serde_json::from_str::<Value>(&e.data).ok().and_then(|d| d.get("durationMs")?.as_i64());
        let reply = e.n.and_then(|n| reply_of.get(&n)).and_then(|n| index.get(n));
        if let (Some(ms), Some(i)) = (ms, reply) {
            *reply_rows[*i].duration_ms.get_or_insert(0) += ms;
        }
    }

    let stamps: Vec<DateTime<Utc>> = doc.turns.iter().filter_map(|t| t.ts).collect();
    let cwd = started_in(&session.events, dir_name);
    let versions: BTreeSet<&str> = session
        .events
        .iter()
        .filter_map(|e| match e {
            Event::User(u) => u.version.as_deref(),
            Event::Assistant(a) => a.version.as_deref(),
            _ => None,
        })
        .collect();
    let (subagents, workflows) = view::sidecars(&doc);
    let opts = Opts { detail: Detail::Calls, cap: view::DEFAULT_CAP, budget: None, zone: Zone::Utc, cmd: "ccm session".into(), session: "00000000".into() };
    SessionRows {
        project: cwd.as_deref().map(paths::label_from_cwd),
        cwd,
        branch: session.events.iter().rev().filter_map(Event::git_branch).find(|b| !b.is_empty() && *b != "HEAD").map(str::to_string),
        title: doc.title.clone(),
        started: stamps.iter().min().copied().map(iso),
        ended: stamps.iter().max().copied().map(iso),
        prompts: reply_rows.iter().filter(|r| r.trigger == "prompt").count(),
        calls: call_rows.len(),
        failed: turn_rows.iter().map(|t| t.failed).sum(),
        compactions: doc.segments.saturating_sub(1),
        abandoned: doc.abandoned,
        subagents,
        workflows,
        tokens: totals,
        read_chars: view::read_chars(&doc, Detail::Calls, &opts),
        stamp: session.events.iter().rev().find_map(Event::forked_from_session).map(str::to_string),
        versions: versions.into_iter().map(str::to_string).collect(),
        turn_rows,
        call_rows,
        reply_rows,
        question_rows: question_rows_all,
        event_rows,
    }
}
