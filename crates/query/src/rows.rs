//! One session's rows, built from the reader's `Doc` and the [`Facts`] its provider records.
//! Everything here depends on that session's files alone, and nothing here on which CLI wrote them.

use std::collections::HashMap;

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Value};

use claude_code_manager_core::session::reader::family::Family;
use claude_code_manager_core::session::reader::tool::question_text;
use claude_code_manager_core::session::reader::view::{self, Detail, Opts, Zone};
use claude_code_manager_core::session::reader::{call_path, call_summary, input_text, Call, Doc, Kind, Op, Part, Turn};
use claude_code_manager_core::session::Session;
use claude_code_manager_core::store::agy::transcript::Reading;
use claude_code_manager_core::store::recorded::Recorded;

use crate::children::{self, ChildRows};
use crate::derive;
use crate::facts::{self, CallFacts, Facts, KeySaid, TurnFacts};

const INPUT_CAP: usize = 500;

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
    /// The user stopped the agent here: a turn that only marks it (Claude Code, OpenCode), or the reply it cut.
    pub interrupted: bool,
    pub calls: usize,
    pub failed: usize,
    /// input, output, cache write, cache read; `None` for a turn that is not the assistant's.
    pub tokens: Option<[Option<u64>; 4]>,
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
    pub op: Option<&'static str>,
    pub summary: String,
    pub input: String,
    pub input_chars: usize,
    pub program: Option<String>,
    pub programs: Option<String>,
    pub path: Option<String>,
    pub is_error: Option<bool>,
    pub tool_failed: Option<bool>,
    pub exit_code: Option<i64>,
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
    pub tokens: [Option<u64>; 4],
    pub read_chars: usize,
    /// The session a fork names as its source.
    pub stamp: Option<String>,
    pub versions: Vec<String>,
    pub turn_rows: Vec<TurnRow>,
    pub call_rows: Vec<CallRow>,
    pub reply_rows: Vec<ReplyRow>,
    pub question_rows: Vec<QuestionRow>,
    pub event_rows: Vec<EventRow>,
    pub children: ChildRows,
}

pub(crate) fn turn_text(turn: &Turn) -> String {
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

fn kind_of(turn: &Turn, facts: &TurnFacts) -> &'static str {
    if facts.marker { "interrupt" } else { turn.kind.label() }
}

