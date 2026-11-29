//! An Agy session as the transcript the app shows. The JSONL export carries each step's text; the database what it
//! leaves out: steps Esc canceled, a backgrounded command's final status, the id pairing a result with its call.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::sync::OnceLock;

use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use regex::Regex;
use serde::Deserialize;
use uuid::Uuid;

use super::{
    agy_step_uuid, conversation_name_on_disk, open_db_ro, pick_title, read_meta, read_steps,
    split_model_effort, stat, strip_step_timestamps, summaries, tool_name, typed_prompt, user_text, DbMeta, DbStep,
    Progress, SessionFiles, StepKind, StepLine, SPAWN_TOOL,
};
use crate::session::display::tool_input_summary;
use crate::session::render::{
    EffortUsage, ModelUsage, RenderedBlock, RenderedImage, RenderedSession, RenderedTurn, SessionStats, TokenBreakdown,
    ToolCallResult,
};
use crate::store::{
    one_line_truncated, pick_tool, snippet_excerpts, tool_line, BranchSnippet, Hits, MessageFilters, MessageHit,
    MessagePreview, Provider, SearchFile, ToolPreview,
};

pub const CANCELED_TEXT: &str = "[Canceled by user]";

/// What the database added to the export.
#[derive(Debug, Clone, Default)]
pub struct Db {
    pub meta: DbMeta,
    pub steps: BTreeMap<u64, DbStep>,
}

/// A session read off disk, before rendering.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub files: SessionFiles,
    /// The export's steps, in file order.
    pub lines: Vec<StepLine>,
    /// `None` when the database could not be read; the export then stands alone.
    pub db: Option<Db>,
}

pub fn load(db_path: &Path) -> Result<Loaded> {
    let files = SessionFiles::from_db(db_path)
        .ok_or_else(|| anyhow!("{} is not an Antigravity CLI session (conversations/<uuid>.db)", db_path.display()))?;
    if !files.db.is_file() {
        return Err(anyhow!("no session at {}", files.db.display()));
    }
    let mut lines: Vec<StepLine> = Vec::new();
    let export = std::fs::read(files.transcript()).ok();
    if let Some(buf) = &export {
        super::for_each_line(buf, |l| lines.push(l));
    }
    let db = open_db_ro(&files.db).and_then(|conn| {
        Ok(Db { meta: read_meta(&conn)?, steps: read_steps(&conn)? })
    });
    let db = match db {
        Ok(db) => Some(db),
        // Without its export there is nothing to fall back on.
        Err(e) if export.is_none() => return Err(e).with_context(|| format!("could not read {}", files.db.display())),
        Err(_) => None,
    };
    Ok(Loaded { files, lines, db })
}

/// A step as rendering sees it: its exported line, its database row, or both.
#[derive(Clone, Copy)]
struct StepView<'a> {
    idx: u64,
    line: Option<&'a StepLine>,
    db: Option<&'a DbStep>,
}

impl StepView<'_> {
    fn kind(&self) -> StepKind {
        match (self.line, self.db) {
            (Some(l), _) => l.step_kind(),
            (None, Some(d)) => d.kind(),
            (None, None) => StepKind::ToolResult,
        }
    }

    /// The row is updated in place after the line was exported, so where it has settled it wins.
    fn progress(&self) -> Progress {
        match self.db.map(|d| Progress::of_db(d.status)) {
            Some(p) if p != Progress::Pending => p,
            _ => self.line.map_or(Progress::Pending, |l| Progress::of_line(&l.status)),
        }
    }

    fn timestamp(&self) -> Option<DateTime<Utc>> {
        self.line.and_then(|l| l.created_at).or_else(|| self.db.and_then(|d| d.created_at))
    }
}

impl Loaded {
    /// The export, the database and its WAL together.
    pub fn file_bytes(&self) -> u64 {
        [self.files.db.clone(), self.files.wal(), self.files.transcript()]
            .iter()
            .filter_map(|p| stat(p))
            .map(|(_, len)| len)
            .sum()
    }

    /// Every step to render, in index order: the exported ones, plus the canceled and failed
    /// steps only the database kept.
    fn steps(&self) -> Vec<StepView<'_>> {
        let mut by_idx: BTreeMap<u64, StepView<'_>> = BTreeMap::new();
        for line in &self.lines {
            by_idx.insert(line.step_index, StepView { idx: line.step_index, line: Some(line), db: None });
        }
        for (&idx, row) in self.db.iter().flat_map(|d| &d.steps) {
            match by_idx.get_mut(&idx) {
                Some(view) => view.db = Some(row),
                None => {
                    let settled = matches!(Progress::of_db(row.status), Progress::Canceled | Progress::Error);
                    if settled && matches!(row.kind(), StepKind::ToolResult | StepKind::Planner) {
                        by_idx.insert(idx, StepView { idx, line: None, db: Some(row) });
                    }
                }
            }
        }
        by_idx.into_values().collect()
    }
}

/// Which call each planner step makes, and which call each result step answers.
pub struct Pairing {
    /// Planner step → its call ids, in `tool_calls` order.
    pub call_ids: HashMap<u64, Vec<String>>,
    /// Result step → the call it answers.
    pub result_call: HashMap<u64, String>,
}

impl Pairing {
    /// The database names each call; without it a call is named by its planner and position, and
    /// a result is matched to the call that many steps before it.
    pub fn of(loaded: &Loaded) -> Pairing {
        let rows = loaded.db.as_ref().map(|d| &d.steps);
        let mut order: BTreeMap<u64, (Option<&StepLine>, Option<&DbStep>)> = BTreeMap::new();
        for line in &loaded.lines {
            order.entry(line.step_index).or_default().0 = Some(line);
        }
        for (&idx, row) in rows.into_iter().flatten() {
            order.entry(idx).or_default().1 = Some(row);
        }

        let mut call_ids: HashMap<u64, Vec<String>> = HashMap::new();
        let mut known: HashSet<String> = HashSet::new();
        let mut result_call: HashMap<u64, String> = HashMap::new();
        let mut planner: Option<u64> = None;
        for (&idx, &(line, row)) in &order {
            let kind = line.map(StepLine::step_kind).or_else(|| row.map(DbStep::kind));
            match kind {
                Some(StepKind::Planner) => {
                    let named = row.map_or(&[][..], |r| &r.calls[..]);
                    let count = line.map_or(named.len(), |l| l.tool_calls.len());
                    let ids: Vec<String> = (0..count)
                        .map(|k| named.get(k).map_or_else(|| format!("agy_step_{idx}_{k}"), |c| c.id.clone()))
                        .collect();
                    known.extend(ids.iter().cloned());
                    call_ids.insert(idx, ids);
                    planner = Some(idx);
                }
                Some(StepKind::ToolResult) => {
                    let by_id = row.and_then(|r| r.call.as_ref()).map(|c| &c.id).filter(|id| known.contains(*id));
                    let by_position = planner
                        .filter(|_| line.is_none_or(|l| l.source == "MODEL"))
                        .and_then(|p| call_ids[&p].get(usize::try_from(idx - p - 1).ok()?));
                    if let Some(id) = by_id.or(by_position) {
                        result_call.insert(idx, id.clone());
                    }
                }
                _ => {}
            }
        }
        Pairing { call_ids, result_call }
    }
}

/// A subagent this session spawned, from `brain/<cid>/.system_generated/subagents/<uuid>.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Manifest {
    pub(crate) conversation: String,
    role: Option<String>,
    pub(crate) spawn_step: Option<u64>,
}

#[derive(Deserialize)]
struct ManifestFile {
    #[serde(rename = "conversationId", default)]
    conversation_id: String,
    #[serde(rename = "subagentDescriptor", default)]
    descriptor: serde_json::Value,
    #[serde(rename = "spawnStepIndex", default)]
    spawn_step_index: Option<u64>,
}

pub(crate) fn read_manifests(files: &SessionFiles) -> Vec<Manifest> {
    let Ok(entries) = std::fs::read_dir(files.subagents_dir()) else { return Vec::new() };
    let mut out: Vec<Manifest> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| {
            let file: ManifestFile = serde_json::from_slice(&std::fs::read(&p).ok()?).ok()?;
            let conversation = if file.conversation_id.is_empty() {
                p.file_stem()?.to_str()?.to_string()
            } else {
                file.conversation_id
            };
            let role = match &file.descriptor {
                serde_json::Value::String(s) => Some(s.clone()),
                d => ["role", "Role", "name", "typeName", "TypeName"]
                    .iter()
                    .find_map(|k| d.get(k).and_then(|v| v.as_str()).map(str::to_string)),
            };
            Some(Manifest { conversation, role: role.filter(|r| !r.trim().is_empty()), spawn_step: file.spawn_step_index })
        })
        .collect();
    out.sort_by(|a, b| (a.spawn_step, &a.conversation).cmp(&(b.spawn_step, &b.conversation)));
    out
}

