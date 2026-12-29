//! A child conversation's size and outcome without rendering it, as `tree` and `ccm sessions`' `children` view both
//! report it: one pass over a Claude Code agent's lines that deserializes only types, usage, models and result flags,
//! or another CLI's child's counts from its own reader.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::{BufRead, BufReader};
use std::path::Path;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::de::{Deserializer, IgnoredAny, SeqAccess, Visitor};
use serde::Deserialize;
use serde_json::Value;

use super::about::state_of;
use super::family::Child;
use super::tool::call_answers;
use super::{Call, Doc, Kind, Turn};
use crate::session::usage::UsageOnce;
use crate::store::agy::transcript::{self, Loaded, Pairing};
use crate::store::agy::{Progress, StepLine};
use crate::store::recorded::{read_recorded, Recorded};
use crate::store::Provider;

/// What `agy` writes when the user declines a call at the permission prompt; the reason they type is their next prompt.
pub const DECLINED: &str = "user denied permission to ";

/// Whether a Claude Code tool result is the harness's sentence for a call the user declined or interrupted.
pub fn rejected(result: &str) -> bool {
    result.starts_with("The user doesn't want to proceed with this tool use") || result.starts_with("[Request interrupted by user for tool use]")
}

/// The ids of an Antigravity conversation's calls the user declined or interrupted: a result step canceled, a call
/// denied at the permission prompt, or a question whose every answer was skipped.
pub fn agy_rejected(loaded: &Loaded, doc: &Doc) -> HashSet<String> {
    let rows = loaded.db.as_ref().map(|d| &d.steps);
    let lines: HashMap<u64, &StepLine> = loaded.lines.iter().map(|l| (l.step_index, l)).collect();
    let mut out: HashSet<String> = Pairing::of(loaded)
        .result_call
        .into_iter()
        .filter(|(idx, _)| transcript::progress(lines.get(idx).copied(), rows.and_then(|r| r.get(idx))) == Progress::Canceled)
        .map(|(_, id)| id)
        .collect();
    for c in doc.turns.iter().flat_map(Turn::calls) {
        let Some(result) = &c.result else { continue };
        let skipped = call_answers(c).is_some_and(|a| a.skipped);
        if skipped || (result.is_error && result.text.contains(DECLINED)) {
            out.insert(c.id.clone());
        }
    }
    out
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stats {
    /// Prompts (typed, or a message that hands the agent its task) and the replies to them: a reply is one turn however
    /// many messages, calls and background-task notices it runs through.
    pub turns: usize,
    pub calls: usize,
    /// Calls that failed, leaving out those the user declined or interrupted, as `sessions.failed` does.
    pub failed: usize,
    /// As the transcript resolved them, in the order they first answered.
    pub models: Vec<String>,
    /// input, output, cache write, cache read; `None` where the CLI does not report it.
    pub tokens: [Option<u64>; 4],
    /// From its first line to its last.
    pub duration_ms: Option<i64>,
    /// Whether its last line ended a reply; `None` where the transcript does not say.
    pub ended: Option<bool>,
}

impl Stats {
    fn span(&mut self, first: Option<DateTime<Utc>>, last: Option<DateTime<Utc>>) {
        self.duration_ms = first.zip(last).map(|(a, b)| (b - a).num_milliseconds());
    }

    /// Input, output and cache-write tokens: cache reads re-read the same context on every call.
    pub fn total_tokens(&self) -> Option<u64> {
        let [i, o, w, _] = self.tokens;
        Some(i? + o? + w.unwrap_or(0))
    }
}

/// A workflow run's size summed from its agents' stats, for a run with no record to say it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Totals {
    pub models: Vec<String>,
    pub calls: u64,
    /// [`Stats::total_tokens`] summed.
    pub tokens: u64,
}

impl Totals {
    pub fn of<'a>(stats: impl IntoIterator<Item = &'a Stats>) -> Totals {
        let mut t = Totals::default();
        for s in stats {
            t.calls += s.calls as u64;
            t.tokens += s.total_tokens().unwrap_or(0);
            for m in &s.models {
                if !t.models.contains(m) {
                    t.models.push(m.clone());
                }
            }
        }
        t
    }

    /// `meta` with the totals a run record would hold.
    pub fn fill(&self, meta: &mut serde_json::Map<String, Value>) {
        meta.insert("totalToolCalls".to_string(), self.calls.into());
        meta.insert("totalTokens".to_string(), self.tokens.into());
    }
}

/// The stats of the conversation at `path`: a Claude Code agent's `.jsonl`, an Antigravity child's `.db`, a Codex
/// agent's rollout or an OpenCode session.
pub fn of(path: &Path) -> Result<Stats> {
    match Provider::from_path(path) {
        Provider::Claude => claude(path),
        Provider::Agy => {
            let (doc, loaded, _) = Doc::from_reading(transcript::read(path)?);
            Ok(agy(&doc, &loaded))
        }
        Provider::Codex | Provider::OpenCode => read_recorded(path).map(|(doc, r)| recorded(&doc, &r)),
    }
}

