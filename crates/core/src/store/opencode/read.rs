//! One session as the transcript the app shows, with what `ccm sessions` stores beyond it. OpenCode stores a message per
//! model request, so those up to the next message that draws are one reply, and an `idle` one ends a turn.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde_json::Value;

use super::call::{self, Media};
use super::db::{self, Message, Part, Row};
use super::ids::{message_uuid, part_uuid};
use super::Locator;
use crate::session::reader::{call_summary, Doc, DocMeta};
use crate::session::render::tool_tokens::{attribute_blocks, positive_diff};
use crate::session::render::{
    ModelUsage, RenderedBlock, RenderedSession, RenderedTurn, SessionStats, StepMeta, TokenBreakdown, ToolCallResult,
};
use crate::session::summary::{one_line, pick_title};
use crate::store::recorded::{CallRecord, Compacted, Completion, Recorded, TurnKey, TurnRecord, Usage};
use crate::store::{Generating, Provider};

pub struct Reading {
    pub rendered: RenderedSession,
    pub recorded: Recorded,
    path: PathBuf,
    bytes: u64,
    /// Prompts and replies a staged revert took back.
    abandoned: usize,
}

impl Reading {
    pub fn into_recorded(self) -> (Doc, Recorded) {
        let meta = DocMeta { path: self.path, file_bytes: self.bytes, recaps: HashSet::new(), ends: HashSet::new(), abandoned: self.abandoned };
        (Doc::from_rendered(self.rendered, meta), self.recorded)
    }
}

/// The session for a reader of its text: its pictures are counted, not loaded.
pub fn read(session: &Locator) -> Result<Reading> {
    read_as(session, Generating::Draw, &Media::unloaded())
}

pub(super) fn read_as(session: &Locator, generating: Generating, media: &Media) -> Result<Reading> {
    let stored = db::snapshot(&session.db, |conn| {
        let Some(row) = db::session(conn, &session.id)? else { return Ok(None) };
        Ok(Some((row.end(conn)?, db::messages(conn, &session.id)?, row)))
    })?;
    let (end, (messages, bytes), row) = stored.with_context(|| format!("no session {} in {}", session.id, session.db.display()))?;
    let kept = messages.iter().take_while(|m| m.seq < end).count();
    let mut b = Builder::new(generating, media);
    messages[..kept].iter().for_each(|m| b.message(m));
    let abandoned = messages[kept..].iter().filter(|m| matches!(m.kind.as_str(), "user" | "assistant")).count();
    let (rendered, recorded) = b.finish(session, row);
    Ok(Reading { rendered, recorded, path: session.path(), bytes, abandoned })
}

pub(super) fn at(ms: i64) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp_millis(ms)
}

/// A stored model as `<vendor>/<model>`, and its effort unless that was left to the model.
pub(super) fn ran_on(model: &Value) -> Option<(String, Option<String>)> {
    let field = |k: &str| model[k].as_str().filter(|s| !s.is_empty());
    let effort = field("variant").filter(|v| *v != "default").map(str::to_owned);
    Some((format!("{}/{}", field("providerID")?, field("id")?), effort))
}

pub(super) fn usage(tokens: &Value) -> Option<Usage> {
    let n = |path: &str| tokens.pointer(path).and_then(Value::as_u64).unwrap_or(0);
    let cached = n("/cache/read");
    tokens.is_object().then(|| Usage {
        input: n("/input") + cached,
        cached,
        output: n("/output") + n("/reasoning"),
        cache_write: n("/cache/write"),
    })
}

/// How much of the context window a request filled.
pub(super) fn context(usage: &Usage) -> u64 {
    usage.input + usage.cache_write
}

/// What went wrong, unless it was the user's own stop, which the turn's end says.
fn failure(error: &Value) -> Option<&str> {
    let kind = error["type"].as_str().filter(|kind| *kind != "aborted")?;
    Some(error["message"].as_str().filter(|m| !m.trim().is_empty()).unwrap_or(kind))
}

/// The words of `m` and the ids the model's provider gave its calls, which a fork's copy keeps: its other fields and its
/// parts' own ids can change there.
fn said(m: &Message) -> String {
    let own = ["text", "command", "summary"].into_iter().filter_map(|k| m.data[k].as_str());
    let parts = m.parts.iter().filter_map(|p| p.data["id"].as_str().or_else(|| p.data["text"].as_str()));
    own.chain(parts).collect::<Vec<_>>().join("\0")
}