/// The content key of `turn`, whose [`turn_text`] is `text`; `None` where its CLI's forks copy no turns.
pub(crate) fn content_key(turn: &Turn, text: &str, facts: &TurnFacts) -> Option<i64> {
    let ns = facts.key_ts?.timestamp_nanos_opt()?;
    let (said, ids) = match &facts.key_said {
        KeySaid::Nothing => ("", Vec::new()),
        KeySaid::Turn => (text, turn.calls().map(|c| c.id.as_str()).collect()),
        KeySaid::First(said) => (said.as_str(), Vec::new()),
    };
    Some(derive::content_key(ns, kind_of(turn, facts), said, &ids))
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

/// Whether the user declined or interrupted the call: its provider's facts say, else its result's text does.
pub fn rejected(c: &Call, facts: Option<&CallFacts>) -> bool {
    facts.and_then(|f| f.rejected).unwrap_or_else(|| c.result.as_ref().is_some_and(|r| derive::rejected(&r.text)))
}

pub(crate) fn call_row(turn: &Turn, c: &Call, facts: Option<&CallFacts>) -> CallRow {
    let kind = c.op();
    let programs = (kind == Some(Op::Shell)).then(|| derive::programs(&input_text(&c.name, &c.input)));
    let failed = c.failed();
    let rejected = rejected(c, facts);
    let caps = c.result.as_ref().map(|r| derive::result_caps(&r.text, failed));
    let called = facts.and_then(|f| f.called).or(turn.ts);
    let duration_ms = facts.and_then(|f| Some((f.answered? - f.called?).num_milliseconds()));
    let meta = facts.map(|f| &f.meta).filter(|m| !m.is_empty());
    CallRow {
        n: turn.n,
        k: c.k,
        ts: called.map(iso),
        tool: c.name.clone(),
        op: kind.map(Op::as_str),
        summary: call_summary(&c.name, &c.input),
        input: derive::cap_strings(&c.input, INPUT_CAP).to_string(),
        input_chars: input_text(&c.name, &c.input).chars().count(),
        program: programs.as_deref().and_then(derive::program).map(str::to_string),
        programs: programs.as_ref().map(|p| json!(p).to_string()),
        path: call_path(&c.input).map(str::to_string),
        is_error: c.result.as_ref().map(|_| failed),
        tool_failed: c.result.as_ref().map(|r| r.is_error),
        exit_code: c.shell_exit().or_else(|| meta?.get("exit_code")?.as_i64()),
        rejected,
        signature: c.result.as_ref().filter(|_| failed && !rejected).and_then(|r| derive::signature(&r.text)),
        result_head: caps.as_ref().map(|(h, _)| h.clone()),
        result_tail: caps.and_then(|(_, t)| t),
        result_chars: c.result.as_ref().map(|r| r.text.chars().count()),
        result_lines: c.result.as_ref().map(|r| r.text.lines().count()),
        duration_ms,
        meta: meta.map(|m| Value::Object(m.clone()).to_string()),
    }
}

fn question_rows(call: &CallRow, input: &Value, answers: Option<&[Option<String>]>) -> Vec<QuestionRow> {
    let Some(questions) = input.get("questions").and_then(Value::as_array) else { return Vec::new() };
    questions
        .iter()
        .enumerate()
        .map(|(i, q)| {
            // Antigravity writes each option as a bare string, which is its label.
            let labels: Vec<&Value> = q
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|o| if o.is_string() { Some(o) } else { o.get("label") })
                .collect();
            QuestionRow {
                n: call.n,
                k: call.k,
                q: i + 1,
                ts: call.ts.clone(),
                header: q.get("header").and_then(Value::as_str).map(str::to_string),
                question: question_text(q).to_string(),
                options: json!(labels).to_string(),
                answer: answers.and_then(|a| a.get(i).cloned().flatten()),
                rejected: call.rejected,
                wait_ms: call.duration_ms,
            }
        })
        .collect()
}

/// Replies, and for each turn the trigger it answers; for each prompt, what it answers.
fn link_replies(turns: &mut [TurnRow], closings: &[(Option<usize>, bool)], last_calls: &[Option<usize>]) -> Vec<ReplyRow> {
    let mut replies: Vec<ReplyRow> = Vec::new();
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
            (last_a, last_call, interrupted) = (None, None, false);
            continue;
        }
        if t.interrupted && t.kind != "assistant" {
            interrupted = true;
        }
        let Some(reply) = replies.last_mut() else {
            continue;
        };
        t.reply_n = Some(reply.n);
        if t.kind == "assistant" {
            reply.turns += 1;
            reply.calls += t.calls;
            reply.failed += t.failed;
            reply.out_tok += t.tokens.and_then(|u| u[1]).unwrap_or(0);
            if closings[i].0.is_some() {
                reply.closing_n = Some(t.n);
            }
            last_a = Some((t.n, closings[i].1));
            if let Some(k) = last_calls[i] {
                last_call = Some((t.n, k));
            }
            interrupted = t.interrupted;
        }
    }
    replies
}

/// Adds `t` to `total` slot by slot; a slot the total does not report stays unreported.
pub fn add_tokens(total: &mut [Option<u64>; 4], t: [Option<u64>; 4]) {
    for (total, slot) in total.iter_mut().zip(t) {
        if let (Some(total), Some(n)) = (total.as_mut(), slot) {
            *total += n;
        }
    }
}

/// A session as read off disk, before its rows are built.
pub enum Source<'a> {
    /// A Claude Code transcript, and the name of its project directory.
    Claude { session: &'a Session, dir: &'a str },
    Agy(Box<Reading>),
    Recorded(Box<(Doc, Recorded)>),
}