/// One `[Message]` of a system step.
struct Notice<'a> {
    timestamp: Option<DateTime<Utc>>,
    sender: &'a str,
    body: &'a str,
}

/// A system step's text, out of the wrapper `agy` writes around it.
pub fn system_body(content: &str) -> &str {
    // The body sits between two lines that are the tag alone; the sentence above them names it too.
    const OPEN: &str = "\n<SYSTEM_MESSAGE>\n";
    let inner = match (content.find(OPEN), content.rfind("\n</SYSTEM_MESSAGE>")) {
        // An empty body's closing line starts on the newline that ends the opening one.
        (Some(open), Some(close)) if open + OPEN.len() <= close => &content[open + OPEN.len()..close],
        (Some(_), Some(_)) => "",
        _ => {
            let bare = content.trim();
            let bare = bare.strip_prefix("<SYSTEM_MESSAGE>").unwrap_or(bare);
            bare.strip_suffix("</SYSTEM_MESSAGE>").unwrap_or(bare)
        }
    };
    inner.trim()
}

/// The messages a system step delivers. A step with none is a reminder to the model.
fn notices(content: &str) -> Vec<Notice<'_>> {
    static HEADER: OnceLock<Regex> = OnceLock::new();
    let header = HEADER.get_or_init(|| {
        Regex::new(r"(?m)^\[Message\]\s+timestamp=(\S+)\s+sender=(\S+)\s+priority=(\S+)\s+content=").expect("valid regex")
    });
    let inner = system_body(content);
    let heads: Vec<regex::Captures<'_>> = header.captures_iter(inner).collect();
    heads
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let whole = c.get(0).expect("group 0 always matches");
            let end = heads.get(i + 1).map_or(inner.len(), |next| next.get(0).expect("group 0").start());
            Notice {
                timestamp: c.get(1).and_then(|t| t.as_str().parse().ok()),
                sender: c.get(2).map_or("", |s| s.as_str()),
                body: inner[whole.end()..end].trim(),
            }
        })
        .collect()
}

/// The conversation a spawn call's result names.
pub fn spawned_conversation(result: &str) -> Option<&str> {
    result.split(|c: char| !(c.is_ascii_hexdigit() || c == '-')).find(|t| t.len() == 36 && Uuid::parse_str(t).is_ok())
}

/// The result steps of commands that went on in the background: those a task notice names.
pub fn backgrounded(loaded: &Loaded) -> HashSet<u64> {
    let systems = loaded.lines.iter().filter(|l| l.step_kind() == StepKind::SystemMessage);
    systems.flat_map(|l| notices(&l.content).into_iter().filter_map(|n| task_step(n.sender))).collect()
}

/// The step a `<conversation>/task-<N>` sender names: the backgrounded command's result step.
fn task_step(sender: &str) -> Option<u64> {
    sender.rsplit_once("/task-")?.1.parse().ok()
}

/// Whether a background task's notice reports failure: a nonzero exit code.
fn task_failed(body: &str) -> bool {
    static EXIT: OnceLock<Regex> = OnceLock::new();
    let exit = EXIT.get_or_init(|| {
        Regex::new(r"(?i)exit(?:ed)?(?:\s+with)?\s+(?:code|status)\s*[:=]?\s*(-?\d+)").expect("valid regex")
    });
    exit.captures(body).and_then(|c| c[1].parse::<i64>().ok()).is_some_and(|code| code != 0)
}

/// A step's saved output, without the timestamp header `agy` writes above it there too.
fn saved_output(files: &SessionFiles, step_index: u64) -> Option<String> {
    let output = std::fs::read_to_string(files.step_output(step_index)).ok()?;
    let text = strip_step_timestamps(&output);
    (!text.trim().is_empty()).then(|| text.to_string())
}

fn image_at(files: &SessionFiles, media: &str) -> Option<RenderedImage> {
    let path = match super::proto::uri_to_path(media) {
        Some(p) => p,
        None if Path::new(media).is_absolute() => media.to_string(),
        None => files.brain().join(media).to_string_lossy().into_owned(),
    };
    crate::image_file::read_image_file(&path).ok()
}

/// The transcript under construction.
struct Builder {
    cid: Uuid,
    turns: Vec<RenderedTurn>,
    /// The assistant turn later planner steps still merge into.
    open: Option<usize>,
    open_has_text: bool,
    /// Call id → the turn and block showing it.
    calls: HashMap<String, (usize, usize)>,
    /// User and assistant steps so far, and turns in the segment since the last checkpoint.
    messages: usize,
    segment_turns: usize,
    /// The step being rendered, and for each turn the steps it was built from.
    step: u64,
    turn_steps: Vec<Vec<u64>>,
}

impl Builder {
    fn uuid(&self, idx: u64) -> String {
        agy_step_uuid(self.cid, idx).to_string()
    }

    fn push(&mut self, turn: RenderedTurn) {
        if matches!(turn, RenderedTurn::User { .. } | RenderedTurn::Assistant { .. }) {
            self.segment_turns += 1;
        }
        self.turns.push(turn);
        self.turn_steps.push(vec![self.step]);
    }

    /// A turn that is not part of a reply ends the reply before it.
    fn push_closing(&mut self, turn: RenderedTurn) {
        self.open = None;
        self.push(turn);
    }

    fn api_error(&mut self, timestamp: Option<DateTime<Utc>>, text: String) {
        self.push_closing(RenderedTurn::ApiError { timestamp, text });
    }

    /// Add a planner step's blocks to the reply being built, starting one if none is open.
    fn planner(&mut self, step: &StepView<'_>, model: Option<String>, effort: Option<String>, blocks: Vec<RenderedBlock>) {
        let uuid = self.uuid(step.idx);
        let has_text = blocks.iter().any(|b| matches!(b, RenderedBlock::Text { .. }));
        let message = self.messages;
        self.messages += 1;
        let turn = match self.open {
            Some(t) => {
                self.turn_steps[t].push(step.idx);
                t
            }
            None => {
                let t = self.turns.len();
                self.push(
                    RenderedTurn::Assistant {
                        timestamp: step.timestamp(),
                        model: None,
                        effort: None,
                        blocks: Vec::new(),
                        uuid: uuid.clone(),
                        edit_index: message,
                        fork_index: message,
                        edit_uuid: uuid.clone(),
                        fork_uuid: uuid.clone(),
                        uuids: Vec::new(),
                        message_ids: Vec::new(),
                        editable: true,
                    }
                );
                self.open = Some(t);
                self.open_has_text = false;
                t
            }
        };
        let RenderedTurn::Assistant { model: m, effort: e, blocks: all, edit_index, fork_index, edit_uuid, fork_uuid, uuids, .. } =
            &mut self.turns[turn]
        else {
            unreachable!("the open turn is an assistant turn");
        };
        for (i, block) in blocks.iter().enumerate() {
            if let RenderedBlock::ToolCall { id, .. } = block {
                self.calls.insert(id.clone(), (turn, all.len() + i));
            }
        }
        all.extend(blocks);
        if m.is_none() {
            *m = model;
        }
        if e.is_none() {
            *e = effort;
        }
        if has_text && !self.open_has_text {
            *edit_uuid = uuid.clone();
            *edit_index = message;
            self.open_has_text = true;
        }
        *fork_index = message;
        *fork_uuid = uuid.clone();
        uuids.push(uuid);
    }

    /// Show `result` under the call it answers; a result step extends the reply's fork cutoff.
    /// The subagent a spawn call's result names, and the role the call gave it.
    fn spawned(&self, call: &str, result: &str) -> Option<(String, String)> {
        let &(turn, block) = self.calls.get(call)?;
        let RenderedTurn::Assistant { blocks, .. } = &self.turns[turn] else { return None };
        let Some(RenderedBlock::ToolCall { name, input_full, .. }) = blocks.get(block) else { return None };
        if tool_name(name) != SPAWN_TOOL {
            return None;
        }
        let role = input_full.get("Role").and_then(|r| r.as_str())?;
        Some((spawned_conversation(result)?.to_string(), role.to_string()))
    }

    fn result(&mut self, call: &str, idx: u64, result: ToolCallResult) {
        let Some(&(turn, block)) = self.calls.get(call) else { return };
        self.turn_steps[turn].push(idx);
        let uuid = self.uuid(idx);
        let message = self.messages;
        self.messages += 1;
        let RenderedTurn::Assistant { blocks, fork_index, fork_uuid, uuids, .. } = &mut self.turns[turn] else { return };
        if let Some(RenderedBlock::ToolCall { result: slot, .. }) = blocks.get_mut(block) {
            *slot = Some(result);
        }
        uuids.push(uuid.clone());
        if self.open == Some(turn) {
            *fork_index = message;
            *fork_uuid = uuid;
        }
    }