/// The reply later requests of its turn carry on.
struct Reply {
    turn: usize,
    record: usize,
    /// The last request's blocks, and the context it filled: the next one's growth is theirs.
    blocks: Range<usize>,
    context: Option<u64>,
}

struct Builder<'a> {
    generating: Generating,
    media: &'a Media,
    turns: Vec<RenderedTurn>,
    /// One per turn but a compaction's divider, as a `Doc` counts them.
    records: Vec<TurnRecord>,
    calls: HashMap<String, CallRecord>,
    /// The last request's calls that ended with it: the turn's end says whether the user stopped them.
    cut: Vec<String>,
    completions: Vec<Completion>,
    compactions: Vec<Compacted>,
    /// `None` once something else drew after it.
    reply: Option<Reply>,
    /// The last reply of the turn being read, for its end to name as a fork point.
    replied: Option<usize>,
    /// When the turn being read began.
    began: Option<i64>,
    ended: Option<bool>,
    latest_prompt: Option<String>,
    context: u64,
    /// Prompts and replies since the last compaction.
    segment: usize,
    /// The session's own share, without what a fork copied: its turns, their usage, span and models.
    own_turns: usize,
    own_usage: Usage,
    span: Option<(DateTime<Utc>, DateTime<Utc>)>,
    ran: Vec<(String, Option<String>)>,
}