/// Every row of a session, whichever CLI wrote it.
pub fn of(source: Source<'_>) -> SessionRows {
    match source {
        Source::Claude { session, dir } => {
            let doc = Doc::from_session(session);
            let facts = facts::claude(session, &doc, dir);
            build(&doc, facts)
        }
        Source::Agy(reading) => {
            let (doc, loaded, turn_steps) = Doc::from_reading(*reading);
            let facts = facts::agy(&loaded, &doc, &turn_steps);
            build(&doc, facts)
        }
        Source::Recorded(read) => {
            let (doc, recorded) = *read;
            let facts = facts::recorded(&doc, &recorded);
            build(&doc, facts)
        }
    }
}

/// Every row of one session, from its `Doc` and what its provider records beyond it.
pub fn build(doc: &Doc, facts: Facts) -> SessionRows {
    let Facts { cwd, branch, stamp, versions, turns: turn_facts, calls: call_facts, events: event_rows, tokens: extra } = facts;
    let mut turn_rows: Vec<TurnRow> = Vec::with_capacity(doc.turns.len());
    let mut call_rows: Vec<CallRow> = Vec::new();
    let mut question_rows_all: Vec<QuestionRow> = Vec::new();
    let mut closings: Vec<(Option<usize>, bool)> = Vec::with_capacity(doc.turns.len());
    let mut last_calls: Vec<Option<usize>> = Vec::with_capacity(doc.turns.len());
    let mut totals = extra;
    let none = TurnFacts::default();
    for (i, turn) in doc.turns.iter().enumerate() {
        let tf = turn_facts.get(i).unwrap_or(&none);
        let text = turn_text(turn);
        let kind = kind_of(turn, tf);

        let (mut calls, mut failed) = (0usize, 0usize);
        if turn.kind == Kind::Assistant {
            for c in turn.calls() {
                let f = call_facts.get(&c.id);
                let row = call_row(turn, c, f);
                calls += 1;
                failed += usize::from(row.is_error == Some(true) && !row.rejected);
                if row.op == Some(Op::Ask.as_str()) {
                    question_rows_all.extend(question_rows(&row, &c.input, f.and_then(|f| f.answers.as_deref())));
                }
                call_rows.push(row);
            }
        }
        if let Some(t) = tf.tokens {
            add_tokens(&mut totals, t);
        }
        let key = content_key(turn, &text, tf);
        closings.push(if turn.kind == Kind::Assistant { closing(turn) } else { (None, false) });
        last_calls.push((turn.kind == Kind::Assistant).then(|| turn.call_count()).filter(|n| *n > 0));
        turn_rows.push(TurnRow {
            n: turn.n,
            id: turn.id.clone(),
            ts: turn.ts.map(iso),
            kind,
            chars: text.chars().count(),
            key,
            text,
            reply_n: None,
            model: tf.model.clone(),
            effort: tf.effort.clone(),
            skill: tf.skill.clone(),
            version: tf.version.clone(),
            source: tf.source.clone(),
            after_interrupt: None,
            interrupted: tf.interrupted,
            calls,
            failed,
            tokens: tf.tokens,
            closing_at: closings.last().and_then(|c| c.0),
            prev_a: None,
            last_call: None,
        });
    }

    let mut reply_rows = link_replies(&mut turn_rows, &closings, &last_calls);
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
    let family = Family::of(doc);
    let counts = family.counts();
    let opts = Opts { detail: Detail::Calls, cap: view::DEFAULT_CAP, budget: None, zone: Zone::Utc, cmd: "ccm session".into(), session: "00000000".into() };
    SessionRows {
        cwd,
        branch,
        title: doc.title.clone(),
        started: stamps.iter().min().copied().map(iso),
        ended: stamps.iter().max().copied().map(iso),
        prompts: reply_rows.iter().filter(|r| r.trigger == "prompt").count(),
        calls: call_rows.len(),
        failed: turn_rows.iter().map(|t| t.failed).sum(),
        compactions: doc.segments.saturating_sub(1),
        abandoned: doc.abandoned,
        subagents: counts.agents(),
        workflows: counts.workflows,
        tokens: totals,
        read_chars: view::read_chars(doc, Detail::Calls, &opts),
        stamp,
        versions,
        turn_rows,
        call_rows,
        reply_rows,
        question_rows: question_rows_all,
        event_rows,
        children: children::of(doc, &family),
    }
}