    /// Replace a shown result's text: a backgrounded command's output arrives after its result step.
    fn replace_result(&mut self, call: &str, text: String, failed: bool) {
        let Some(&(turn, block)) = self.calls.get(call) else { return };
        let RenderedTurn::Assistant { blocks, .. } = &mut self.turns[turn] else { return };
        if let Some(RenderedBlock::ToolCall { result: Some(r), .. }) = blocks.get_mut(block) {
            r.text = text;
            r.is_error |= failed;
        }
    }

    /// A checkpoint closes the segment above it: those turns can no longer be cut at.
    fn checkpoint(&mut self, timestamp: Option<DateTime<Utc>>, summary: &str) {
        self.open = None;
        for turn in &mut self.turns {
            if let RenderedTurn::User { editable, .. } | RenderedTurn::Assistant { editable, .. } = turn {
                *editable = false;
            }
        }
        let messages_before = std::mem::take(&mut self.segment_turns);
        self.push(RenderedTurn::Compaction { messages_before });
        if !summary.trim().is_empty() {
            self.push(RenderedTurn::Summary { timestamp, content: summary.to_string() });
        }
    }
}

/// Token and model totals over every step that reports usage.
fn stats(loaded: &Loaded, cwd: Option<String>, git_branch: Option<String>) -> SessionStats {
    let mut tokens = TokenBreakdown { input: 0, output: 0, cache_creation: 0, cache_read: 0 };
    let mut context_tokens = 0u64;
    let mut models: Vec<ModelUsage> = Vec::new();
    let mut span: Option<(DateTime<Utc>, DateTime<Utc>)> = None;
    for line in &loaded.lines {
        if let Some(ts) = line.created_at {
            span = Some(span.map_or((ts, ts), |(first, last)| (first.min(ts), last.max(ts))));
        }
        let kind = line.step_kind();
        if !matches!(kind, StepKind::Planner | StepKind::Checkpoint) {
            continue;
        }
        tokens.input = tokens.input.saturating_add(line.input_tokens);
        tokens.output = tokens.output.saturating_add(line.output_tokens);
        tokens.cache_read = tokens.cache_read.saturating_add(line.cache_read_tokens);
        if kind != StepKind::Planner {
            continue;
        }
        // A checkpoint's own request is not what the conversation holds now.
        context_tokens = line.input_tokens.saturating_add(line.cache_read_tokens);
        let (model, effort) = split_model_effort(&line.model);
        if model.is_empty() {
            continue;
        }
        let at = models.iter().position(|m| m.model == model).unwrap_or_else(|| {
            models.push(ModelUsage { model: model.to_string(), turn_count: 0, efforts: Vec::new() });
            models.len() - 1
        });
        models[at].turn_count += 1;
        if let Some(effort) = effort {
            match models[at].efforts.iter_mut().find(|e| e.effort == effort) {
                Some(e) => e.turn_count += 1,
                None => models[at].efforts.push(EffortUsage { effort: effort.to_string(), turn_count: 1 }),
            }
        }
    }
    for m in &mut models {
        m.efforts.sort_by(|a, b| b.turn_count.cmp(&a.turn_count).then_with(|| a.effort.cmp(&b.effort)));
    }
    models.sort_by_key(|m| std::cmp::Reverse(m.turn_count));
    SessionStats::from_totals(cwd, git_branch, span, models, tokens, context_tokens)
}

/// The latest prompt the user typed; a session of slash commands alone is named by its last one.
fn latest_prompt(lines: &[StepLine]) -> Option<&str> {
    let prompts = || lines.iter().rev().filter(|l| l.step_kind() == StepKind::UserInput);
    prompts()
        .find_map(|l| typed_prompt(&l.content))
        .or_else(|| prompts().map(|l| user_text(&l.content)).find(|t| !t.is_empty()))
}

/// Render a loaded session. `load_images` is off for callers that only read text.
pub fn render(loaded: &Loaded, project_label: String, load_images: bool) -> RenderedSession {
    render_steps(loaded, project_label, load_images).0
}

/// A session as `ccm sessions` stores it: the rendered session, what it was read from, and each rendered turn's
/// steps, which a system line, an API error and a summary carry no uuid to recover.
pub struct Reading {
    pub loaded: Loaded,
    pub rendered: RenderedSession,
    pub turn_steps: Vec<Vec<u64>>,
}

/// Read and render the session at `db_path`, keeping what each turn was built from.
pub fn read(db_path: &Path) -> Result<Reading> {
    let loaded = load(db_path)?;
    let (rendered, turn_steps) = render_steps(&loaded, String::new(), true);
    Ok(Reading { loaded, rendered, turn_steps })
}

fn render_steps(loaded: &Loaded, project_label: String, load_images: bool) -> (RenderedSession, Vec<Vec<u64>>) {
    let files = &loaded.files;
    let pairing = Pairing::of(loaded);
    // A subagent's role, from its manifest, else from the call that started it: a fork's copy has no manifests.
    let mut roles: HashMap<String, String> =
        read_manifests(files).into_iter().filter_map(|m| Some((m.conversation, m.role?))).collect();
    let steps = loaded.steps();
    let mut b = Builder {
        cid: files.id,
        turns: Vec::new(),
        open: None,
        open_has_text: false,
        calls: HashMap::new(),
        messages: 0,
        segment_turns: 0,
        step: 0,
        turn_steps: Vec::new(),
    };

    for step in &steps {
        b.step = step.idx;
        let timestamp = step.timestamp();
        match (step.kind(), step.line) {
            (StepKind::UserInput, Some(line)) => {
                b.open = None;
                let text = user_text(&line.content);
                if text.is_empty() && line.media.is_empty() {
                    continue;
                }
                let uuid = b.uuid(step.idx);
                if line.media.is_empty() && text.starts_with('/') && !text.contains('\n') {
                    b.push(RenderedTurn::Command { timestamp, command: text.to_string(), uuids: vec![uuid], output: None });
                    continue;
                }
                let images = if load_images { line.media.iter().filter_map(|m| image_at(files, m)).collect() } else { Vec::new() };
                let message = b.messages;
                b.messages += 1;
                b.push(
                    RenderedTurn::User {
                        timestamp,
                        text: text.to_string(),
                        images,
                        uuid: uuid.clone(),
                        edit_index: message,
                        fork_index: message,
                        edit_uuid: uuid.clone(),
                        fork_uuid: uuid.clone(),
                        uuids: vec![uuid],
                        editable: true,
                        sent_as: None,
                        merged_uuids: Vec::new(),
                    }
                );
            }
            (StepKind::Planner, line) => {
                let progress = step.progress();
                let failure = || {
                    line.and_then(|l| l.error.clone())
                        .or_else(|| step.db.and_then(|d| d.error.clone()))
                        .filter(|e| !e.trim().is_empty())
                };
                let mut blocks: Vec<RenderedBlock> = Vec::new();
                if let Some(line) = line {
                    if !line.thinking.trim().is_empty() {
                        blocks.push(RenderedBlock::ThinkingSummary { text: line.thinking.trim().to_string() });
                    }
                    if !line.content.trim().is_empty() {
                        blocks.push(RenderedBlock::Text { text: line.content.clone() });
                    }
                    let ids = pairing.call_ids.get(&step.idx);
                    for (k, call) in line.tool_calls.iter().enumerate() {
                        let name = tool_name(&call.name);
                        blocks.push(RenderedBlock::ToolCall {
                            id: ids.and_then(|ids| ids.get(k)).cloned().unwrap_or_else(|| format!("agy_step_{}_{k}", step.idx)),
                            name: name.to_string(),
                            input_summary: tool_input_summary(name, &call.args),
                            input_full: call.args.clone(),
                            result: None,
                        });
                    }
                }
                if blocks.is_empty() {
                    match progress {
                        Progress::Canceled => b.api_error(timestamp, CANCELED_TEXT.to_string()),
                        Progress::Error => b.api_error(timestamp, failure().unwrap_or_else(|| "Error".to_string())),
                        _ => {}
                    }
                    continue;
                }
                if progress == Progress::Canceled {
                    blocks.push(RenderedBlock::Text { text: CANCELED_TEXT.to_string() });
                }
                let (model, effort) = line.map_or(("", None), |l| split_model_effort(&l.model));
                let model = (!model.is_empty()).then(|| model.to_string());
                b.planner(step, model, effort.map(str::to_string), blocks);
                if progress == Progress::Error {
                    if let Some(error) = failure() {
                        b.api_error(timestamp, error);
                    }
                }
            }
            (StepKind::ToolResult, line) => {
                let Some(call) = pairing.result_call.get(&step.idx) else { continue };
                let progress = step.progress();
                let mut text = line.map_or("", |l| strip_step_timestamps(&l.content)).to_string();
                // The export froze this line while the command ran on; its output landed beside it.
                if line.is_some_and(|l| Progress::of_line(&l.status) == Progress::Pending) && progress != Progress::Pending {
                    if let Some(output) = saved_output(files, step.idx) {
                        text = output;
                    }
                }
                if text.trim().is_empty() {
                    match progress {
                        Progress::Canceled => text = CANCELED_TEXT.to_string(),
                        Progress::Error => text = step.db.and_then(|d| d.error.clone()).unwrap_or_else(|| "Error".to_string()),
                        _ => {}
                    }
                }
                let images = match line {
                    Some(l) if load_images => l.media.iter().filter_map(|m| image_at(files, m)).collect(),
                    _ => Vec::new(),
                };
                let is_error = matches!(progress, Progress::Canceled | Progress::Error);
                if let Some((child, role)) = b.spawned(call, &text) {
                    roles.entry(child).or_insert(role);
                }
                b.result(call, step.idx, ToolCallResult { text, is_error, images, file_changes: None });
            }
            (StepKind::SystemMessage, Some(line)) => {
                let uuid = b.uuid(step.idx);
                let delivered = notices(&line.content);
                // A reminder to the model carries no message: it shows as the system line it is.
                if delivered.is_empty() && !system_body(&line.content).is_empty() {
                    let content = system_body(&line.content).to_string();
                    b.push_closing(RenderedTurn::System { timestamp, content });
                }
                for notice in delivered {
                    let at = notice.timestamp.or(timestamp);
                    if notice.sender == "system" {
                        b.push_closing(RenderedTurn::System { timestamp: at, content: notice.body.to_string() });
                        continue;
                    }
                    let (status, summary) = match task_step(notice.sender) {
                        Some(task) => {
                            let failed = task_failed(notice.body);
                            if let (Some(call), Some(output)) = (pairing.result_call.get(&task), saved_output(files, task)) {
                                b.replace_result(call, output, failed);
                            }
                            let status = if failed { "failed" } else { "completed" };
                            (status, format!("Background task #{task} {status}"))
                        }
                        None => {
                            let role = roles.get(notice.sender).map_or("Subagent", String::as_str);
                            ("completed", format!("Agent {role} finished"))
                        }
                    };
                    b.push_closing(
                        RenderedTurn::TaskNotification {
                            timestamp: at,
                            uuid: uuid.clone(),
                            status: status.to_string(),
                            summary,
                            result: notice.body.to_string(),
                        }
                    );
                }
            }
            (StepKind::Checkpoint, Some(line)) => b.checkpoint(timestamp, &line.content),
            // A user, system or checkpoint step the export never wrote has nothing to show.
            (_, None) => {}
        }
    }

    let summary = summaries(&files.root).ok().and_then(|s| s.rows.get(&files.id).cloned());
    let meta = loaded.db.as_ref().map(|d| &d.meta);
    let cwd = meta.and_then(|m| m.cwd.clone()).or_else(|| summary.as_ref().and_then(|s| s.workspace.clone()));
    let rows = summaries(&files.root).map(|s| s.rows.clone()).unwrap_or_default();
    let name = conversation_name_on_disk(&files.root, &rows, files.id);
    let prompt = latest_prompt(&loaded.lines);
    let session = RenderedSession {
        project_label,
        id: files.id.to_string(),
        source_path: files.db.to_string_lossy().into_owned(),
        title: pick_title(name.as_deref(), prompt),
        latest_prompt: prompt.map(crate::session::summary::one_line),
        event_count: steps.len(),
        stats: stats(loaded, cwd, meta.and_then(|m| m.git_branch.clone())),
        turns: b.turns,
        provider: Provider::Agy,
    };
    (session, b.turn_steps)
}

