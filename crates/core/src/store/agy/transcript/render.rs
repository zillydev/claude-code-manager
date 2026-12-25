use std::collections::HashMap;
use std::path::Path;

use anyhow::Result;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::super::{
    agy_step_uuid, conversation_name_on_disk, pick_title, split_model_effort, strip_step_timestamps, summaries, tool_name,
    typed_prompt, user_text, will_retry, Media, Progress, SessionFiles, StepKind, StepLine, SPAWN_TOOL,
};
use super::system::{notices, spawned_conversation, system_body, task_failed, task_step};
use super::{load, read_manifests, Loaded, Pairing, StepView, CANCELED_TEXT};
use crate::image_file::{image_from_bytes, MAX_IMAGE_BYTES};
use crate::session::display::tool_input_summary;
use crate::session::render::tool_tokens::{attribute_blocks, positive_diff};
use crate::session::render::{
    EffortUsage, ModelUsage, RenderedBlock, RenderedImage, RenderedSession, RenderedTurn, SessionStats, StepMeta, TokenBreakdown,
    ToolCallResult,
};
use crate::store::Provider;

/// A step's saved output, without the timestamp header `agy` writes above it there too.
fn saved_output(files: &SessionFiles, step_index: u64) -> Option<String> {
    let output = std::fs::read_to_string(files.step_output(step_index)).ok()?;
    let text = strip_step_timestamps(&output);
    (!text.trim().is_empty()).then(|| text.to_string())
}

fn image_at(files: &SessionFiles, media: &Media) -> Option<RenderedImage> {
    let media = match media {
        Media::File(file) => file,
        Media::Inline { media_type, bytes } => return image_from_bytes(media_type, bytes, MAX_IMAGE_BYTES).ok(),
    };
    let path = match super::super::proto::uri_to_path(media) {
        Some(p) => p,
        None if Path::new(media).is_absolute() => media.to_string(),
        None => files.brain().join(media).to_string_lossy().into_owned(),
    };
    crate::image_file::read_image_file(&path).ok()
}

/// One planner step's slice of its assistant turn, kept to attribute its next-request context delta.
struct PlannerStep {
    turn: usize,
    blocks: std::ops::Range<usize>,
    request: Option<u64>,
    closed_by_other: bool,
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
    planner_steps: Vec<PlannerStep>,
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
        self.close_reply();
        self.push(turn);
    }

    fn close_reply(&mut self) {
        self.open = None;
        if let Some(last) = self.planner_steps.last_mut() {
            last.closed_by_other = true;
        }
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
                        fast: None,
                        blocks: Vec::new(),
                        uuid: uuid.clone(),
                        edit_index: message,
                        fork_index: message,
                        edit_uuid: uuid.clone(),
                        fork_uuid: uuid.clone(),
                        uuids: Vec::new(),
                        message_ids: Vec::new(),
                        context_tokens: None,
                        step_meta: StepMeta::default(),
                        block_times: Vec::new(),
                        editable: true,
                    }
                );
                self.open = Some(t);
                self.open_has_text = false;
                t
            }
        };
        let RenderedTurn::Assistant {
            model: m, effort: e, blocks: all, edit_index, fork_index, edit_uuid, fork_uuid, uuids, context_tokens, block_times, ..
        } = &mut self.turns[turn]
        else {
            unreachable!("the open turn is an assistant turn");
        };
        let start = all.len();
        for (i, block) in blocks.iter().enumerate() {
            if let RenderedBlock::ToolCall { id, .. } = block {
                self.calls.insert(id.clone(), (turn, start + i));
            }
        }
        block_times.extend(std::iter::repeat_n(step.timestamp(), blocks.len()));
        all.extend(blocks);
        let end = all.len();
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
        let request = step.line.map(StepLine::request).filter(|&n| n > 0);
        if let Some(request) = request {
            *context_tokens = Some(request);
        }
        self.planner_steps.push(PlannerStep { turn, blocks: start..end, request, closed_by_other: false });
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
        self.close_reply();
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

    fn attribute_tool_tokens(&mut self) {
        for pair in self.planner_steps.windows(2) {
            let (prev, next) = (&pair[0], &pair[1]);
            if prev.closed_by_other || prev.turn != next.turn {
                continue;
            }
            let Some(delta) = positive_diff(prev.request, next.request) else { continue };
            if let Some(RenderedTurn::Assistant { blocks, .. }) = self.turns.get_mut(prev.turn) {
                if let Some(slice) = blocks.get_mut(prev.blocks.clone()) {
                    attribute_blocks(slice, Some(delta));
                }
            }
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
        // A checkpoint's own request is not what the conversation holds now, and a step agy is still writing has
        // no usage yet: it reads as 0 and keeps the last size.
        let request = line.request();
        if request > 0 {
            context_tokens = request;
        }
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
    render_steps(loaded, project_label, load_images, Generating::Draw).0
}

/// What a render does with the planner rows agy is still writing, which grow as their reply streams.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Generating {
    /// Drawn as far as written: a reader with no stream of its own sees the reply grow.
    #[default]
    Draw,
    /// Left out until finished: a reader that draws the reply from the stream itself would otherwise draw it twice.
    Leave,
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
    let (rendered, turn_steps) = render_steps(&loaded, String::new(), true, Generating::Draw);
    Ok(Reading { loaded, rendered, turn_steps })
}