/// An agent's counts and tokens, for a CLI that records each turn's.
pub fn recorded(doc: &Doc, r: &Recorded) -> Stats {
    let mut tokens = r.loose.columns();
    for usage in r.turns.iter().filter_map(|t| t.usage) {
        for (sum, n) in tokens.iter_mut().zip(usage.columns()) {
            *sum += n;
        }
    }
    let mut s = Stats {
        turns: turns(doc.turns.iter().map(|t| t.kind)),
        calls: doc.model_calls().count(),
        failed: doc.model_calls().filter(|c| c.failed() && !r.calls.get(&c.id).is_some_and(|info| info.declined)).count(),
        models: doc.models.clone(),
        tokens: tokens.map(Some),
        ended: r.ended,
        ..Stats::default()
    };
    let stamps = || doc.turns.iter().filter_map(|t| t.ts);
    s.span(stamps().min(), stamps().max());
    s
}

impl Child {
    /// The model its transcript resolved, else the alias its meta asked for.
    pub fn model(&self, stats: Option<&Stats>) -> Option<String> {
        let ran = stats.filter(|s| !s.models.is_empty()).map(|s| s.models.join(", "));
        ran.or_else(|| self.meta.get("model").and_then(Value::as_str).filter(|m| !m.is_empty()).map(str::to_string))
    }

    /// The state its run record or roster gives, else `done` or `unfinished` from how its transcript ends.
    pub fn state(&self, stats: Option<&Stats>) -> Option<String> {
        let ended = stats.and_then(|s| s.ended).map(|e| if e { "done" } else { "unfinished" }.to_string());
        state_of(&self.meta).or(ended)
    }
}

/// An Antigravity child's counts from its reader; its tokens are left to the caller.
pub fn agy(doc: &Doc, loaded: &Loaded) -> Stats {
    let declined = agy_rejected(loaded, doc);
    let failed = |c: &&Call| c.failed() && !declined.contains(&c.id);
    let mut s = Stats {
        turns: turns(doc.turns.iter().map(|t| t.kind)),
        calls: doc.model_calls().count(),
        failed: doc.model_calls().filter(failed).count(),
        models: doc.models.clone(),
        tokens: [None; 4],
        ..Stats::default()
    };
    let stamps = || doc.turns.iter().filter_map(|t| t.ts);
    s.span(stamps().min(), stamps().max());
    s
}

/// Prompts, and each run of replies between them as one. Another agent's message or a system message is a prompt:
/// it is how an Antigravity child gets its task and is woken.
fn turns(kinds: impl Iterator<Item = Kind>) -> usize {
    let mut n = 0;
    let mut in_reply = false;
    for k in kinds {
        match k {
            Kind::User | Kind::Peer | Kind::System => {
                n += 1;
                in_reply = false;
            }
            Kind::Assistant if !in_reply => {
                n += 1;
                in_reply = true;
            }
            _ => {}
        }
    }
    n
}

#[derive(Deserialize)]
struct Line<'a> {
    #[serde(rename = "type", borrow, default)]
    kind: Cow<'a, str>,
    #[serde(borrow, default)]
    timestamp: Option<Cow<'a, str>>,
    #[serde(rename = "isMeta", default)]
    is_meta: Option<bool>,
    #[serde(rename = "toolEndsTurn", default)]
    ends_turn: Option<bool>,
    #[serde(borrow, default)]
    message: Option<Message<'a>>,
}

#[derive(Deserialize)]
struct Message<'a> {
    #[serde(borrow, default)]
    id: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    model: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    stop_reason: Option<Cow<'a, str>>,
    #[serde(default)]
    usage: Option<Usage>,
    #[serde(default)]
    content: Content,
}

#[derive(Deserialize, Default)]
struct Usage {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
}

/// What a message's content holds, counted while it is skipped.
#[derive(Default)]
struct Content {
    text: bool,
    tool_uses: usize,
    results: usize,
    errors: usize,
}

#[derive(Deserialize)]
struct Block<'a> {
    #[serde(rename = "type", borrow, default)]
    kind: Cow<'a, str>,
    #[serde(default)]
    is_error: Option<bool>,
    #[serde(default)]
    content: Declined,
}

/// Whether a tool result's text (its first text part, when it has parts) is [`rejected`]; `None` where it has no
/// text. Any shape reads, so an odd result never drops its line.
#[derive(Default)]
struct Declined(Option<bool>);