impl<'a> Builder<'a> {
    fn new(generating: Generating, media: &'a Media) -> Builder<'a> {
        Builder {
            generating,
            media,
            turns: Vec::new(),
            records: Vec::new(),
            calls: HashMap::new(),
            cut: Vec::new(),
            completions: Vec::new(),
            compactions: Vec::new(),
            reply: None,
            replied: None,
            began: None,
            ended: None,
            latest_prompt: None,
            context: 0,
            segment: 0,
            own_turns: 0,
            own_usage: Usage::default(),
            span: None,
            ran: Vec::new(),
        }
    }

    fn message(&mut self, m: &Message) {
        let uuid = message_uuid(&m.id).to_string();
        let timestamp = at(m.created);
        let text = |k: &str| m.data[k].as_str().unwrap_or_default().to_owned();
        match m.kind.as_str() {
            "user" => {
                let files = m.data["files"].as_array().into_iter().flatten();
                let images = files.filter(|f| call::is_image(f)).filter_map(|f| self.media.load(f)).collect();
                let i = self.turns.len();
                let text = text("text");
                self.asked(m, &text);
                self.push(m, RenderedTurn::User {
                    timestamp,
                    text,
                    images,
                    edit_index: i,
                    fork_index: i,
                    edit_uuid: uuid.clone(),
                    fork_uuid: String::new(),
                    uuids: vec![uuid.clone()],
                    uuid,
                    sent_as: None,
                    merged_uuids: Vec::new(),
                    editable: false,
                });
            }
            "assistant" => self.request(m, uuid),
            "idle" => return self.idle(m, uuid),
            "skill" => {
                let command = format!("/{}", text("name"));
                self.asked(m, &command);
                self.push(m, RenderedTurn::Command { timestamp, command, uuids: vec![uuid], output: None });
            }
            // The user's own command runs beside the turns, so it begins none and ends no reply.
            "shell" => {
                let stdout = m.data["output"]["output"].as_str().unwrap_or_default().trim_end().to_owned();
                let stderr = went_wrong(&m.data).unwrap_or_default();
                self.push(m, RenderedTurn::Bash { timestamp, command: Some(text("command")), stdout, stderr, uuids: vec![uuid] });
            }
            "synthetic" | "system" => self.notice(m, uuid),
            "compaction" => self.compaction(m, uuid),
            _ => return,
        }
        self.lived(m, m.data["time"]["completed"].as_i64().unwrap_or(m.created));
    }

    /// The user said `prompt`, which begins a turn or steers the one running.
    fn asked(&mut self, m: &Message, prompt: &str) {
        self.began.get_or_insert(m.created);
        self.replied = None;
        if !prompt.trim().is_empty() {
            self.latest_prompt = Some(prompt.to_owned());
        }
    }

    fn push(&mut self, m: &Message, turn: RenderedTurn) {
        self.reply = None;
        self.segment += usize::from(matches!(turn, RenderedTurn::User { .. } | RenderedTurn::Assistant { .. }));
        self.own_turns += usize::from(!m.copied());
        let key = at(m.created).map(|at| TurnKey { at, said: said(m) });
        self.records.push(TurnRecord { key, ..TurnRecord::default() });
        self.turns.push(turn);
    }

    fn lived(&mut self, m: &Message, until: i64) {
        if let (false, Some(from), Some(until)) = (m.copied(), at(m.created), at(until)) {
            self.span = Some(self.span.map_or((from, until), |(first, last)| (first.min(from), last.max(until))));
        }
    }

    /// One model request: its blocks carry on the reply before it, or start one.
    fn request(&mut self, m: &Message, uuid: String) {
        self.began.get_or_insert(m.created);
        self.cut.clear();
        let d = &m.data;
        let over = !d["time"]["completed"].is_null() || !d["error"].is_null();
        let mut uuids = vec![uuid.clone()];
        let (mut blocks, mut times) = (Vec::new(), Vec::new());
        for part in &m.parts {
            let id = part_uuid(&m.id, part.index).to_string();
            let (block, done) = self.block(&id, part);
            let done = done || over;
            if let Some(block) = block.filter(|_| done || self.generating == Generating::Draw) {
                blocks.push(block);
                times.push(at(part.created.unwrap_or(m.created)));
            }
            // An empty or cut part is listed too: the live one it was has to go.
            if done {
                uuids.push(id);
            }
        }
        let ran = ran_on(&d["model"]);
        let used = usage(&d["tokens"]);
        let filled = used.as_ref().map(context).filter(|n| *n > 0);
        self.context = filled.unwrap_or(self.context);
        self.ended = Some(over && d["error"].is_null());
        if self.reply.is_some() || !blocks.is_empty() || uuids.len() > 1 {
            if !m.copied() {
                self.ran.extend(ran.clone());
            }
            self.carry_on(m, uuids, ran, blocks, times, filled);
            if let (Some(used), Some(reply)) = (used, &self.reply) {
                self.records[reply.record].usage.get_or_insert_default().add(used);
                if !m.copied() {
                    self.own_usage.add(used);
                }
            }
        }
        if let Some(text) = failure(&d["error"]) {
            self.push(m, RenderedTurn::ApiError { timestamp: at(m.created), text: text.to_owned() });
        }
    }

    fn carry_on(
        &mut self,
        m: &Message,
        more: Vec<String>,
        ran: Option<(String, Option<String>)>,
        new: Vec<RenderedBlock>,
        times: Vec<Option<DateTime<Utc>>>,
        filled: Option<u64>,
    ) {
        if self.reply.is_none() {
            let (i, uuid) = (self.turns.len(), more[0].clone());
            let (model, effort) = ran.map_or((None, None), |(m, e)| (Some(m), e));
            self.push(m, RenderedTurn::Assistant {
                timestamp: at(m.created),
                model: model.clone(),
                effort: effort.clone(),
                fast: None,
                blocks: Vec::new(),
                edit_index: i,
                fork_index: i,
                edit_uuid: uuid.clone(),
                fork_uuid: String::new(),
                uuid,
                uuids: Vec::new(),
                message_ids: Vec::new(),
                context_tokens: None,
                step_meta: StepMeta::default(),
                block_times: Vec::new(),
                editable: false,
            });
            let record = self.records.len() - 1;
            self.records[record] = TurnRecord { model, effort, usage: Some(Usage::default()), ..self.records[record].clone() };
            self.reply = Some(Reply { turn: i, record, blocks: 0..0, context: None });
        }
        let Some(reply) = &mut self.reply else { return };
        let RenderedTurn::Assistant { blocks, block_times, uuids, context_tokens, .. } = &mut self.turns[reply.turn] else { return };
        attribute_blocks(&mut blocks[reply.blocks.clone()], positive_diff(reply.context, filled));
        reply.blocks = blocks.len()..blocks.len() + new.len();
        reply.context = filled;
        blocks.extend(new);
        block_times.extend(times);
        uuids.extend(more);
        *context_tokens = filled.or(*context_tokens);
        self.replied = Some(reply.turn);
    }

    /// What `part` draws, if anything, and whether OpenCode finished it: text is stored whole, once it ended.
    fn block(&mut self, id: &str, part: &Part) -> (Option<RenderedBlock>, bool) {
        let d = &part.data;
        if part.kind != "tool" {
            let text = d["text"].as_str().unwrap_or_default().to_owned();
            let (blank, done) = (text.trim().is_empty(), !text.is_empty());
            let block = match part.kind.as_str() {
                "text" => RenderedBlock::Text { text },
                "reasoning" => RenderedBlock::ThinkingSummary { text },
                _ => return (None, false),
            };
            return ((!blank).then_some(block), done);
        }
        let state = &d["state"];
        let name = call::tool_name(d["name"].as_str().unwrap_or_default());
        let input = call::input(name, &state["input"]);
        let shown = call::shown(state, self.media);
        let time = |k: &str| d["time"][k].as_i64().and_then(at);
        if call::is_cut(state) {
            self.cut.push(id.to_owned());
        }
        let record = CallRecord {
            started: time("ran").or_else(|| time("created")),
            completed: time("completed"),
            exit_code: shown.as_ref().and_then(|s| s.exit_code),
            context_tokens: None,
            declined: shown.as_ref().is_some_and(|s| s.declined),
            agent: call::subagent(name, state).map(str::to_owned),
        };
        self.calls.insert(id.to_owned(), record);
        let block = RenderedBlock::ToolCall {
            id: id.to_owned(),
            name: name.to_owned(),
            input_summary: call_summary(name, &input),
            input_full: input,
            result: shown.map(|s| ToolCallResult { text: s.text, is_error: s.is_error, images: s.images, file_changes: s.file_changes }),
            context_tokens: None,
        };
        (Some(block), call::is_done(state))
    }

    /// A turn's end: the reply it ends can be forked after, and names it by this message.
    fn idle(&mut self, m: &Message, uuid: String) {
        let began = self.began.take().unwrap_or(m.created);
        if let Some(RenderedTurn::Assistant { fork_uuid, .. }) = self.replied.take().map(|i| &mut self.turns[i]) {
            fork_uuid.clone_from(&uuid);
        }
        let outcome = m.data["outcome"].as_str().unwrap_or_default();
        self.ended = Some(outcome == "succeeded");
        if let Some(text) = failure(&m.data["error"]) {
            // The request that failed said so already, when there was one.
            if !matches!(self.turns.last(), Some(RenderedTurn::ApiError { text: said, .. }) if said == text) {
                self.push(m, RenderedTurn::ApiError { timestamp: at(m.created), text: text.to_owned() });
            }
        }
        let cut = std::mem::take(&mut self.cut);
        if outcome == "interrupted" {
            for id in cut {
                if let Some(call) = self.calls.get_mut(&id) {
                    call.declined = true;
                }
            }
            self.push(m, RenderedTurn::Interrupted { timestamp: at(m.created), uuids: vec![uuid], text: "[stopped]".to_owned() });
            if let Some(stopped) = self.records.last_mut() {
                stopped.interrupted = true;
            }
        } else if let Some(turn) = self.records.len().checked_sub(1) {
            self.completions.push(Completion { turn, at: at(m.created), duration_ms: m.created - began });
        }
        self.reply = None;
        self.lived(m, m.created);
    }

    /// A message to the model that no user typed: a background job's result, or a line saying what changed. Those with no
    /// line of their own, and OpenCode's standing notices, are for the model alone.
    fn notice(&mut self, m: &Message, uuid: String) {
        let d = &m.data;
        let text = d["text"].as_str().unwrap_or_default();
        if m.kind == "synthetic" {
            self.began.get_or_insert(m.created);
        }
        let Some(summary) = d["description"].as_str().filter(|s| !s.trim().is_empty()) else { return };
        if d["metadata"]["notice"].is_string() || text.starts_with("<fork-notice>") {
            return;
        }
        let timestamp = at(m.created);
        // Every kind of job names a source of its own, and all report in one form.
        if let (Some(state), Some(result)) = (d["metadata"]["state"].as_str(), background_result(text, summary)) {
            self.replied = None;
            let status = if state == "error" { "failed" } else { state }.to_owned();
            let turn = RenderedTurn::TaskNotification { timestamp, uuid, status, summary: summary.to_owned(), result: result.to_owned() };
            return self.push(m, turn);
        }
        self.push(m, RenderedTurn::System { timestamp, content: summary.to_owned() });
    }

    fn compaction(&mut self, m: &Message, uuid: String) {
        let timestamp = at(m.created);
        let d = &m.data;
        self.began.get_or_insert(m.created);
        let failed = failure(&d["error"]).map(|e| format!("Compaction failed: {e}"));
        if d["reason"] == "manual" {
            // The user's own `/compact` has no other row.
            self.replied = None;
            self.push(m, RenderedTurn::Command { timestamp, command: "/compact".to_owned(), uuids: vec![uuid], output: failed });
        } else if let Some(text) = failed {
            self.push(m, RenderedTurn::ApiError { timestamp, text });
        }
        if d["status"] == "completed" {
            self.reply = None;
            self.compactions.push(Compacted {
                after: self.records.len().checked_sub(1),
                at: timestamp,
                trigger: d["reason"].as_str().map(str::to_owned),
                context: Some(std::mem::take(&mut self.context)).filter(|n| *n > 0),
            });
            self.turns.push(RenderedTurn::Compaction { messages_before: std::mem::take(&mut self.segment) });
            self.push(m, RenderedTurn::Summary { timestamp, content: d["summary"].as_str().unwrap_or_default().to_owned() });
        }
    }

    fn finish(mut self, session: &Locator, row: Row) -> (RenderedSession, Recorded) {
        for turn in &self.turns {
            let RenderedTurn::Assistant { blocks, .. } = turn else { continue };
            for block in blocks {
                if let RenderedBlock::ToolCall { id, context_tokens: Some(tokens), .. } = block {
                    self.calls.entry(id.clone()).or_default().context_tokens = Some(*tokens);
                }
            }
        }
        let [input, output, cache_creation, cache_read] = row.tokens;
        let tokens = TokenBreakdown { input, output, cache_creation, cache_read };
        let models = ModelUsage::tally(self.ran.iter().map(|(model, effort)| (model.as_str(), effort.as_deref())));
        let stats = SessionStats::from_totals(Some(row.directory.clone()), None, self.span, models, tokens, self.context);
        let rendered = RenderedSession {
            project_label: String::new(),
            id: row.id.clone(),
            source_path: session.path().display().to_string(),
            title: pick_title(row.name(), self.latest_prompt.as_deref()),
            latest_prompt: self.latest_prompt.as_deref().map(one_line),
            event_count: self.own_turns,
            stats: stats.with_cli_version(Some(row.version.clone())),
            turns: self.turns,
            provider: Provider::OpenCode,
        };
        let [own_input, own_output, own_write, own_read] = self.own_usage.columns();
        let cached = cache_read.saturating_sub(own_read);
        let recorded = Recorded {
            cwd: Some(row.directory.clone()),
            branch: None,
            version: Some(row.version.clone()),
            ended: if row.running() { Some(false) } else { self.ended },
            forked_from: row.forked_from,
            turns: self.records,
            calls: self.calls,
            completions: self.completions,
            loose: Usage {
                input: input.saturating_sub(own_input) + cached,
                cached,
                output: output.saturating_sub(own_output),
                cache_write: cache_creation.saturating_sub(own_write),
            },
            compactions: self.compactions,
        };
        (rendered, recorded)
    }
}

/// How the user's own command failed or was ended, as OpenCode's terminal says it.
fn went_wrong(command: &Value) -> Option<String> {
    match (command["status"].as_str(), command["exit"].as_i64()) {
        (Some("killed"), _) => Some("Command cancelled".to_owned()),
        (Some("timeout"), _) => Some("Command timed out".to_owned()),
        (_, Some(code)) if code != 0 => Some(format!("Command exited with code {code}")),
        _ => None,
    }
}

/// What a background job reported, out of the `<background-result …>` element OpenCode hands the model. The job's
/// `summary` can stand last in the opening tag unescaped, as a command does, and hold what ends a tag.
fn background_result<'a>(text: &'a str, summary: &str) -> Option<&'a str> {
    let tag = text.strip_prefix("<background-result ")?;
    let (_, body) = tag.split_once(&format!("=\"{summary}\">\n")).or_else(|| tag.split_once("\">\n"))?;
    Some(body.strip_suffix("</background-result>").unwrap_or(body).trim_end_matches('\n'))
}