fn render_steps(
    loaded: &Loaded,
    project_label: String,
    load_images: bool,
    generating: Generating,
) -> (RenderedSession, Vec<Vec<u64>>) {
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
        planner_steps: Vec::new(),
    };

    for (at, step) in steps.iter().enumerate() {
        b.step = step.idx;
        let timestamp = step.timestamp();
        match (step.kind(), step.line) {
            (StepKind::UserInput, Some(line)) => {
                b.close_reply();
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
                if generating == Generating::Leave && progress == Progress::Pending {
                    continue;
                }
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
                            context_tokens: None,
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
            (StepKind::ApiError, line) => {
                let error = line.and_then(|l| l.error.as_ref()).or_else(|| step.db.and_then(|d| d.error.as_ref()));
                let next = steps.get(at + 1);
                let prompt = next.filter(|n| n.kind() == StepKind::UserInput).map(|n| n.line.map_or("", |l| user_text(&l.content)));
                // An attempt tried again is not how the turn ended: by agy, unless a prompt came before any answer, or by
                // the app, which answers a 404 with `continue` and until then says itself that it retries.
                let retried = |e: &str| match prompt {
                    _ if will_retry(e) => prompt.is_none(),
                    Some(said) => e.starts_with("NOT_FOUND") && said.trim() == "continue",
                    None => e.starts_with("NOT_FOUND") && next.is_none() && generating == Generating::Leave,
                };
                if let Some(error) = error.filter(|e| !retried(e)) {
                    b.api_error(timestamp, error.clone());
                }
            }
            (StepKind::Checkpoint, Some(line)) => b.checkpoint(timestamp, &line.content),
            // A user, system or checkpoint step the export never wrote has nothing to show.
            (_, None) => {}
        }
    }

    b.attribute_tool_tokens();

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
    open_with(db_path, project_label, Generating::Draw)
}

/// `open`, with the planner rows agy is still writing drawn or left out as `generating` says.
pub fn open_with(db_path: &Path, project_label: String, generating: Generating) -> Result<RenderedSession> {
    Ok(render_steps(&load(db_path)?, project_label, true, generating).0)
}

#[cfg(test)]
mod tests {
    use crate::store::agy::testkit::*;
    use crate::store::agy::DONE;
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