/// Read and render the session at `db_path`.
pub fn open(db_path: &Path, project_label: String) -> Result<RenderedSession> {
    Ok(render(&load(db_path)?, project_label, true))
}


/// The effort each subagent ran at, keyed by the id of the `invoke_subagent` call that spawned it.
pub fn subagent_efforts(db_path: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(files) = SessionFiles::from_db(db_path) else { return out };
    let manifests = read_manifests(&files);
    if manifests.is_empty() {
        return out;
    }
    let Ok(loaded) = load(db_path) else { return out };
    let pairing = Pairing::of(&loaded);
    // A manifest that names the planner step takes one of that step's spawn calls: the one asking
    // for its role, else the first still free.
    let mut taken: HashMap<u64, HashSet<usize>> = HashMap::new();
    for m in &manifests {
        let Some(step) = m.spawn_step else { continue };
        let call = pairing.result_call.get(&step).cloned().or_else(|| {
            let line = loaded.lines.iter().find(|l| l.step_index == step && l.step_kind() == StepKind::Planner)?;
            let used = taken.entry(step).or_default();
            let free: Vec<usize> = (0..line.tool_calls.len())
                .filter(|k| tool_name(&line.tool_calls[*k].name) == SPAWN_TOOL && !used.contains(k))
                .collect();
            let asks_for = |k: usize, role: &str| {
                ["Role", "TypeName"].iter().any(|key| {
                    line.tool_calls[k].args.get(key).and_then(|v| v.as_str()).is_some_and(|v| v.eq_ignore_ascii_case(role))
                })
            };
            let by_role = m.role.as_deref().and_then(|role| free.iter().copied().find(|k| asks_for(*k, role)));
            let k = by_role.or(free.first().copied())?;
            used.insert(k);
            pairing.call_ids.get(&step)?.get(k).cloned()
        });
        let Some(call) = call else { continue };
        let Ok(sub) = Uuid::parse_str(&m.conversation) else { continue };
        if let Some(effort) = first_effort(&files.sibling(sub).transcript()) {
            out.insert(call, effort);
        }
    }
    out
}

/// The effort of a subagent's first response: it runs at one, and its export can be megabytes long.
fn first_effort(transcript: &Path) -> Option<String> {
    #[derive(Deserialize)]
    struct Head {
        #[serde(rename = "type", default)]
        kind: String,
        #[serde(default)]
        model: String,
    }
    let file = std::fs::File::open(transcript).ok()?;
    BufReader::new(file).lines().map_while(Result::ok).find_map(|l| {
        let head: Head = serde_json::from_str(&l).ok()?;
        (head.kind == "PLANNER_RESPONSE" && !head.model.is_empty())
            .then(|| split_model_effort(&head.model).1.map(str::to_string))
    })?
}

/// What a turn says, for search and previews: who said it, its texts, its calls, its reasoning.
struct Said<'a> {
    role: &'static str,
    texts: Vec<&'a str>,
    tools: Vec<ToolPreview>,
    thinking: Option<&'a str>,
}

fn said(turn: &RenderedTurn) -> Option<Said<'_>> {
    Some(match turn {
        RenderedTurn::User { text, .. } => Said { role: "user", texts: vec![text.as_str()], tools: Vec::new(), thinking: None },
        RenderedTurn::Command { command, .. } => Said { role: "user", texts: vec![command.as_str()], tools: Vec::new(), thinking: None },
        RenderedTurn::Assistant { blocks, .. } => {
            let mut s = Said { role: "assistant", texts: Vec::new(), tools: Vec::new(), thinking: None };
            for block in blocks {
                match block {
                    RenderedBlock::Text { text } if !text.trim().is_empty() => s.texts.push(text),
                    RenderedBlock::ThinkingSummary { text } | RenderedBlock::Narration { text } if s.thinking.is_none() => {
                        s.thinking = Some(text)
                    }
                    RenderedBlock::ToolCall { name, input_summary, .. } => {
                        s.tools.push(ToolPreview { name: name.clone(), summary: input_summary.clone() })
                    }
                    _ => {}
                }
            }
            s
        }
        _ => return None,
    })
}

/// Apply the message filters to one message. `whole_turn` is the bookmarked path, where a message
/// with nothing to quote is still a result: the bookmark has to show up.
fn hit(
    session_id: Uuid,
    uuid: Uuid,
    ts: Option<i64>,
    said: &Said<'_>,
    query_lower: &str,
    f: &MessageFilters,
    whole_turn: bool,
) -> Option<MessageHit> {
    if f.role.as_deref().is_some_and(|want| want != said.role) {
        return None;
    }
    if f.after.is_some_and(|after| ts.is_none_or(|x| x < after)) || f.before.is_some_and(|before| ts.is_none_or(|x| x >= before)) {
        return None;
    }
    if let Some(tool) = &f.tool {
        if !said.tools.iter().any(|t| t.name.eq_ignore_ascii_case(tool)) {
            return None;
        }
    }
    if f.has_link && !said.texts.iter().any(|t| t.contains("http://") || t.contains("https://")) {
        return None;
    }
    let ((snippet, match_count), tool) = if query_lower.is_empty() {
        match said.texts.first().copied().or(said.thinking.filter(|_| whole_turn)) {
            Some(text) => (snippet_excerpts(text, ""), None),
            None => match pick_tool(&said.tools, f.tool.as_deref()) {
                Some(call) => ((tool_line(call), 0), Some(call.clone())),
                None if whole_turn => (("(no text)".to_string(), 0), None),
                None => return None,
            },
        }
    } else if said.texts.iter().any(|t| t.to_lowercase().contains(query_lower)) {
        (snippet_excerpts(&said.texts.join("\n"), query_lower), None)
    } else {
        return None;
    };
    Some(MessageHit { session_id, uuid: Some(uuid), role: said.role.to_string(), ts, snippet, match_count, tool })
}