impl<'de> Deserialize<'de> for Declined {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Declined, D::Error> {
        struct Reader;
        impl<'de> Visitor<'de> for Reader {
            type Value = Declined;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a tool result's content")
            }

            fn visit_str<E>(self, text: &str) -> Result<Declined, E> {
                Ok(Declined(Some(rejected(text))))
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Declined, A::Error> {
                let mut found = None;
                while let Some(key) = map.next_key::<Cow<'de, str>>()? {
                    if key == "text" {
                        found = map.next_value::<Declined>()?.0;
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(Declined(found))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Declined, A::Error> {
                let mut first = None;
                while let Some(part) = seq.next_element::<Declined>()? {
                    first = first.or(part.0);
                }
                Ok(Declined(first))
            }

            fn visit_bool<E>(self, _: bool) -> Result<Declined, E> {
                Ok(Declined(None))
            }

            fn visit_i64<E>(self, _: i64) -> Result<Declined, E> {
                Ok(Declined(None))
            }

            fn visit_u64<E>(self, _: u64) -> Result<Declined, E> {
                Ok(Declined(None))
            }

            fn visit_f64<E>(self, _: f64) -> Result<Declined, E> {
                Ok(Declined(None))
            }

            fn visit_unit<E>(self) -> Result<Declined, E> {
                Ok(Declined(None))
            }
        }
        d.deserialize_any(Reader)
    }
}

impl<'de> Deserialize<'de> for Content {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Content, D::Error> {
        struct Counter;
        impl<'de> Visitor<'de> for Counter {
            type Value = Content;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a message's content")
            }

            fn visit_str<E>(self, _: &str) -> Result<Content, E> {
                Ok(Content { text: true, ..Content::default() })
            }

            fn visit_unit<E>(self) -> Result<Content, E> {
                Ok(Content::default())
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Content, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(Content::default())
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Content, A::Error> {
                let mut c = Content::default();
                while let Some(b) = seq.next_element::<Block>()? {
                    match b.kind.as_ref() {
                        "text" => c.text = true,
                        "tool_use" => c.tool_uses += 1,
                        "tool_result" => {
                            c.results += 1;
                            c.errors += usize::from(b.is_error == Some(true) && b.content.0 != Some(true));
                        }
                        _ => {}
                    }
                }
                Ok(c)
            }
        }
        d.deserialize_any(Counter)
    }
}

/// A Claude Code agent's `agent-<id>.jsonl`, its usage counted by [`UsageOnce`].
pub fn claude(path: &Path) -> Result<Stats> {
    let file = std::fs::File::open(path).with_context(|| format!("could not open {}", path.display()))?;
    let mut reader = BufReader::new(file);
    let mut s = Stats { tokens: [Some(0); 4], ..Stats::default() };
    let mut usage = UsageOnce::default();
    let (mut first, mut last): (Option<DateTime<Utc>>, Option<DateTime<Utc>>) = (None, None);
    let mut in_reply = false;
    let mut buf: Vec<u8> = Vec::new();
    loop {
        buf.clear();
        if reader.read_until(b'\n', &mut buf)? == 0 {
            break;
        }
        let line: Option<Line> = serde_json::from_slice(&buf).ok();
        if let Some(Line { kind, timestamp, is_meta, ends_turn, message: Some(m) }) = line {
            let ts = timestamp.as_deref().and_then(|t| DateTime::parse_from_rfc3339(t).ok()).map(|t| t.with_timezone(&Utc));
            match kind.as_ref() {
                "user" => {
                    s.failed += m.content.errors;
                    if m.content.results == 0 && m.content.text && is_meta != Some(true) {
                        s.turns += 1;
                        in_reply = false;
                    }
                    s.ended = Some(ends_turn == Some(true));
                }
                "assistant" => {
                    if !in_reply {
                        s.turns += 1;
                        in_reply = true;
                    }
                    s.calls += m.content.tool_uses;
                    s.ended = Some(matches!(m.stop_reason.as_deref(), Some("end_turn" | "stop_sequence")));
                    if let Some(model) = m.model.filter(|m| !m.starts_with('<') && !s.models.iter().any(|x| x == m)) {
                        s.models.push(model.into_owned());
                    }
                    if let Some(u) = m.usage {
                        let line = [u.input_tokens, u.output_tokens, u.cache_creation_input_tokens, u.cache_read_input_tokens].map(|n| n.unwrap_or(0));
                        add(&mut s.tokens, usage.line(m.id.as_deref(), line));
                    }
                }
                _ => continue,
            }
            first = first.or(ts);
            last = ts.or(last);
        }
    }
    s.span(first, last);
    Ok(s)
}

fn add(total: &mut [Option<u64>; 4], line: [u64; 4]) {
    for (total, n) in total.iter_mut().zip(line) {
        *total = total.map(|t| t + n);
    }
}

#[cfg(test)]
mod tests;