    /// A reply agy is still writing (its planner row at 8, generating, growing with the stream, as agy 1.5.25 writes
    /// it) draws as far as written, or is left out for a reader that draws the stream itself; a finished one draws.
    #[test]
    fn a_planner_row_still_generating_is_drawn_or_left_out_as_asked() {
        let root = temp_root("generating");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("first").planner("A finished reply.", &[]).user("second").planner("Half a rep", &[]);
        s.generating();
        let db = s.write().db;
        let drawn = open_with(&db, "app".into(), Generating::Draw).unwrap();
        assert_eq!(shape(&drawn), ["user", "assistant", "user", "assistant"], "as far as written");
        let left = open_with(&db, "app".into(), Generating::Leave).unwrap();
        assert_eq!(shape(&left), ["user", "assistant", "user"], "the stream draws it until it finishes");
        assert_eq!(shape(&open(&db, "app".into()).unwrap()), shape(&drawn), "`open` draws it");
        std::fs::remove_dir_all(&root).ok();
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
            .line(|l| l["media"] = json!([crate::store::agy::proto::path_to_uri(&returned.to_string_lossy()), "file:///no/such.png"]));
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
    fn an_api_error_that_ended_a_turn_is_drawn_and_a_retried_one_is_not() {
        let root = temp_root("api-errors");
        let retried = "API error (attempt 1): request failed: 503";
        let last = "RESOURCE_EXHAUSTED (code 429): Resource has been exhausted";
        for exported in [true, false] {
            let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
            s.user("go").api_error(retried).api_error(retried).planner("recovered", &[]);
            s.user("again").api_error(retried).user("never mind").api_error(last);
            let files = s.write();
            if !exported {
                std::fs::remove_file(files.transcript()).unwrap();
            }
            let r = render(&load(&files.db).unwrap(), "app".into(), true);
            assert_eq!(shape(&r), ["user", "assistant", "user", "error", "user", "error"], "exported: {exported}");
            let errors: Vec<&str> =
                r.turns.iter().filter_map(|t| if let RenderedTurn::ApiError { text, .. } = t { Some(text.as_str()) } else { None }).collect();
            assert_eq!(errors, [retried, last]);
        }

        let missing = "NOT_FOUND (code 404): Requested entity was not found.";
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("go").api_error(missing);
        let loaded = load(&s.write().db).unwrap();
        let drawn = |generating| shape(&render_steps(&loaded, String::new(), true, generating).0);
        assert_eq!(drawn(Generating::Draw), ["user", "error"]);
        assert_eq!(drawn(Generating::Leave), ["user"], "the live app may be about to retry it");
        s.user("continue").planner("recovered", &[]);
        assert_eq!(shape(&rendered(&mut s)), ["user", "user", "assistant"], "the app's own retry");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("go").api_error(missing).user("what happened?");
        assert_eq!(shape(&rendered(&mut s)), ["user", "error", "user"]);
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

    /// A planner row reports no usage until its reply finishes, so the context size holds at the last finished
    /// request meanwhile; once it finishes, a smaller size after a compaction replaces it.
    #[test]
    fn a_reply_still_generating_keeps_the_last_context_size() {
        let root = temp_root("generating-context");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("first").planner("one", &[]).line(|l| l["input_tokens"] = json!(150_000));
        s.checkpoint("So far: one answer.").user("second").planner("Half a rep", &[]).generating();
        assert_eq!(rendered(&mut s).stats.context_tokens, 150_000 + 200, "the finished reply's request, not 0");
        s.line(|l| {
            l["status"] = json!("DONE");
            l["input_tokens"] = json!(15_000);
            l["cache_read_tokens"] = json!(200);
        })
        .step(|st| st.status = DONE);
        assert_eq!(rendered(&mut s).stats.context_tokens, 15_000 + 200, "the compacted request, smaller but not 0");
        std::fs::remove_dir_all(&root).ok();
    }

    fn contexts(r: &RenderedSession) -> Vec<Option<u64>> {
        r.turns
            .iter()
            .filter_map(|t| match t {
                RenderedTurn::Assistant { context_tokens, .. } => Some(*context_tokens),
                _ => None,
            })
            .collect()
    }

    /// A reply over several planner steps shows its last request; a checkpoint's request is no reply's, and a step
    /// still generating has no usage until it finishes.
    #[test]
    fn each_reply_shows_its_last_planner_request() {
        let root = temp_root("turn-context");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("first").planner("", &[("read_file", json!({}))]).result("ok").planner("done", &[]);
        s.checkpoint("So far: done.").user("second").planner("Half a rep", &[]).generating();
        assert_eq!(contexts(&rendered(&mut s)), vec![Some(1003 + 200), None]);
        s.line(|l| {
            l["status"] = json!("DONE");
            l["input_tokens"] = json!(15_000);
            l["cache_read_tokens"] = json!(200);
        })
        .step(|st| st.status = DONE);
        assert_eq!(contexts(&rendered(&mut s)), vec![Some(1003 + 200), Some(15_200)], "smaller after the checkpoint");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn planner_steps_attribute_exact_and_parallel_tool_deltas() {
        let root = temp_root("tool-tokens");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("inspect")
            .planner("", &[("read_file", json!({ "Path": "/a" }))])
            .line(|l| {
                l["input_tokens"] = json!(10_000);
                l["cache_read_tokens"] = json!(0);
            })
            .result("file a")
            .planner("", &[("read_file", json!({ "Path": "/b" })), ("read_file", json!({ "Path": "/c" }))])
            .line(|l| {
                l["input_tokens"] = json!(14_200);
                l["cache_read_tokens"] = json!(0);
            })
            .result(&"b".repeat(1_000))
            .result(&"c".repeat(3_000))
            .planner("All read.", &[])
            .line(|l| {
                l["input_tokens"] = json!(22_200);
                l["cache_read_tokens"] = json!(0);
            });
        let r = rendered(&mut s);
        let RenderedTurn::Assistant { blocks, .. } = &r.turns[1] else { panic!() };
        let tokens: Vec<_> = blocks
            .iter()
            .filter_map(|b| match b {
                RenderedBlock::ToolCall { context_tokens, .. } => Some(*context_tokens),
                _ => None,
            })
            .collect();
        assert_eq!(tokens[0], Some(crate::session::render::ToolTokens { tokens: 4_200, exact: true }));
        let (t1, t2) = (tokens[1].unwrap(), tokens[2].unwrap());
        assert!(!t1.exact && !t2.exact);
        assert_eq!(t1.tokens + t2.tokens, 8_000);
        assert!(t2.tokens > t1.tokens * 2, "{t1:?} vs {t2:?}");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn merged_planner_steps_preserve_per_block_timestamps() {
        let root = temp_root("block-times");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("go")
            .planner("first", &[("read_file", json!({ "Path": "/a" }))])
            .line(|l| l["created_at"] = json!("2026-12-18T10:00:05Z"))
            .result("a")
            .planner("second", &[])
            .line(|l| l["created_at"] = json!("2026-12-18T10:04:20Z"));
        let r = rendered(&mut s);
        let RenderedTurn::Assistant { blocks, block_times, .. } = &r.turns[1] else { panic!() };
        assert_eq!(blocks.len(), 3);
        let iso: Vec<String> = block_times.iter().map(|t| t.unwrap().to_rfc3339()).collect();
        assert_eq!(iso, ["2026-12-18T10:00:05+00:00", "2026-12-18T10:00:05+00:00", "2026-12-18T10:04:20+00:00"]);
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
}