/// Global find over one session's export, a line at a time; `false` once the page is full.
/// The database is never opened: a step's text is all the search reads.
pub(crate) fn search_lines(sf: &SearchFile, f: &MessageFilters, query_lower: &str, hits: &mut Hits<'_>) -> bool {
    let Some(files) = SessionFiles::from_db(&sf.path) else { return true };
    let Ok(file) = std::fs::File::open(files.transcript()) else { return true };
    // JSON escapes these, so a query holding one never appears verbatim in a raw line.
    let prefilter = !query_lower.is_empty() && !query_lower.chars().any(|c| c == '"' || c == '\\' || c.is_control());
    for line in BufReader::new(file).lines() {
        let Ok(line) = line else { continue };
        if prefilter && !line.to_lowercase().contains(query_lower) {
            continue;
        }
        let Ok(step) = serde_json::from_str::<StepLine>(&line) else { continue };
        let said = match step.step_kind() {
            StepKind::UserInput => {
                let text = user_text(&step.content);
                if text.is_empty() {
                    continue;
                }
                Said { role: "user", texts: vec![text], tools: Vec::new(), thinking: None }
            }
            StepKind::Planner => Said {
                role: "assistant",
                texts: Some(step.content.as_str()).filter(|c| !c.trim().is_empty()).into_iter().collect(),
                tools: step
                    .tool_calls
                    .iter()
                    .map(|c| {
                        let name = tool_name(&c.name);
                        ToolPreview { name: name.to_string(), summary: tool_input_summary(name, &c.args) }
                    })
                    .collect(),
                thinking: None,
            },
            _ => continue,
        };
        let ts = step.created_at.map(|t| t.timestamp());
        let Some(found) = hit(sf.session_id, agy_step_uuid(files.id, step.step_index), ts, &said, query_lower, f, false) else {
            continue;
        };
        if !hits.push(found) {
            return false;
        }
    }
    true
}

/// Global find restricted to `only` (the session's bookmarks), over rendered turns: a bookmark
/// names any step of a merged reply, and the reply as a whole is what it shows.
pub(crate) fn search_turns(sf: &SearchFile, only: &[Uuid], f: &MessageFilters, query_lower: &str, hits: &mut Hits<'_>) -> bool {
    let Ok(loaded) = load(&sf.path) else { return true };
    let rendered = render(&loaded, String::new(), false);
    for turn in &rendered.turns {
        let Some(uuid) = turn.uuids().iter().filter_map(|u| Uuid::parse_str(u).ok()).find(|u| only.contains(u)) else {
            continue;
        };
        let Some(said) = said(turn) else { continue };
        let ts = turn.timestamp().map(|t| t.timestamp());
        let Some(found) = hit(sf.session_id, uuid, ts, &said, query_lower, f, true) else { continue };
        if !hits.push(found) {
            return false;
        }
    }
    true
}

/// A turn's one-line label: its text, else its reasoning, else the first call it made.
fn label(turn: &RenderedTurn) -> Option<(String, Option<ToolPreview>)> {
    if let RenderedTurn::TaskNotification { summary, .. } = turn {
        return Some((summary.clone(), None));
    }
    let said = said(turn)?;
    if let Some(text) = said.texts.first().copied().or(said.thinking) {
        return Some((text.to_string(), None));
    }
    let call = said.tools.first()?;
    Some((tool_line(call), Some(call.clone())))
}

/// Previews of the turns holding `wanted`, each keyed by the uuid that was asked for.
pub(crate) fn previews(db_path: &Path, wanted: &HashSet<Uuid>) -> HashMap<Uuid, (MessagePreview, bool)> {
    let mut out = HashMap::new();
    let Ok(loaded) = load(db_path) else { return out };
    let rendered = render(&loaded, String::new(), false);
    for turn in &rendered.turns {
        let asked: Vec<Uuid> =
            turn.uuids().iter().filter_map(|u| Uuid::parse_str(u).ok()).filter(|u| wanted.contains(u)).collect();
        if asked.is_empty() {
            continue;
        }
        let Some((text, tool)) = label(turn) else { continue };
        let snippet = one_line_truncated(&text, 60);
        if snippet.is_empty() {
            continue;
        }
        let shown = matches!(turn, RenderedTurn::User { .. } | RenderedTurn::Assistant { .. } | RenderedTurn::Command { .. });
        for uuid in asked {
            let preview = MessagePreview { snippet: snippet.clone(), ts: turn.timestamp(), tool: tool.clone() };
            out.entry(uuid).or_insert((preview, shown));
        }
    }
    out
}

/// Labels for fork points in this session, and whether its transcript shows each.
pub(crate) fn branch_snippets(db_path: &Path, wanted: &HashSet<Uuid>) -> HashMap<Uuid, BranchSnippet> {
    previews(db_path, wanted)
        .into_iter()
        .map(|(uuid, (p, on_path))| (uuid, BranchSnippet { snippet: p.snippet, on_path }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::testkit::*;
    use super::*;
    use serde_json::json;

    fn rendered(s: &mut Fixture) -> RenderedSession {
        render(&load(&s.write().db).unwrap(), "app".into(), true)
    }

    fn shape(r: &RenderedSession) -> Vec<&'static str> {
        r.turns
            .iter()
            .map(|t| match t {
                RenderedTurn::User { .. } => "user",
                RenderedTurn::Assistant { .. } => "assistant",
                RenderedTurn::System { .. } => "system",
                RenderedTurn::Command { .. } => "command",
                RenderedTurn::CommandOutput { .. } => "command_output",
                RenderedTurn::Bash { .. } => "bash",
                RenderedTurn::Summary { .. } => "summary",
                RenderedTurn::TaskNotification { .. } => "task",
                RenderedTurn::PeerMessage { .. } => "peer",
                RenderedTurn::ApiError { .. } => "error",
                RenderedTurn::Interrupted { .. } => "interrupted",
                RenderedTurn::Compaction { .. } => "compaction",
            })
            .collect()
    }

    /// A call as a turn shows it: its id, its tool, and its result's text and error flag.
    type Shown<'a> = (&'a str, &'a str, Option<(&'a str, bool)>);

    fn calls(turn: &RenderedTurn) -> Vec<Shown<'_>> {
        let RenderedTurn::Assistant { blocks, .. } = turn else { panic!("not an assistant turn: {turn:?}") };
        blocks
            .iter()
            .filter_map(|b| match b {
                RenderedBlock::ToolCall { id, name, result, .. } => {
                    Some((id.as_str(), name.as_str(), result.as_ref().map(|r| (r.text.as_str(), r.is_error))))
                }
                _ => None,
            })
            .collect()
    }

    fn step_id(s: &Fixture, idx: u64) -> String {
        agy_step_uuid(s.cid, idx).to_string()
    }

    #[test]
    fn each_turn_names_the_steps_it_was_built_from() {
        let root = temp_root("reading-steps");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("look")
            .planner("Reading.", &[("read_file", json!({ "Path": "/a" }))])
            .result("a")
            .planner("Done.", &[])
            .system("a reminder")
            .checkpoint("what came before")
            .user("again");
        let reading = read(&s.write().db).unwrap();
        assert_eq!(shape(&reading.rendered), ["user", "assistant", "system", "compaction", "summary", "user"]);
        assert_eq!(reading.turn_steps, vec![vec![0], vec![1, 2, 3], vec![4], vec![5], vec![5], vec![6]]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_step_keeps_its_run_and_where_it_was_first_written() {
        let root = temp_root("step-origin");
        let (parent, cid) = (Uuid::new_v4(), Uuid::new_v4());
        let mut s = Fixture::new(&root, cid, "/work/app");
        s.user("copied").step(|st| st.origin = Some((parent, 4))).planner("mine", &[]).user("next");
        let steps = load(&s.write().db).unwrap().db.unwrap().steps;
        assert_eq!(steps[&0].origin, Some((parent, 4)));
        assert_eq!(steps[&1].origin, Some((cid, 1)));
        assert_eq!(steps[&0].execution, steps[&1].execution, "a prompt and its reply are one run");
        assert_ne!(steps[&1].execution, steps[&2].execution, "the next prompt starts another");
        assert_eq!(steps[&1].created_at, Some(s.created_at(1)), "to the nanosecond, which the export cuts to the second");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_reader_reads_a_checkpoint_summary_as_a_recap() {
        let root = temp_root("checkpoint-recap");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("first").planner("one", &[]).checkpoint("The user asked for one.").user("second");
        let doc = crate::session::reader::Doc::open(&s.write().db).unwrap();
        let kinds: Vec<&str> = doc.turns.iter().map(|t| t.kind.label()).collect();
        assert_eq!(kinds, ["user", "assistant", "recap", "user"]);
        assert_eq!(doc.segments, 2);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_reply_merges_its_planner_steps_and_their_results() {
        let root = temp_root("merge");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("fix the test")
            .planner("", &[("read_file", json!({ "Path": "/work/app/a.rs" })), ("default_api:run_command", json!({ "CommandLine": "cargo test" }))])
            .line(|l| l["thinking"] = json!("Reading first."))
            .result("fn add() {}")
            .failed_result("exit status 101")
            .planner("The operator is wrong.", &[("edit_file", json!({ "Path": "/work/app/a.rs" }))])
            .result("edited")
            .planner("Fixed.", &[]);
        let r = rendered(&mut s);
        assert_eq!(shape(&r), vec!["user", "assistant"]);
        assert_eq!((r.provider, r.id.as_str(), r.event_count), (Provider::Agy, s.cid.to_string().as_str(), 7));

        let RenderedTurn::User { text, uuid, fork_uuid, uuids, editable, .. } = &r.turns[0] else { panic!() };
        assert_eq!(text, "fix the test", "out of its envelope");
        assert_eq!((uuid, fork_uuid, uuids), (&step_id(&s, 0), &step_id(&s, 0), &vec![step_id(&s, 0)]));
        assert!(editable);

        let RenderedTurn::Assistant { model, effort, blocks, uuid, edit_uuid, fork_uuid, uuids, timestamp, .. } = &r.turns[1] else {
            panic!()
        };
        assert_eq!((model.as_deref(), effort.as_deref()), (Some("gemini-4-neon"), Some("high")));
        assert_eq!(*timestamp, Some(s.exported_at(1)));
        assert!(matches!(&blocks[0], RenderedBlock::ThinkingSummary { text } if text == "Reading first."));
        assert_eq!(uuid, &step_id(&s, 1), "the first planner step heads the turn");
        assert_eq!(edit_uuid, &step_id(&s, 4), "the first planner step with text");
        assert_eq!(fork_uuid, &step_id(&s, 6), "the last merged step");
        assert_eq!(uuids, &(1..=6).map(|i| step_id(&s, i)).collect::<Vec<_>>(), "every planner and result step");
        assert_eq!(
            calls(&r.turns[1]),
            vec![
                ("call_1_0", "read_file", Some(("fn add() {}", false))),
                ("call_1_1", "run_command", Some(("Encountered error in step execution: exit status 101", true))),
                ("call_4_0", "edit_file", Some(("edited", false))),
            ],
            "ids from the database, the api prefix off the name, the timestamp header off each result"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_canceled_step_only_the_database_kept_still_shows() {
        let root = temp_root("canceled");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("run both")
            .planner("", &[("run_command", json!({ "CommandLine": "sleep 100" })), ("read_file", json!({ "Path": "/x" }))])
            .canceled_result()
            .result("contents")
            .user("next");
        let r = rendered(&mut s);
        assert_eq!(shape(&r), vec!["user", "assistant", "user"]);
        assert_eq!(
            calls(&r.turns[1]),
            vec![
                ("call_1_0", "run_command", Some((CANCELED_TEXT, true))),
                ("call_1_1", "read_file", Some(("contents", false))),
            ],
            "the export skips step 2, and the result after the gap still lands on its own call"
        );
        let RenderedTurn::Assistant { uuids, .. } = &r.turns[1] else { panic!() };
        assert!(uuids.contains(&step_id(&s, 2)), "the canceled step is part of the turn");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn without_the_database_results_pair_by_position() {
        let root = temp_root("no-db");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("go").planner("", &[("read_file", json!({})), ("read_file", json!({}))]).result("one").result("two");
        let files = s.write();
        let mut loaded = load(&files.db).unwrap();
        loaded.db = None;
        let r = render(&loaded, String::new(), false);
        assert_eq!(
            calls(&r.turns[1]),
            vec![("agy_step_1_0", "read_file", Some(("one", false))), ("agy_step_1_1", "read_file", Some(("two", false)))]
        );

        // A database that is not one falls back the same way, as long as the export is there.
        std::fs::write(&files.db, "not a database").unwrap();
        let loaded = load(&files.db).unwrap();
        assert!(loaded.db.is_none());
        assert_eq!(render(&loaded, String::new(), false).turns.len(), 2);
        std::fs::remove_file(files.transcript()).unwrap();
        assert!(load(&files.db).is_err(), "neither source readable");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_backgrounded_command_shows_its_final_output() {
        let root = temp_root("background");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("build it").planner("", &[("run_command", json!({ "CommandLine": "make" }))]).result("Command is running in the background.");
        // The export froze at RUNNING; the row went on to DONE.
        s.line(|l| l["status"] = json!("RUNNING"));
        let task = s.next() - 1;
        let sender = format!("{}/task-{task}", s.cid);
        s.system(&format!(
            "[Message] timestamp=2026-11-24T10:05:00Z sender={sender} priority=MESSAGE_PRIORITY_HIGH content=Command finished with exit code 0."
        ))
        .planner("Built.", &[]);
        let files = s.write();
        std::fs::create_dir_all(files.step_output(task).parent().unwrap()).unwrap();
        let saved = "Created At: 2026-11-24T15:30:20+05:30\nCompleted At: 2026-11-24T15:35:00+05:30\nCommand exited with code 0.\n\nCommand output:\ncc -o app main.c\n";
        std::fs::write(files.step_output(task), saved).unwrap();

        let r = render(&load(&files.db).unwrap(), String::new(), false);
        assert_eq!(shape(&r), vec!["user", "assistant", "task", "assistant"]);
        let output = "Command exited with code 0.\n\nCommand output:\ncc -o app main.c\n";
        assert_eq!(calls(&r.turns[1]), vec![("call_1_0", "run_command", Some((output, false)))], "the saved output, without its header");
        let RenderedTurn::TaskNotification { status, summary, result, uuid, timestamp } = &r.turns[2] else { panic!() };
        assert_eq!((status.as_str(), summary.as_str()), ("completed", format!("Background task #{task} completed").as_str()));
        assert_eq!(result, "Command finished with exit code 0.");
        assert_eq!(uuid, &step_id(&s, 3));
        assert_eq!(timestamp.unwrap().to_rfc3339(), "2026-11-24T10:05:00+00:00", "dated by the message, not the step");

        // Still running: the export's own text stands.
        s.steps[2].status = 2;
        std::fs::remove_file(files.step_output(task)).unwrap();
        s.steps.truncate(3);
        let r = rendered(&mut s);
        assert_eq!(calls(&r.turns[1]), vec![("call_1_0", "run_command", Some(("Command is running in the background.", false)))]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_failed_background_task_marks_its_command() {
        assert!(task_failed("Command finished with exit code 2."));
        assert!(task_failed("Process exited with status: 137"));
        assert!(!task_failed("Command finished with exit code 0."));
        assert!(!task_failed("done"));
        assert_eq!(task_step("f0abcd19-caa0-43bf-b141-b3187605af88/task-12"), Some(12));
        assert_eq!(task_step("f0abcd19-caa0-43bf-b141-b3187605af88"), None);
    }

    #[test]
    fn system_messages_show_only_what_was_sent_to_the_user() {
        let root = temp_root("system");
        let sub = Uuid::new_v4();
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("research this")
            .planner("", &[("invoke_subagent", json!({ "Role": "Researcher", "Prompt": "look" }))])
            .result("spawned")
            .system("Reminder: work efficiently.")
            .system("[Message] timestamp=2026-11-24T10:42:08Z sender=system priority=MESSAGE_PRIORITY_LOW content=[Notice] All your subagents have been stopped.")
            .system(&format!(
                "[Message] timestamp=2026-11-24T10:43:00Z sender={sub} priority=MESSAGE_PRIORITY_HIGH content=## Findings\n\n- one\n- two\n[Message] timestamp=2026-11-24T10:44:00Z sender={} priority=MESSAGE_PRIORITY_HIGH content=second report",
                Uuid::new_v4()
            ))
            .planner("Summarised.", &[]);
        let files = s.write();
        std::fs::create_dir_all(files.subagents_dir()).unwrap();
        std::fs::write(
            files.subagents_dir().join(format!("{sub}.json")),
            json!({ "conversationId": sub, "subagentDescriptor": { "role": "Researcher" }, "spawnStepIndex": 2 }).to_string(),
        )
        .unwrap();

        let r = render(&load(&files.db).unwrap(), String::new(), false);
        assert_eq!(shape(&r), vec!["user", "assistant", "system", "system", "task", "task", "assistant"]);
        let lines: Vec<&str> =
            r.turns.iter().filter_map(|t| if let RenderedTurn::System { content, .. } = t { Some(content.as_str()) } else { None }).collect();
        assert_eq!(lines, vec!["Reminder: work efficiently.", "[Notice] All your subagents have been stopped."], "out of their wrapper");
        let notes: Vec<(&str, &str)> = r
            .turns
            .iter()
            .filter_map(|t| match t {
                RenderedTurn::TaskNotification { summary, result, .. } => Some((summary.as_str(), result.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(
            notes,
            vec![("Agent Researcher finished", "## Findings\n\n- one\n- two"), ("Agent Subagent finished", "second report")],
            "a report keeps its Markdown; an unknown sender is still a subagent"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_report_is_named_by_its_spawn_call_when_no_manifest_says() {
        // A fork's copy keeps the spawn and the report but not the manifest.
        let root = temp_root("subagent-role");
        let sub = Uuid::new_v4();
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("run it")
            .planner("", &[("invoke_subagent", json!({ "Role": "Runner", "Prompt": "echo" }))])
            .result(&format!("Created the following subagent:\n{{\n  \"conversationId\":  \"{sub}\"\n}}"))
            .system(&format!("[Message] timestamp=2026-11-25T09:42:46Z sender={sub} priority=MESSAGE_PRIORITY_HIGH content=from-sub"));
        let r = rendered(&mut s);
        let summaries: Vec<&str> =
            r.turns.iter().filter_map(|t| if let RenderedTurn::TaskNotification { summary, .. } = t { Some(summary.as_str()) } else { None }).collect();
        assert_eq!(summaries, vec!["Agent Runner finished"]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_system_step_is_read_whatever_wraps_its_messages() {
        let message = "[Message] timestamp=2026-11-24T10:43:00Z sender=abc priority=MESSAGE_PRIORITY_HIGH content=report";
        let read = |content: &str| notices(content).iter().map(|n| (n.sender.to_string(), n.body.to_string())).collect::<Vec<_>>();
        let one = vec![("abc".to_string(), "report".to_string())];
        assert_eq!(read(&format!("Preamble naming <SYSTEM_MESSAGE>.\n\n<SYSTEM_MESSAGE>\n{message}\n</SYSTEM_MESSAGE>")), one);
        assert_eq!(read(&format!("<SYSTEM_MESSAGE>\n{message}\n</SYSTEM_MESSAGE>")), one, "no sentence above the tag");
        assert_eq!(read(message), one, "no wrapper at all");
        assert!(read("Preamble.\n\n<SYSTEM_MESSAGE>\n</SYSTEM_MESSAGE>").is_empty(), "an empty body");
        assert_eq!(system_body("Preamble.\n\n<SYSTEM_MESSAGE>\n</SYSTEM_MESSAGE>"), "");
        assert!(read("Reminder: work efficiently.").is_empty());
        assert_eq!(system_body("Preamble.\n\n<SYSTEM_MESSAGE>\nReminder: work efficiently.\n</SYSTEM_MESSAGE>"), "Reminder: work efficiently.");
    }

    #[test]
    fn user_steps_render_as_prompts_commands_or_nothing() {
        let root = temp_root("user");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("/rename better name")
            .user_raw("<USER_SETTINGS_CHANGE>\nThe user changed setting `Model Selection`.\n</USER_SETTINGS_CHANGE>")
            .user("a prompt\nover two lines")
            .user("/not a command\nbecause it has a second line");
        let r = rendered(&mut s);
        assert_eq!(shape(&r), vec!["command", "user", "user"]);
        assert!(matches!(&r.turns[0], RenderedTurn::Command { command, uuids, .. } if command == "/rename better name" && uuids == &vec![step_id(&s, 0)]));
        assert_eq!(r.title, "a prompt over two lines", "the latest prompt that was typed");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_pasted_image_and_a_returned_one_are_loaded() {
        let root = temp_root("images");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/my app");
        let files = s.files();
        // The smallest valid PNG is not needed: the reader checks the extension and the size.
        let pasted = files.brain().join(".user_uploaded").join("shot.png");
        let returned = files.brain().join(".system_generated").join("logs").join("media").join("out 1.png");
        for p in [&pasted, &returned] {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, [0x89, b'P', b'N', b'G']).unwrap();
        }
        s.user("look").line(|l| l["media"] = json!([pasted.to_string_lossy()]));
        s.planner("", &[("read_file", json!({ "Path": "/x.png" }))])
            .result("image")
            .line(|l| l["media"] = json!([super::super::proto::path_to_uri(&returned.to_string_lossy()), "file:///no/such.png"]));
        let r = rendered(&mut s);
        let RenderedTurn::User { images, .. } = &r.turns[0] else { panic!() };
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].media_type, "image/png");
        let RenderedTurn::Assistant { blocks, .. } = &r.turns[1] else { panic!() };
        let RenderedBlock::ToolCall { result: Some(result), .. } = &blocks[0] else { panic!() };
        assert_eq!(result.images.len(), 1, "a percent-encoded file URI; the missing one is left out");

        let text_only = render(&load(&files.db).unwrap(), String::new(), false);
        let RenderedTurn::User { images, .. } = &text_only.turns[0] else { panic!() };
        assert!(images.is_empty(), "a text-only read loads none");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn failures_and_cancellations_end_the_reply() {
        let root = temp_root("errors");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("go").planner("partial answer", &[]).status("ERROR").line(|l| l["error"] = json!("model overloaded"));
        s.user("again").planner("", &[]).status("CANCELED");
        s.user("once more").planner("thinking out lou", &[]).status("CANCELED");
        // A planner step Esc removed from the export altogether.
        s.user("last").planner("", &[]).status("CANCELED").step(|st| st.line = None);
        let r = rendered(&mut s);
        assert_eq!(shape(&r), vec!["user", "assistant", "error", "user", "error", "user", "assistant", "user", "error"]);
        let errors: Vec<&str> =
            r.turns.iter().filter_map(|t| if let RenderedTurn::ApiError { text, .. } = t { Some(text.as_str()) } else { None }).collect();
        assert_eq!(errors, vec!["model overloaded", CANCELED_TEXT, CANCELED_TEXT]);
        let RenderedTurn::Assistant { blocks, .. } = &r.turns[6] else { panic!() };
        assert!(matches!(&blocks[1], RenderedBlock::Text { text } if text == CANCELED_TEXT), "what was said before the cancel is kept");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_checkpoint_divides_the_transcript_and_stays_out_of_the_context_size() {
        let root = temp_root("checkpoint");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("first").planner("one", &[]).user("second").planner("two", &[]).checkpoint("So far: two answers.").user("third").planner("three", &[]);
        let r = rendered(&mut s);
        assert_eq!(shape(&r), vec!["user", "assistant", "user", "assistant", "compaction", "summary", "user", "assistant"]);
        assert!(matches!(r.turns[4], RenderedTurn::Compaction { messages_before: 4 }));
        let editable: Vec<bool> = r
            .turns
            .iter()
            .filter_map(|t| match t {
                RenderedTurn::User { editable, .. } | RenderedTurn::Assistant { editable, .. } => Some(*editable),
                _ => None,
            })
            .collect();
        assert_eq!(editable, vec![false, false, false, false, true, true]);
        // Planner steps 1, 3 and 6 report 1000 + idx in, 200 cached, 50 out; the checkpoint 5000 in, 400 out.
        assert_eq!(r.stats.tokens, TokenBreakdown { input: 1001 + 1003 + 1006 + 5000, output: 150 + 400, cache_creation: 0, cache_read: 600 });
        assert_eq!(r.stats.context_tokens, 1006 + 200, "the last planner step's request, not the checkpoint's");
        assert_eq!(r.stats.duration_secs, Some(60));
        assert_eq!(r.stats.models.len(), 1);
        assert_eq!((r.stats.models[0].model.as_str(), r.stats.models[0].turn_count), ("gemini-4-neon", 3));
        assert_eq!(r.stats.models[0].efforts, vec![EffortUsage { effort: "high".into(), turn_count: 3 }]);
        assert_eq!((r.stats.cwd.as_deref(), r.stats.git_branch.as_deref()), (Some("/work/app"), Some("main")));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_title_is_the_rename_then_the_annotation_then_the_prompt() {
        let root = temp_root("title");
        let cid = Uuid::new_v4();
        let mut s = Fixture::new(&root, cid, "/work/app");
        s.user("the first prompt").planner("ok", &[]).user("the latest prompt");
        let files = s.write();
        let title = || render(&load(&files.db).unwrap(), String::new(), false).title;
        assert_eq!(title(), "the latest prompt");
        std::fs::create_dir_all(files.annotation().parent().unwrap()).unwrap();
        std::fs::write(files.annotation(), "title:\"Annotated Name\"\n").unwrap();
        assert_eq!(title(), "Annotated Name");
        write_summaries(&root, &[SummaryFixture { id: cid, title: "Summary Name", ..Default::default() }]);
        assert_eq!(title(), "Summary Name");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_session_with_no_steps_renders_empty() {
        let root = temp_root("empty");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        let r = rendered(&mut s);
        assert!(r.turns.is_empty());
        assert_eq!((r.title.as_str(), r.event_count, r.stats.cwd.as_deref()), ("(untitled)", 0, Some("/work/app")));
        assert!(load(Path::new("/tmp/copied.db")).unwrap_err().to_string().contains("not an Antigravity CLI session"));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_half_written_last_line_waits_for_the_next_read() {
        let root = temp_root("partial");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("go").planner("done", &[]);
        let files = s.write();
        let mut export = std::fs::read_to_string(files.transcript()).unwrap();
        export.push_str(r#"{"step_index":2,"source":"USER_EXPLICIT","type":"USER_INPUT","status":"DONE","content":"half wri"#);
        std::fs::write(files.transcript(), &export).unwrap();
        assert_eq!(load(&files.db).unwrap().lines.len(), 2);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn subagent_efforts_key_on_the_spawning_call() {
        let root = temp_root("efforts");
        // Fixed ids, so the two manifests naming one planner step are read in a known order.
        let (by_result, reviewer, writer) = (Uuid::new_v4(), Uuid::from_u128(1), Uuid::from_u128(2));
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("research")
            .planner("", &[("read_file", json!({})), ("invoke_subagent", json!({ "Role": "Scout" }))])
            .result("file")
            .result("spawned")
            .planner("", &[("invoke_subagent", json!({ "Role": "Writer" })), ("invoke_subagent", json!({ "Role": "Reviewer" }))])
            .result("spawned")
            .result("spawned");
        let files = s.write();
        std::fs::create_dir_all(files.subagents_dir()).unwrap();
        let manifest = |sub: Uuid, role: &str, step: u64| {
            std::fs::write(
                files.subagents_dir().join(format!("{sub}.json")),
                json!({ "conversationId": sub, "subagentDescriptor": { "role": role }, "spawnStepIndex": step }).to_string(),
            )
            .unwrap();
        };
        // One names its result step; two name the planner step that spawned both; one names no step at all.
        manifest(by_result, "Scout", 3);
        manifest(reviewer, "Reviewer", 4);
        manifest(writer, "Writer", 4);
        manifest(Uuid::new_v4(), "Ghost", 99);
        for (sub, model) in [(by_result, "gemini-4-neon-low"), (reviewer, "gemini-4-neon-max"), (writer, "gemini-4-neon")] {
            let mut f = Fixture::new(&root, sub, "/work/app");
            f.user("sub prompt").planner("sub answer", &[]).line(|l| l["model"] = json!(model));
            f.write();
        }

        let want: HashMap<String, String> =
            [("call_1_1", "low"), ("call_4_1", "max")].map(|(k, v)| (k.to_string(), v.to_string())).into();
        assert_eq!(subagent_efforts(&files.db), want, "the reviewer takes the call asking for one; a model with no effort records none");
        assert!(subagent_efforts(&s.files().sibling(Uuid::new_v4()).db).is_empty());
        std::fs::remove_dir_all(&root).ok();
    }

    fn files_of(s: &mut Fixture) -> SearchFile {
        SearchFile { path: s.write().db, session_id: s.cid, only_uuids: None }
    }

    fn search(sf: &SearchFile, f: MessageFilters) -> Vec<MessageHit> {
        crate::store::search_messages(std::slice::from_ref(sf), &MessageFilters { limit: 10, ..f }).0
    }

    #[test]
    fn search_reads_prompts_and_replies_but_not_tool_output() {
        let root = temp_root("search");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("find the needle please")
            .planner("", &[("default_api:run_command", json!({ "CommandLine": "grep needle" }))])
            .result("needle in the output")
            .planner("The needle is in a.rs, see https://example.com/a", &[])
            .user_raw("<USER_SETTINGS_CHANGE>\nneedle setting\n</USER_SETTINGS_CHANGE>");
        let sf = files_of(&mut s);

        let hits = search(&sf, MessageFilters { text: "NEEDLE".into(), ..Default::default() });
        assert_eq!(hits.iter().map(|h| (h.role.as_str(), h.uuid.unwrap())).collect::<Vec<_>>(), vec![
            ("user", agy_step_uuid(s.cid, 0)),
            ("assistant", agy_step_uuid(s.cid, 3)),
        ]);
        assert_eq!(hits[0].snippet, "find the needle please", "the prompt without its envelope");
        assert_eq!(hits[0].ts, Some(s.created_at(0).timestamp()));

        let by_tool = search(&sf, MessageFilters { tool: Some("RUN_COMMAND".into()), ..Default::default() });
        assert_eq!(by_tool.len(), 1);
        assert_eq!(by_tool[0].uuid, Some(agy_step_uuid(s.cid, 1)));
        assert_eq!(by_tool[0].tool.as_ref().map(|t| t.name.as_str()), Some("run_command"), "matched and shown without the api prefix");

        let linked = search(&sf, MessageFilters { has_link: true, ..Default::default() });
        assert_eq!(linked.iter().map(|h| h.uuid.unwrap()).collect::<Vec<_>>(), vec![agy_step_uuid(s.cid, 3)]);
        assert_eq!(search(&sf, MessageFilters { text: "needle".into(), role: Some("user".into()), ..Default::default() }).len(), 1);
        let before = s.created_at(1).timestamp();
        assert_eq!(search(&sf, MessageFilters { text: "needle".into(), before: Some(before), ..Default::default() }).len(), 1);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_query_json_would_escape_still_matches() {
        let root = temp_root("search-escape");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("say \"hello\" to C:\\temp\nplease");
        let sf = files_of(&mut s);
        for query in ["\"hello\"", "c:\\temp", "temp\nplease"] {
            assert_eq!(search(&sf, MessageFilters { text: query.into(), ..Default::default() }).len(), 1, "{query:?}");
        }
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_bookmark_on_any_step_of_a_reply_finds_the_reply() {
        let root = temp_root("search-bookmark");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("go").planner("", &[("read_file", json!({ "Path": "/work/app/a.rs" }))]).result("contents").planner("All done here.", &[]);
        let mut sf = files_of(&mut s);
        // Step 2 is the result step: no text of its own, merged into the reply.
        let result_step = agy_step_uuid(s.cid, 2);
        sf.only_uuids = Some(vec![result_step]);
        let hits = search(&sf, MessageFilters::default());
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].uuid, hits[0].snippet.as_str()), (Some(result_step), "All done here."));
        assert_eq!(search(&sf, MessageFilters { text: "done".into(), ..Default::default() }).len(), 1);
        assert_eq!(search(&sf, MessageFilters { text: "absent".into(), ..Default::default() }).len(), 0);

        let wanted: HashSet<Uuid> = [result_step, agy_step_uuid(s.cid, 0)].into();
        let previews = crate::store::message_previews(&sf.path, &wanted);
        assert_eq!(previews[&result_step].snippet, "All done here.");
        assert_eq!(previews[&agy_step_uuid(s.cid, 0)].snippet, "go");
        assert_eq!(previews[&result_step].ts, Some(s.exported_at(1)));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_reply_of_calls_alone_previews_its_first_call() {
        let root = temp_root("preview-tool");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("go").planner("", &[("read_file", json!({ "Path": "/work/app/a.rs" }))]).result("contents");
        let db = s.write().db;
        let wanted: HashSet<Uuid> = [agy_step_uuid(s.cid, 2)].into();
        let branch = crate::store::branch_snippets(&db, &wanted);
        let snippet = &branch[&agy_step_uuid(s.cid, 2)];
        assert!(snippet.snippet.starts_with("read_file"), "{:?}", snippet.snippet);
        assert!(snippet.on_path);
        let preview = &crate::store::message_previews(&db, &wanted)[&agy_step_uuid(s.cid, 2)];
        assert_eq!(preview.tool.as_ref().map(|t| t.name.as_str()), Some("read_file"));
        std::fs::remove_dir_all(&root).ok();
    }
}
