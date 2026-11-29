//! The stream-json wire format, pure: the argv, the lines ccm writes, and stdout turned into [`ChatEvent`]s.
//! Shapes follow `@anthropic-ai/claude-agent-sdk`'s `sdk.d.ts`, whose message types `testdata/sdk-wire.txt` lists.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use claude_code_manager_core::session::display::strip_ansi;
use claude_code_manager_core::session::local_command;
use claude_code_manager_core::session::status::{Report, ReportState};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::{errors, BlockKind, ChatEvent, Question, QueueState, RunState};
use crate::program_status::ProgramStatus;

/// Environment every chat host is started with, beside the user's own.
pub const ENV: &[(&str, &str)] = &[("CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS", "1")];

/// What Claude replays as the user's line when a turn is interrupted.
const INTERRUPT_MARKER: &str = "[Request interrupted by user";

/// The args after the claude entrypoint: `fresh` starts the session (`--session-id`), else `--resume`.
pub fn claude_args(session_id: &str, fresh: bool) -> Vec<String> {
    let mut args: Vec<String> = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--replay-user-messages",
        "--permission-prompt-tool",
        "stdio",
        "--dangerously-skip-permissions",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    args.push(if fresh { "--session-id" } else { "--resume" }.to_string());
    args.push(session_id.to_string());
    args
}

/// The start flags carrying a session's pick, for a host a send spawns.
pub fn start_args(start: &super::commands::Start) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(m) = &start.model {
        args.extend(["--model".to_string(), m.clone()]);
    }
    if let Some(e) = &start.effort {
        args.extend(["--effort".to_string(), e.clone()]);
    }
    args
}

/// What ccm declares at `initialize`: each option changes what Claude sends or does, so a piece turns on only what
/// it draws.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InitOptions {
    pub prompt_suggestions: bool,
    pub agent_progress_summaries: bool,
    pub forward_subagent_text: bool,
    /// An interrupt ends the turn and spares background subagents, which a per-task stop ends instead.
    pub per_task_stop_affordance: bool,
    pub supported_dialog_kinds: Vec<String>,
    pub title: Option<String>,
}

impl InitOptions {
    /// What every chat host declares.
    pub fn host() -> Self {
        InitOptions { per_task_stop_affordance: true, ..InitOptions::default() }
    }
}

/// The `initialize` control request, sent once before anything else, carrying only the options that are on.
pub fn initialize_line(request_id: &str, opts: &InitOptions) -> String {
    let mut request = json!({ "subtype": "initialize" });
    let flags = [
        ("promptSuggestions", opts.prompt_suggestions),
        ("agentProgressSummaries", opts.agent_progress_summaries),
        ("forwardSubagentText", opts.forward_subagent_text),
        ("perTaskStopAffordance", opts.per_task_stop_affordance),
    ];
    for (key, on) in flags {
        if on {
            request[key] = json!(true);
        }
    }
    if !opts.supported_dialog_kinds.is_empty() {
        request["supportedDialogKinds"] = json!(opts.supported_dialog_kinds);
    }
    if let Some(title) = &opts.title {
        request["title"] = json!(title);
    }
    control_line(request_id, &request)
}

/// A prompt, stamped as typed by a person. `uuid` becomes the line's uuid in the session file.
pub fn user_line(uuid: &str, session_id: &str, text: &str) -> String {
    json!({
        "type": "user",
        "uuid": uuid,
        "session_id": session_id,
        "parent_tool_use_id": null,
        "message": { "role": "user", "content": text },
        "origin": { "kind": "human" },
    })
    .to_string()
}

/// What a Stop asks beside the interrupt itself.
#[derive(Default, Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct InterruptOptions {
    /// The prompts of the turn on screen; the CLI stops only a turn that carries one of them. Empty sends none.
    pub for_prompts: Vec<String>,
    /// Stop so that what is queued is read now.
    pub send_now: bool,
}

/// How many of the turn's prompts a Stop names, newest first.
const STOP_NAMES: usize = 8;

/// An interrupt, bare, naming the turn it stops (`for_user_message_uuids`), or asking for what is queued now (`send_now`).
pub fn interrupt_line_with(request_id: &str, opts: &InterruptOptions) -> String {
    let mut request = json!({ "subtype": "interrupt" });
    if opts.send_now {
        request["send_now"] = json!(true);
    } else if !opts.for_prompts.is_empty() {
        let from = opts.for_prompts.len().saturating_sub(STOP_NAMES);
        request["for_user_message_uuids"] = json!(opts.for_prompts[from..]);
    }
    control_line(request_id, &request)
}

/// How long after Claude takes a prompt into a running turn a Stop still puts it back in the queue.
pub const REQUEUE_MS: u64 = 10_000;

/// A prompt written behind: put back in the queue if a Stop crosses Claude taking it into a running turn.
pub fn queued_user_line(uuid: &str, session_id: &str, text: &str) -> String {
    let mut line: Value = serde_json::from_str(&user_line(uuid, session_id, text)).unwrap_or_default();
    line["requeue_if_interrupted_within_ms"] = json!(REQUEUE_MS);
    line.to_string()
}

/// Withdraws a request ccm wrote. Claude may stop the work, but its answer still comes.
pub fn cancel_line(request_id: &str) -> String {
    json!({ "type": "control_cancel_request", "request_id": request_id }).to_string()
}

/// Answers an `AskUserQuestion` request: question text to chosen label(s).
pub fn answer_line(request_id: &str, input: &Value, answers: &BTreeMap<String, String>) -> String {
    let mut updated = input.as_object().cloned().unwrap_or_default();
    let answers: Map<String, Value> = answers.iter().map(|(q, a)| (q.clone(), Value::String(a.clone()))).collect();
    updated.insert("answers".into(), Value::Object(answers));
    control_response(request_id, json!({ "behavior": "allow", "updatedInput": updated }))
}

pub fn allow_line(request_id: &str, input: &Value) -> String {
    let updated = if input.is_object() { input.clone() } else { json!({}) };
    control_response(request_id, json!({ "behavior": "allow", "updatedInput": updated }))
}

pub fn deny_line(request_id: &str, message: &str) -> String {
    control_response(request_id, json!({ "behavior": "deny", "message": message }))
}

/// A deny carrying what the user said to do instead, in the TUI's own words.
pub fn deny_message(text: &str) -> String {
    format!(
        "The user doesn't want to proceed with this tool use. The tool use was rejected (eg. if it was a file edit, the new_string was NOT written to the file). To tell you how to proceed, the user said:\n{text}"
    )
}

/// Any control request ccm writes to Claude.
pub fn control_line(request_id: &str, request: &Value) -> String {
    json!({ "type": "control_request", "request_id": request_id, "request": request }).to_string()
}

/// Declines an MCP server's `elicitation`, as the SDK does for a host with no `onElicitation`.
fn decline_line(request_id: &str) -> String {
    control_response(request_id, json!({ "action": "decline" }))
}

fn error_line(request_id: &str, error: &str) -> String {
    json!({
        "type": "control_response",
        "response": { "subtype": "error", "request_id": request_id, "error": error },
    })
    .to_string()
}

fn control_response(request_id: &str, response: Value) -> String {
    json!({
        "type": "control_response",
        "response": { "subtype": "success", "request_id": request_id, "response": response },
    })
    .to_string()
}

/// What the translator does with a stdout line, by [`classify`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    State,
    Queue,
    Stream,
    Assistant,
    /// A main-thread line: the interrupt marker and each call's result.
    User,
    Permission,
    Decline,
    /// A request ccm cannot serve, answered with an error so the turn does not wait on it.
    Refuse,
    Cancel,
    Response,
    /// The folder's commands, whole, after a reload.
    Commands,
    Result,
    /// Progress the activity row draws: a [`Signal`].
    Signal,
    /// Dropped on purpose, with the reason.
    Ignored(&'static str),
    Unknown,
}

/// A line's class by `type` and subtype (`request.subtype` for `control_request`). Every type in
/// `testdata/sdk-wire.txt` is handled or ignored by name.
pub fn classify(kind: &str, subtype: Option<&str>) -> Class {
    use Class::Ignored;
    match (kind, subtype) {
        ("stream_event", _) => Class::Stream,
        ("assistant", _) => Class::Assistant,
        ("user", _) => Class::User,
        // A result of any subtype ends the turn; the subtype only names why.
        ("result", _) => Class::Result,
        ("command_lifecycle", _) => Class::Queue,
        ("control_response", _) => Class::Response,
        ("control_cancel_request", _) => Class::Cancel,
        ("control_request", Some("can_use_tool")) => Class::Permission,
        ("control_request", Some("elicitation")) => Class::Decline,
        ("control_request", Some("hook_callback" | "mcp_message" | "request_user_dialog")) => Class::Refuse,
        ("system", Some(sub)) => match sub {
            "session_state_changed" => Class::State,
            "init" => Ignored("a turn's model and tools: `get_settings` answers which model and effort answer next"),
            "status" | "thinking_tokens" | "api_retry" | "background_tasks_changed" => Class::Signal,
            "hook_started" | "hook_progress" | "hook_response" => {
                Ignored("sent only with --include-hook-events, which ccm does not pass; the user's hooks take milliseconds")
            }
            "commands_changed" => Class::Commands,
            "task_started" | "task_notification" | "task_progress" | "task_updated" => {
                Ignored("subagents and background tasks: piece tasks")
            }
            "compact_boundary" => Ignored("a compaction's tokens: piece usage (the status lines bracket a compaction)"),
            "local_command_output" => Ignored("a local command's output; 2.1.332 sends its <synthetic> line instead"),
            "notification" => Ignored("a keyed notice: piece attention"),
            "model_refusal_fallback" | "model_refusal_no_fallback" | "session_writes_lost" | "worker_shutting_down" => {
                Ignored("a failure notice: piece errors")
            }
            "informational" | "permission_denied" | "memory_recall" => Ignored("inline notes the TUI shows: piece turn"),
            "control_request_progress" => Ignored("progress of a host request ccm never sends (side_question)"),
            "elicitation_complete" => Ignored("ccm declines every elicitation"),
            "files_persisted" | "plugin_install" | "mirror_error" => Ignored("bookkeeping no piece shows"),
            _ => Class::Unknown,
        },
        ("tool_progress", _) => {
            Ignored("a running tool's elapsed time, sent for a local Bash only under a spend cap (2.1.332): piece tasks")
        }
        ("tool_use_summary", _) => Ignored("a summary of tool calls: piece turn"),
        ("rate_limit_event", _) => Ignored("the plan's limits: pieces usage and errors"),
        ("auth_status", _) => Ignored("signing in: piece errors"),
        ("conversation_reset", _) => Ignored("the session moving to a new id: piece clear"),
        ("prompt_suggestion", _) => Ignored("sent only when initialize asks for it, which ccm does not"),
        ("active_goal", _) => Ignored("the /goal indicator, which the pane does not draw"),
        ("keep_alive", _) => Ignored("a heartbeat with no payload"),
        _ => Class::Unknown,
    }
}

/// What the host does with a line besides emitting events and writing replies.
#[derive(Debug, Clone, PartialEq)]
pub enum Control {
    /// Claude's answer to a control request, by its id: ccm's own, or Claude's echo of an answer it took.
    Answer { request_id: String, outcome: Result<Value, Refusal> },
    /// `system/commands_changed`: the folder's whole new command list.
    Commands(Value),
}

/// Progress Claude reports that is not a [`ChatEvent`]: the translator's fourth output.
#[derive(Clone, Debug, PartialEq)]
pub enum Signal {
    /// `system/status` `requesting`: an API request is out.
    Requesting,
    Compacting,
    Compacted,
    /// `system/thinking_tokens`: Claude's estimate for the block being thought.
    ThinkingTokens(u64),
    Retry { attempt: u32, max: u32, delay_ms: u64, status: Option<u16>, error: Option<String> },
    /// A main-thread `tool_result` arrived for this call.
    ToolDone { tool_use_id: String },
    /// The `result` line's figures, given before its `Result` event.
    TurnStats { duration_ms: u64, interrupted: bool },
    /// `system/background_tasks_changed`: the size of the set of backgrounded tasks.
    Background { count: u32 },
}


/// A control request Claude answered with `subtype: error`.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub error: String,
    pub code: Option<String>,
}

/// A request Claude is waiting on, oldest first in [`Translator::pending`].
struct Pending {
    request_id: String,
    input: Value,
    kind: &'static str,
    msg: String,
}

/// Turns one process's stdout into events, remembering what answering needs.
#[derive(Default)]
pub struct Translator {
    status: Option<ProgramStatus>,
    /// `None` before any turn; `Some(true)` once the last turn's result was a failure other than an interrupt.
    last_failed: Option<bool>,
    interrupted: bool,
    pending: Vec<Pending>,
    /// Answers to control requests ccm does not surface, which Claude would otherwise wait on forever.
    replies: Vec<String>,
    controls: Vec<Control>,
    signals: Vec<Signal>,
    stream: Stream,
    /// The current turn's replayed prompts, uuid to text: what a synthetic error message names as the ones it failed.
    replayed: HashMap<String, String>,
    /// Command outputs already sent: after `compact_boundary` Claude replays the kept tail, an earlier output with it.
    outputs: HashSet<String>,
}

/// The main thread's message being streamed now.
#[derive(Default)]
struct Stream {
    message_id: Option<String>,
    /// Blocks started and forwarded but not stopped; a skipped block type is never in here.
    open: BTreeSet<u32>,
    stopped: usize,
    matched: usize,
    /// `assistant` uuids that arrived before their block's stop, which Claude sends in that order.
    deferred: VecDeque<String>,
}

impl Translator {
    /// The events one stdout line stands for; an unknown or malformed line is none.
    pub fn feed(&mut self, line: &str, now: i64) -> Vec<ChatEvent> {
        if self.status.is_none() {
            self.status = Some(ProgramStatus { state: ReportState::Idle, kind: None, msg: None, since: now });
        }
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { return Vec::new() };
        let mut out = Vec::new();
        let Some(kind) = str_at(&v, "type") else { return out };
        let subtype = match kind {
            "control_request" => v.get("request").and_then(|r| str_at(r, "subtype")),
            _ => str_at(&v, "subtype"),
        };
        match classify(kind, subtype) {
            Class::State => {
                if let Some(state) = v.get("state").and_then(|s| serde_json::from_value::<RunState>(s.clone()).ok()) {
                    self.on_state(state, now);
                    out.push(ChatEvent::State { state });
                }
            }
            Class::Queue => {
                let uuid = str_at(&v, "command_uuid");
                let state = v.get("state").and_then(|s| serde_json::from_value::<QueueState>(s.clone()).ok());
                if let (Some(uuid), Some(state)) = (uuid, state) {
                    out.push(ChatEvent::Queue { uuid: uuid.to_string(), state });
                }
            }
            Class::Stream if main_thread(&v) => {
                if let Some(event) = v.get("event") {
                    self.on_stream(event, &v, &mut out);
                }
            }
            Class::Assistant if main_thread(&v) => self.on_assistant(&v, &mut out),
            Class::User if main_thread(&v) => self.on_user(&v, &mut out),
            Class::Permission => self.on_permission(&v, &mut out),
            Class::Decline => self.reply(&v, decline_line),
            Class::Refuse => self.refuse(&v, subtype),
            // Claude waits on every request it sends, so one nobody has named is still refused.
            Class::Unknown if kind == "control_request" => self.refuse(&v, subtype),
            Class::Cancel => {
                if let Some(id) = str_at(&v, "request_id") {
                    if self.remove_pending(id) {
                        out.push(ChatEvent::RequestCancelled { request_id: id.to_string() });
                    }
                }
            }
            Class::Response => self.on_response(&v, now),
            Class::Commands => {
                if let Some(commands) = v.get("commands").filter(|c| c.is_array()) {
                    self.controls.push(Control::Commands(commands.clone()));
                }
            }
            Class::Result => self.on_result(&v, &mut out),
            Class::Signal => self.signals.extend(signal(&v, subtype)),
            Class::Stream | Class::Assistant | Class::User | Class::Ignored(_) | Class::Unknown => {}
        }
        out
    }

    /// The session's state for the status machine, once claude has reported one.
    pub fn status(&self) -> Option<ProgramStatus> {
        self.status.clone()
    }

    /// The `input` of a request claude is still waiting on, which the answer must echo back.
    pub fn pending_input(&self, request_id: &str) -> Option<&Value> {
        self.pending.iter().find(|p| p.request_id == request_id).map(|p| &p.input)
    }

    /// The host wrote an answer or a refusal for `request_id`: it is no longer pending.
    pub fn answered(&mut self, request_id: &str) {
        self.remove_pending(request_id);
    }

    /// The lines ccm must write back for control requests it answers itself, drained by each call.
    pub fn take_replies(&mut self) -> Vec<String> {
        std::mem::take(&mut self.replies)
    }

    /// Answers to control requests and command-list changes, drained by each call.
    pub fn take_control(&mut self) -> Vec<Control> {
        std::mem::take(&mut self.controls)
    }

    /// Progress for the activity row, drained by each call; a line's signals come before its events.
    pub fn take_signals(&mut self) -> Vec<Signal> {
        std::mem::take(&mut self.signals)
    }

    fn on_state(&mut self, state: RunState, now: i64) {
        let report = match state {
            RunState::Running => {
                self.last_failed = Some(false);
                self.interrupted = false;
                ReportState::Working
            }
            RunState::RequiresAction => ReportState::Blocked,
            RunState::Idle => match self.last_failed {
                None => ReportState::Idle,
                Some(false) => ReportState::Done,
                Some(true) => ReportState::Error,
            },
        };
        self.set_status(report, now);
    }

    fn set_status(&mut self, state: ReportState, now: i64) {
        let next = Report::step(self.status.as_ref().map(ProgramStatus::report), Some(state), now);
        if let Some(r) = next {
            self.status = Some(ProgramStatus { state: r.state, kind: None, msg: None, since: r.since });
        }
        self.refresh_blocked();
    }

    /// A blocked status names the oldest request still waiting, which may arrive after the state change.
    fn refresh_blocked(&mut self) {
        let Some(status) = self.status.as_mut() else { return };
        if status.state != ReportState::Blocked {
            return;
        }
        let first = self.pending.first();
        status.kind = first.map(|p| p.kind.to_string());
        status.msg = first.map(|p| p.msg.clone());
    }

    fn remove_pending(&mut self, request_id: &str) -> bool {
        let before = self.pending.len();
        self.pending.retain(|p| p.request_id != request_id);
        let removed = self.pending.len() != before;
        if removed {
            self.refresh_blocked();
        }
        removed
    }

    /// `line` is the `stream_event` that carries `event`: a prompt's turn names its prompts there.
    fn on_stream(&mut self, event: &Value, line: &Value, out: &mut Vec<ChatEvent>) {
        let index = event.get("index").and_then(Value::as_u64).and_then(|i| u32::try_from(i).ok());
        match str_at(event, "type") {
            Some("message_start") => {
                let Some(message) = event.get("message") else { return };
                let Some(id) = str_at(message, "id") else { return };
                self.flush_deferred(out);
                self.stream = Stream { message_id: Some(id.to_string()), ..Stream::default() };
                let model = str_at(message, "model").map(str::to_string);
                let prompts = line
                    .get("user_message_uuids")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                    .unwrap_or_default();
                out.push(ChatEvent::StreamStart { message_id: id.to_string(), model, prompts });
            }
            Some("content_block_start") => {
                let (Some(index), Some(block)) = (index, event.get("content_block")) else { return };
                let kind = match str_at(block, "type") {
                    Some("text") => BlockKind::Text,
                    Some("thinking") => BlockKind::Thinking,
                    Some("tool_use") => match (str_at(block, "id"), str_at(block, "name")) {
                        (Some(id), Some(name)) => BlockKind::ToolUse { id: id.to_string(), name: name.to_string() },
                        _ => return,
                    },
                    _ => return,
                };
                self.stream.open.insert(index);
                out.push(ChatEvent::BlockStart { index, block: kind, effort: None });
            }
            Some("content_block_delta") => {
                let (Some(index), Some(delta)) = (index, event.get("delta")) else { return };
                if !self.stream.open.contains(&index) {
                    return;
                }
                let (field, make): (&str, fn(u32, String) -> ChatEvent) = match str_at(delta, "type") {
                    Some("text_delta") => ("text", |index, text| ChatEvent::TextDelta { index, text }),
                    Some("thinking_delta") => ("thinking", |index, text| ChatEvent::ThinkingDelta { index, text }),
                    Some("input_json_delta") => {
                        ("partial_json", |index, partial_json| ChatEvent::ToolInputDelta { index, partial_json })
                    }
                    _ => return,
                };
                if let Some(text) = str_at(delta, field).filter(|t| !t.is_empty()) {
                    out.push(make(index, text.to_string()));
                }
            }
            Some("content_block_stop") => {
                let Some(index) = index else { return };
                if !self.stream.open.remove(&index) {
                    return;
                }
                self.stream.stopped += 1;
                out.push(ChatEvent::BlockStop { index });
                if self.stream.matched < self.stream.stopped {
                    if let Some(uuid) = self.stream.deferred.pop_front() {
                        self.stream.matched += 1;
                        let message_id = self.stream.message_id.clone().unwrap_or_default();
                        out.push(ChatEvent::Message { uuid, message_id });
                    }
                }
            }
            _ => {}
        }
    }

    fn on_assistant(&mut self, v: &Value, out: &mut Vec<ChatEvent>) {
        // Claude's synthetic error message has no stream: it is the failure, not a block of the reply.
        if let Some(failure) = errors::api_error(v, &self.replayed) {
            return out.push(ChatEvent::ApiError(failure));
        }
        let (Some(uuid), Some(message)) = (str_at(v, "uuid"), v.get("message")) else { return };
        if str_at(message, "model") == Some("<synthetic>") && v.get("local_command_source").is_some() {
            self.command_output(uuid, user_text(v).concat(), out);
        }
        let Some(message_id) = str_at(message, "id") else { return };
        let block_type = message.get("content").and_then(|c| c.get(0)).and_then(|b| str_at(b, "type"));
        if !matches!(block_type, Some("text" | "thinking" | "tool_use")) {
            return;
        }
        let s = &mut self.stream;
        if s.message_id.as_deref() == Some(message_id) {
            if s.matched >= s.stopped && !s.open.is_empty() {
                s.deferred.push_back(uuid.to_string());
                return;
            }
            s.matched += 1;
        }
        out.push(ChatEvent::Message { uuid: uuid.to_string(), message_id: message_id.to_string() });
    }

    fn command_output(&mut self, uuid: &str, text: String, out: &mut Vec<ChatEvent>) {
        if self.outputs.insert(uuid.to_string()) {
            out.push(ChatEvent::CommandOutput { uuid: uuid.to_string(), text });
        }
    }

    fn flush_deferred(&mut self, out: &mut Vec<ChatEvent>) {
        let message_id = self.stream.message_id.clone().unwrap_or_default();
        for uuid in self.stream.deferred.drain(..) {
            out.push(ChatEvent::Message { uuid, message_id: message_id.clone() });
        }
    }

    /// Answers a request at once; one without a `request_id` cannot be answered.
    fn reply(&mut self, v: &Value, line: impl FnOnce(&str) -> String) {
        if let (Some(request_id), Some(_)) = (str_at(v, "request_id"), v.get("request")) {
            self.replies.push(line(request_id));
        }
    }

    fn refuse(&mut self, v: &Value, subtype: Option<&str>) {
        let error = format!("unsupported control request: {}", subtype.unwrap_or("(no subtype)"));
        self.reply(v, |id| error_line(id, &error));
    }

    fn on_permission(&mut self, v: &Value, out: &mut Vec<ChatEvent>) {
        let (Some(request_id), Some(request)) = (str_at(v, "request_id"), v.get("request")) else { return };
        let Some(tool_name) = str_at(request, "tool_name") else {
            return self.replies.push(error_line(request_id, "can_use_tool without a tool_name"));
        };
        let input = request.get("input").cloned().unwrap_or_else(|| json!({}));
        let tool_use_id = str_at(request, "tool_use_id").unwrap_or_default().to_string();
        let questions = (tool_name == "AskUserQuestion")
            .then(|| input.get("questions").cloned())
            .flatten()
            .and_then(|q| serde_json::from_value::<Vec<Question>>(q).ok())
            .filter(|q| !q.is_empty());
        let pending = match questions {
            Some(questions) => {
                let msg = questions[0].question.clone();
                out.push(ChatEvent::Question { request_id: request_id.to_string(), tool_use_id, questions });
                Pending { request_id: request_id.to_string(), input, kind: "question", msg }
            }
            None => {
                let text = |key| str_at(request, key).map(str::to_string);
                let flag = |key| request.get(key).and_then(Value::as_bool).unwrap_or(false);
                out.push(ChatEvent::Permission {
                    request_id: request_id.to_string(),
                    tool_use_id,
                    tool_name: tool_name.to_string(),
                    input: input.clone(),
                    reason: str_at(request, "decision_reason").map(|r| strip_ansi(r).into_owned()),
                    display_name: text("display_name"),
                    title: text("title"),
                    description: text("description"),
                    default_to_no: flag("default_to_no"),
                    requires_user_interaction: flag("requires_user_interaction"),
                    agent_id: text("agent_id"),
                });
                Pending { request_id: request_id.to_string(), input, kind: "permission", msg: tool_name.to_string() }
            }
        };
        self.pending.retain(|p| p.request_id != request_id);
        self.pending.push(pending);
        self.refresh_blocked();
    }

    /// Every answer goes on as a [`Control::Answer`]. Claude also echoes an answer it took, which settles that
    /// request, and its initialize reply carries the state.
    fn on_response(&mut self, v: &Value, now: i64) {
        let Some(response) = v.get("response") else { return };
        let id = str_at(response, "request_id");
        if let Some(id) = id {
            self.remove_pending(id);
        }
        let state = response.get("response").and_then(|r| r.get("session_state"));
        if let Some(state) = state.and_then(|s| serde_json::from_value::<RunState>(s.clone()).ok()) {
            self.on_state(state, now);
        }
        let Some(id) = id else { return };
        let outcome = match str_at(response, "subtype") {
            Some("error") => Err(Refusal {
                error: str_at(response, "error").unwrap_or("Claude refused the request").to_string(),
                code: str_at(response, "error_code").map(str::to_string),
            }),
            _ => Ok(response.get("response").cloned().unwrap_or(Value::Null)),
        };
        self.controls.push(Control::Answer { request_id: id.to_string(), outcome });
    }

    /// A main-thread `user` line: a prompt Claude replays, the interrupt marker, and each call's result.
    fn on_user(&mut self, v: &Value, out: &mut Vec<ChatEvent>) {
        let text = user_text(v);
        if text.iter().any(|t| t.starts_with(INTERRUPT_MARKER)) {
            self.interrupted = true;
        }
        if let (Some(printed), Some(uuid)) = (local_command::output(&text.concat()), str_at(v, "uuid")) {
            self.command_output(uuid, printed.to_string(), out);
        }
        if let (Some(true), Some(uuid)) = (v.get("isReplay").and_then(Value::as_bool), str_at(v, "uuid")) {
            self.replayed.insert(uuid.to_string(), text.join("\n"));
        }
        let blocks = v.get("message").and_then(|m| m.get("content")).and_then(Value::as_array);
        for b in blocks.into_iter().flatten().filter(|b| str_at(b, "type") == Some("tool_result")) {
            if let Some(id) = str_at(b, "tool_use_id") {
                self.signals.push(Signal::ToolDone { tool_use_id: id.to_string() });
            }
        }
    }

    fn on_result(&mut self, v: &Value, out: &mut Vec<ChatEvent>) {
        let ok = !v.get("is_error").and_then(Value::as_bool).unwrap_or(false);
        let subtype = str_at(v, "subtype").unwrap_or_default().to_string();
        let local = v.get("num_turns").and_then(Value::as_u64) == Some(0);
        let interrupt = !ok
            && subtype == "error_during_execution"
            && (self.interrupted || matches!(str_at(v, "terminal_reason"), Some("aborted_streaming" | "aborted_tools")));
        let result = str_at(v, "result").filter(|t| !t.is_empty()).map(str::to_string);
        let text = if ok {
            result.filter(|_| local)
        } else if interrupt {
            None
        } else {
            result.or_else(|| {
                let errors: Vec<&str> = v
                    .get("errors")
                    .and_then(Value::as_array)
                    .map(|e| e.iter().filter_map(Value::as_str).filter(|t| !t.is_empty()).collect())
                    .unwrap_or_default();
                (!errors.is_empty()).then(|| errors.join("\n"))
            })
        };
        self.last_failed = Some(!ok && !interrupt);
        self.interrupted = false;
        self.pending.clear();
        self.refresh_blocked();
        self.flush_deferred(out);
        let duration_ms = v.get("duration_ms").and_then(Value::as_u64).unwrap_or(0);
        self.signals.push(Signal::TurnStats { duration_ms, interrupted: interrupt });
        self.replayed.clear();
        out.push(ChatEvent::Result { ok, subtype, text, local, interrupted: interrupt });
    }
}

/// A `system` line of [`Class::Signal`] as its signal; a `status` the row does not name is none.
fn signal(v: &Value, subtype: Option<&str>) -> Option<Signal> {
    let u64_at = |key| v.get(key).and_then(Value::as_u64);
    match subtype? {
        "status" => match str_at(v, "status") {
            Some("requesting") => Some(Signal::Requesting),
            Some("compacting") => Some(Signal::Compacting),
            None if v.get("compact_result").is_some_and(|r| !r.is_null()) => Some(Signal::Compacted),
            _ => None,
        },
        "thinking_tokens" => u64_at("estimated_tokens").map(Signal::ThinkingTokens),
        "api_retry" => Some(Signal::Retry {
            attempt: u64_at("attempt").and_then(|n| u32::try_from(n).ok()).unwrap_or(1),
            max: u64_at("max_retries").and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
            delay_ms: u64_at("retry_delay_ms").unwrap_or(0),
            status: u64_at("error_status").and_then(|n| u16::try_from(n).ok()),
            error: str_at(v, "error").map(str::to_string),
        }),
        "background_tasks_changed" => {
            let count = v.get("tasks").and_then(Value::as_array).map_or(0, Vec::len);
            Some(Signal::Background { count: u32::try_from(count).unwrap_or(u32::MAX) })
        }
        _ => None,
    }
}

fn str_at<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// A subagent's lines carry the `tool_use_id` of the call that started it.
fn main_thread(v: &Value) -> bool {
    v.get("parent_tool_use_id").is_none_or(Value::is_null)
}

fn user_text(v: &Value) -> Vec<&str> {
    match v.get("message").and_then(|m| m.get("content")) {
        Some(Value::String(s)) => vec![s.as_str()],
        Some(Value::Array(blocks)) => blocks.iter().filter_map(|b| str_at(b, "text")).collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::activity::RetryCause;
    use super::super::QuestionOption;
    use super::*;

    /// A recording's `meta.claude` and its lines as (stream, raw line), in order, with each file line's `path`.
    struct Recording {
        name: String,
        claude: Option<String>,
        lines: Vec<(String, String)>,
        paths: Vec<Option<String>>,
    }

    impl Recording {
        fn stdout(&self) -> impl Iterator<Item = &str> {
            self.lines.iter().filter(|(s, _)| s == "stdout").map(|(_, l)| l.as_str())
        }
    }

    /// The recording format: a `meta` line, then `{"t", "stdin"|"stdout"|"stderr"|"file": "<raw line>"}`.
    fn load_recording(name: &str, text: &str) -> Recording {
        let mut lines = text.lines().filter(|l| !l.trim().is_empty()).map(|raw| {
            serde_json::from_str::<Value>(raw).unwrap_or_else(|e| panic!("{name}: {e}: {raw}"))
        });
        let meta = lines.next().and_then(|v| v.get("meta").cloned());
        let meta = meta.unwrap_or_else(|| panic!("{name}: the first line is not the meta line"));
        let (lines, paths) = lines
            .map(|v| {
                let stream = ["stdin", "stdout", "stderr", "file"].into_iter().find(|s| v.get(*s).is_some_and(Value::is_string));
                let stream = stream.unwrap_or_else(|| panic!("{name}: not a recorded line: {v}"));
                assert!(v["t"].is_u64(), "{name}: a line without its time: {v}");
                let path = v.get("path").and_then(Value::as_str).map(str::to_string);
                assert_eq!(stream == "file", path.is_some(), "{name}: a file line, and only one, has a path: {v}");
                ((stream.to_string(), v[stream].as_str().unwrap().to_string()), path)
            })
            .unzip();
        Recording { name: name.to_string(), claude: meta["claude"].as_str().map(str::to_string), lines, paths }
    }

    fn testdata() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/chat/testdata")
    }

    fn recording(name: &str) -> Recording {
        load_recording(name, &std::fs::read_to_string(testdata().join(format!("{name}.jsonl"))).unwrap())
    }

    fn all_recordings() -> Vec<Recording> {
        let mut names: Vec<_> = std::fs::read_dir(testdata())
            .unwrap()
            .filter_map(|e| e.unwrap().file_name().to_string_lossy().strip_suffix(".jsonl").map(str::to_string))
            .collect();
        names.sort();
        assert!(names.len() >= 20, "the recordings are in testdata/: {names:?}");
        names.iter().map(|n| recording(n)).collect()
    }

    fn run(rec: &Recording) -> (Translator, Vec<ChatEvent>) {
        let mut t = Translator::default();
        let events = rec.stdout().enumerate().flat_map(|(i, l)| t.feed(l, i as i64)).collect();
        (t, events)
    }

    fn states(events: &[ChatEvent]) -> Vec<RunState> {
        events.iter().filter_map(|e| if let ChatEvent::State { state } = e { Some(*state) } else { None }).collect()
    }

    fn results(events: &[ChatEvent]) -> Vec<ChatEvent> {
        events.iter().filter(|e| matches!(e, ChatEvent::Result { .. })).cloned().collect()
    }

    fn messages(events: &[ChatEvent]) -> Vec<(String, String)> {
        events
            .iter()
            .filter_map(|e| match e {
                ChatEvent::Message { uuid, message_id } => Some((uuid.clone(), message_id.clone())),
                _ => None,
            })
            .collect()
    }

    /// The main thread's recorded blocks; a synthetic error message is the turn's failure, not a block.
    fn recorded_assistants(rec: &Recording) -> Vec<(String, String)> {
        rec.stdout()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["type"] == "assistant" && v["parent_tool_use_id"].is_null() && v["is_api_error_message"] != true)
            .map(|v| (v["uuid"].as_str().unwrap().to_string(), v["message"]["id"].as_str().unwrap().to_string()))
            .collect()
    }

    /// The uuid of the prompt the recorder sent with this text.
    fn prompt_uuid(rec: &Recording, text: &str) -> String {
        rec.lines
            .iter()
            .filter(|(s, _)| s == "stdin")
            .map(|(_, l)| parsed(l))
            .find(|v| v["type"] == "user" && v["message"]["content"] == text)
            .unwrap_or_else(|| panic!("{}: no prompt {text:?}", rec.name))["uuid"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn parsed(line: &str) -> Value {
        serde_json::from_str(line).unwrap()
    }

    /// Feeds `rec`'s stdout, keeping each line's signals and events in the order the host folds them.
    fn signals_and_events(rec: &Recording) -> Vec<(Vec<Signal>, Vec<ChatEvent>)> {
        let mut t = Translator::default();
        rec.stdout().enumerate().map(|(i, l)| (t.feed(l, i as i64), t.take_signals())).map(|(e, s)| (s, e)).collect()
    }

    #[test]
    fn progress_lines_are_signals() {
        let mut t = Translator::default();
        let mut sig = |line: &str| {
            assert!(t.feed(line, 0).is_empty(), "a signal is no event: {line}");
            t.take_signals()
        };
        assert_eq!(sig(r#"{"type":"system","subtype":"status","status":"requesting","user_message_uuids":["u"]}"#), [Signal::Requesting]);
        assert_eq!(sig(r#"{"type":"system","subtype":"status","status":"compacting"}"#), [Signal::Compacting]);
        assert_eq!(sig(r#"{"type":"system","subtype":"status","status":null,"compact_result":"success"}"#), [Signal::Compacted]);
        assert_eq!(sig(r#"{"type":"system","subtype":"status","status":null}"#), [], "a status the row does not name");
        assert_eq!(sig(r#"{"type":"system","subtype":"thinking_tokens","estimated_tokens":294,"estimated_tokens_delta":244}"#), [Signal::ThinkingTokens(294)]);
        assert_eq!(
            sig(r#"{"type":"system","subtype":"api_retry","attempt":2,"max_retries":10,"retry_delay_ms":1033,"error_status":529,"error":"overloaded"}"#),
            [Signal::Retry { attempt: 2, max: 10, delay_ms: 1033, status: Some(529), error: Some("overloaded".into()) }]
        );
        assert_eq!(
            sig(r#"{"type":"system","subtype":"api_retry","attempt":1,"max_retries":10,"retry_delay_ms":500,"error_status":null}"#),
            [Signal::Retry { attempt: 1, max: 10, delay_ms: 500, status: None, error: None }]
        );
        assert_eq!(
            sig(r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"a"},{"task_id":"b"}]}"#),
            [Signal::Background { count: 2 }]
        );
        assert_eq!(sig(r#"{"type":"system","subtype":"background_tasks_changed","tasks":[]}"#), [Signal::Background { count: 0 }]);
        for sub in ["status", "thinking_tokens", "api_retry", "background_tasks_changed"] {
            assert_eq!(classify("system", Some(sub)), Class::Signal, "{sub}");
        }
    }

    #[test]
    fn recorded_retries_name_their_cause_by_status() {
        let retries: Vec<Signal> = signals_and_events(&recording("activity-turn"))
            .into_iter()
            .flat_map(|(s, _)| s)
            .filter(|s| matches!(s, Signal::Retry { .. }))
            .collect();
        assert_eq!(
            retries,
            [
                Signal::Retry { attempt: 1, max: 10, delay_ms: 555, status: Some(529), error: Some("overloaded".into()) },
                Signal::Retry { attempt: 2, max: 10, delay_ms: 1033, status: Some(529), error: Some("overloaded".into()) },
            ]
        );
        assert!(retries.iter().all(|r| matches!(r, Signal::Retry { status, .. } if RetryCause::from_status(*status) == RetryCause::Server)));
    }

    #[test]
    fn a_main_thread_tool_result_ends_its_call_and_a_subagents_does_not() {
        let mut t = Translator::default();
        let main = r#"{"type":"user","parent_tool_use_id":null,"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"a","content":"x"},{"type":"tool_result","tool_use_id":"b","content":"y"}]}}"#;
        assert!(t.feed(main, 0).is_empty());
        assert_eq!(t.take_signals(), [Signal::ToolDone { tool_use_id: "a".into() }, Signal::ToolDone { tool_use_id: "b".into() }]);
        let sub = r#"{"type":"user","parent_tool_use_id":"agent","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"c","content":"z"}]}}"#;
        t.feed(sub, 1);
        assert_eq!(t.take_signals(), []);
        let done: Vec<String> = signals_and_events(&recording("tools-parallel"))
            .into_iter()
            .flat_map(|(s, _)| s)
            .filter_map(|s| if let Signal::ToolDone { tool_use_id } = s { Some(tool_use_id) } else { None })
            .collect();
        assert_eq!(done.len(), 3, "each Read's result: {done:?}");
    }

    #[test]
    fn a_result_gives_its_figures_before_it_and_one_interrupt_for_both() {
        for rec in all_recordings() {
            for (signals, events) in signals_and_events(&rec) {
                let Some(ChatEvent::Result { interrupted, .. }) = events.iter().find(|e| matches!(e, ChatEvent::Result { .. })) else { continue };
                let stats: Vec<&Signal> = signals.iter().filter(|s| matches!(s, Signal::TurnStats { .. })).collect();
                assert_eq!(stats.len(), 1, "{}: one TurnStats per result", rec.name);
                assert!(matches!(stats[0], Signal::TurnStats { interrupted: i, .. } if i == interrupted), "{}", rec.name);
            }
        }
        let ends: Vec<(u64, bool)> = signals_and_events(&recording("activity-turn"))
            .into_iter()
            .flat_map(|(s, _)| s)
            .filter_map(|s| if let Signal::TurnStats { duration_ms, interrupted } = s { Some((duration_ms, interrupted)) } else { None })
            .collect();
        assert_eq!(ends, [(23662, false), (1225, false)]);
        let mut t = Translator::default();
        t.feed(r#"{"type":"system","subtype":"session_state_changed","state":"running"}"#, 0);
        let failed = t.feed(r#"{"type":"result","subtype":"error_during_execution","is_error":true,"num_turns":1,"duration_ms":3000,"result":"","errors":[]}"#, 1);
        assert_eq!(t.take_signals(), [Signal::TurnStats { duration_ms: 3000, interrupted: false }]);
        assert!(matches!(&failed[..], [ChatEvent::Result { ok: false, text: None, interrupted: false, .. }]), "no text is not an interrupt: {failed:?}");
    }

    #[test]
    fn every_interrupt_recording_ends_its_stopped_turn_interrupted() {
        for name in ["interrupt-permission", "interrupt-question", "interrupt-queue-model", "interrupt-queued"] {
            let events: Vec<ChatEvent> = signals_and_events(&recording(name)).into_iter().flat_map(|(_, e)| e).collect();
            assert!(results(&events).iter().any(|r| matches!(r, ChatEvent::Result { interrupted: true, .. })), "{name}: {:?}", results(&events));
        }
    }

    #[test]
    fn args_start_or_resume_the_session() {
        let fresh = claude_args("sid", true);
        assert_eq!(fresh[0], "-p");
        assert!(fresh.contains(&"--permission-prompt-tool".to_string()));
        assert_eq!(&fresh[fresh.len() - 2..], ["--session-id", "sid"]);
        assert_eq!(&claude_args("sid", false)[fresh.len() - 2..], ["--resume", "sid"]);
    }

    #[test]
    fn the_start_flags_carry_each_part_of_the_pick() {
        use super::super::commands::Start;
        let both = Start { model: Some("sonnet".into()), effort: Some("high".into()) };
        assert_eq!(start_args(&both), ["--model", "sonnet", "--effort", "high"]);
        assert_eq!(start_args(&Start { effort: Some("max".into()), ..Start::default() }), ["--effort", "max"]);
        assert!(start_args(&Start::default()).is_empty());
    }

    #[test]
    fn the_question_recording_asks_then_answers() {
        let rec = recording("question");
        let (t, events) = run(&rec);
        let asked = rec.stdout().map(parsed).find(|v| v["type"] == "control_request").unwrap();
        let input = &asked["request"]["input"]["questions"][0];
        assert_eq!(states(&events), [RunState::Running, RunState::RequiresAction, RunState::Running, RunState::Idle]);
        let Some(ChatEvent::Question { request_id, tool_use_id, questions }) =
            events.iter().find(|e| matches!(e, ChatEvent::Question { .. })).cloned()
        else {
            panic!("no question")
        };
        assert_eq!((json!(request_id), json!(tool_use_id)), (asked["request_id"].clone(), asked["request"]["tool_use_id"].clone()));
        assert_eq!(questions.len(), 1);
        assert_eq!(json!(questions[0].question), input["question"]);
        let labels: Vec<Value> = questions[0].options.iter().map(|o| json!(o.label)).collect();
        assert_eq!(labels, input["options"].as_array().unwrap().iter().map(|o| o["label"].clone()).collect::<Vec<_>>());
        assert!(labels.len() == 2 && !questions[0].multi_select);
        assert!(!events.iter().any(|e| matches!(e, ChatEvent::Permission { .. })));
        assert_eq!(messages(&events), recorded_assistants(&rec));
        assert_eq!(results(&events), [ChatEvent::Result { ok: true, subtype: "success".into(), text: None, local: false, interrupted: false }]);
        assert_eq!(t.status().unwrap().state, ReportState::Done);
        assert_eq!(t.pending_input(&request_id), None);
    }

    /// Each session file a recording holds, as ccm would read it: every line's parentUuid is an earlier line's uuid.
    #[test]
    fn recorded_session_files_keep_their_chain() {
        for rec in all_recordings() {
            let mut seen: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
            let mut chained = 0;
            for (i, (stream, line)) in rec.lines.iter().enumerate() {
                if stream != "file" {
                    continue;
                }
                let v = parsed(line);
                let path = rec.paths[i].clone().unwrap_or_else(|| panic!("{}: a file line without its path", rec.name));
                let uuids = seen.entry(path).or_default();
                if let Some(parent) = v.get("parentUuid").and_then(Value::as_str) {
                    assert!(uuids.contains(parent), "{}: line {i}'s parent {parent} is not an earlier line", rec.name);
                    chained += 1;
                }
                if let Some(uuid) = v.get("uuid").and_then(Value::as_str) {
                    uuids.insert(uuid.to_string());
                }
            }
            assert!(chained > 0, "{}: no chained session-file lines", rec.name);
        }
    }

    #[test]
    fn an_interrupt_withdraws_a_pending_request() {
        for name in ["interrupt-question", "interrupt-permission"] {
            let rec = recording(name);
            let (t, events) = run(&rec);
            let asked = events.iter().find_map(|e| match e {
                ChatEvent::Question { request_id, .. } | ChatEvent::Permission { request_id, .. } => Some(request_id.clone()),
                _ => None,
            });
            let asked = asked.unwrap_or_else(|| panic!("{name}: nothing asked"));
            let cancelled = events.iter().position(|e| *e == ChatEvent::RequestCancelled { request_id: asked.clone() });
            let ended = events.iter().position(|e| matches!(e, ChatEvent::Result { .. }));
            assert!(cancelled.is_some() && cancelled < ended, "{name}: the request is withdrawn before the turn ends");
            assert_eq!(
                results(&events),
                [ChatEvent::Result { ok: false, subtype: "error_during_execution".into(), text: None, local: false, interrupted: true }],
                "{name}"
            );
            let s = t.status().unwrap();
            assert_eq!((s.state, s.kind), (ReportState::Done, None), "{name}: an interrupt is not a failure");
            assert_eq!(t.pending_input(&asked), None, "{name}");
        }
    }

    /// The CLI asks one request at a time: a permission in the same message as a question waits for its answer.
    #[test]
    fn two_requests_in_one_message_are_asked_one_at_a_time() {
        let rec = recording("two-requests");
        let mut t = Translator::default();
        let mut asked: Vec<String> = Vec::new();
        for (i, (stream, line)) in rec.lines.iter().enumerate() {
            if stream == "stdin" && parsed(line)["type"] == "control_response" {
                t.answered(parsed(line)["response"]["request_id"].as_str().unwrap());
            }
            if stream != "stdout" {
                continue;
            }
            for e in t.feed(line, i as i64) {
                if let ChatEvent::Question { request_id, .. } | ChatEvent::Permission { request_id, .. } = &e {
                    assert!(asked.iter().all(|a| t.pending_input(a.as_str()).is_none()), "a second request while one is pending");
                    asked.push(request_id.clone());
                }
            }
        }
        let tools: Vec<String> = rec
            .stdout()
            .map(parsed)
            .filter(|v| v["type"] == "control_request")
            .map(|v| v["request"]["tool_name"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(tools, ["AskUserQuestion", "Bash"]);
        assert_eq!(asked.len(), 2);
        assert_eq!(t.status().unwrap().state, ReportState::Done);
    }

    #[test]
    fn recorded_permissions_and_questions_reach_the_pane() {
        for (name, tool) in [("perm-bash", "Bash"), ("perm-edit", "Edit")] {
            let (t, events) = run(&recording(name));
            let asked: Vec<_> = events
                .iter()
                .filter_map(|e| match e {
                    ChatEvent::Permission { tool_name, input, .. } => Some((tool_name.clone(), input.clone())),
                    _ => None,
                })
                .collect();
            assert_eq!(asked.len(), 1, "{name}: {asked:?}");
            assert_eq!(asked[0].0, tool, "{name}");
            assert!(asked[0].1.is_object() && asked[0].1 != json!({}), "{name}: the input reaches the card");
            assert_eq!(t.status().unwrap().state, ReportState::Done, "{name}");
        }
        let question = |name: &str| -> Vec<Question> {
            run(&recording(name))
                .1
                .into_iter()
                .find_map(|e| if let ChatEvent::Question { questions, .. } = e { Some(questions) } else { None })
                .unwrap_or_else(|| panic!("{name}: no question"))
        };
        assert_eq!(question("ask-parts").len(), 2, "two questions in one request");
        let multi = question("ask-multi");
        assert!(multi.len() == 1 && multi[0].multi_select && multi[0].options.len() == 3, "{multi:?}");
    }

    #[test]
    fn streamed_blocks_settle_into_their_recorded_messages() {
        for rec in all_recordings() {
            let (_, events) = run(&rec);
            let settled: Vec<Value> = rec
                .stdout()
                .map(parsed)
                .filter(|v| v["type"] == "assistant" && v["parent_tool_use_id"].is_null())
                .collect();
            let (mut current, mut started, mut stopped, mut matched) = (String::new(), 0, 0, 0);
            let mut text: BTreeMap<String, String> = BTreeMap::new();
            let mut tool_input: BTreeMap<String, String> = BTreeMap::new();
            let mut tool_at: BTreeMap<u32, String> = BTreeMap::new();
            for e in &events {
                match e {
                    ChatEvent::StreamStart { message_id, .. } => (current, started, stopped, matched) = (message_id.clone(), 0, 0, 0),
                    ChatEvent::BlockStart { index, block, .. } => {
                        started += 1;
                        if let BlockKind::ToolUse { id, .. } = block {
                            tool_at.insert(*index, id.clone());
                        }
                    }
                    ChatEvent::TextDelta { text: t, .. } => text.entry(current.clone()).or_default().push_str(t),
                    ChatEvent::ToolInputDelta { index, partial_json } => {
                        tool_input.entry(tool_at[index].clone()).or_default().push_str(partial_json)
                    }
                    ChatEvent::BlockStop { .. } => stopped += 1,
                    ChatEvent::Message { message_id, .. } if *message_id == current => {
                        matched += 1;
                        assert!(matched <= stopped && stopped <= started, "{}: a message before its block stopped", rec.name);
                    }
                    _ => {}
                }
            }
            for v in &settled {
                let block = &v["message"]["content"][0];
                let id = v["message"]["id"].as_str().unwrap();
                if block["type"] == "tool_use" && tool_input.contains_key(block["id"].as_str().unwrap()) {
                    let streamed: Value = serde_json::from_str(&tool_input[block["id"].as_str().unwrap()]).unwrap();
                    // The settled input may add defaults the model never streamed (Edit's replace_all).
                    for (k, v) in streamed.as_object().unwrap() {
                        assert_eq!(Some(v), block["input"].get(k), "{}: a tool's streamed {k} is its settled {k}", rec.name);
                    }
                }
                if let Some(streamed) = text.get(id) {
                    let all: String = settled
                        .iter()
                        .filter(|w| w["message"]["id"] == id && w["message"]["content"][0]["type"] == "text")
                        .map(|w| w["message"]["content"][0]["text"].as_str().unwrap())
                        .collect();
                    assert_eq!(*streamed, all, "{}: message {id}'s streamed text is its settled text", rec.name);
                }
            }
            assert_eq!(messages(&events), recorded_assistants(&rec), "{}", rec.name);
        }
    }

    #[test]
    fn status_follows_the_question_turn() {
        let rec = recording("question");
        let question = rec.stdout().map(parsed).find(|v| v["type"] == "control_request").unwrap()["request"]["input"]
            ["questions"][0]["question"]
            .as_str()
            .unwrap()
            .to_string();
        let mut t = Translator::default();
        let mut seen: Vec<(ReportState, Option<String>, Option<String>)> = Vec::new();
        let mut since = 0;
        for (i, line) in rec.stdout().enumerate() {
            t.feed(line, i as i64);
            let s = t.status().unwrap();
            assert!(s.since >= since, "since never goes back");
            since = s.since;
            let now = (s.state, s.kind, s.msg);
            if seen.last() != Some(&now) {
                seen.push(now);
            }
        }
        assert_eq!(
            seen,
            [
                (ReportState::Idle, None, None),
                (ReportState::Working, None, None),
                (ReportState::Blocked, None, None),
                (ReportState::Blocked, Some("question".into()), Some(question)),
                (ReportState::Blocked, None, None),
                (ReportState::Working, None, None),
                (ReportState::Done, None, None),
            ]
        );
    }

    /// Recordings made before prompts carried `origin`; every newer one must carry it as written.
    const BEFORE_ORIGIN: &[&str] = &[
        "api-retry", "ask-multi", "ask-parts", "background", "code", "interrupt-permission", "interrupt-question",
        "interrupt-queue-model", "interrupt-queued", "local-commands", "md", "perm-bash", "perm-edit", "question",
        "subagent", "thinking", "tool-bash", "tool-edit", "tool-read", "tool-write", "tools-parallel", "two-requests",
        "usage-warning",
    ];

    /// The stdin the recorder wrote, rebuilt with ccm's builders: what the CLI was fed is what ccm writes.
    #[test]
    fn a_guarded_permission_carries_what_the_card_draws() {
        let asked = |name: &str| -> (Value, ChatEvent) {
            let rec = recording(name);
            let raw = rec.stdout().map(parsed).find(|v| v["request"]["subtype"] == "can_use_tool").unwrap();
            let event = run(&rec).1.into_iter().find(|e| matches!(e, ChatEvent::Permission { .. })).unwrap();
            (raw["request"].clone(), event)
        };
        let (raw, event) = asked("requests-guard");
        let ChatEvent::Permission { tool_name, reason, display_name, title, description, default_to_no, requires_user_interaction, agent_id, .. } =
            event
        else {
            unreachable!()
        };
        assert_eq!(tool_name, "Bash");
        assert_eq!(json!(reason), raw["decision_reason"]);
        assert_eq!(json!(display_name), raw["display_name"]);
        assert_eq!(json!(description), raw["description"], "the call's own description, apart from the reason");
        assert_eq!((title, default_to_no, requires_user_interaction, agent_id), (None, false, false, None));

        let (raw, event) = asked("requests-guard-agent");
        let ChatEvent::Permission { agent_id, .. } = event else { unreachable!() };
        assert!(raw["agent_id"].is_string());
        assert_eq!(json!(agent_id), raw["agent_id"], "a subagent's ask names it");
    }

    #[test]
    fn a_permissions_reason_loses_its_escapes_and_its_flags_are_read() {
        let mut t = Translator::default();
        t.feed(r#"{"type":"system","subtype":"session_state_changed","state":"requires_action"}"#, 0);
        let ev = t.feed(
            r#"{"type":"control_request","request_id":"p1","request":{"subtype":"can_use_tool","tool_name":"computer","input":{},"tool_use_id":"tu1","decision_reason":"\u001b[1mNeeds\u001b[0m a person","title":"Use the folder?","description":"d","default_to_no":true,"requires_user_interaction":true}}"#,
            1,
        );
        let [ChatEvent::Permission { reason, title, default_to_no, requires_user_interaction, .. }] = &ev[..] else { panic!("{ev:?}") };
        assert_eq!(reason.as_deref(), Some("Needs a person"));
        assert_eq!(title.as_deref(), Some("Use the folder?"));
        assert!(*default_to_no && *requires_user_interaction);
        let ev = t.feed(
            r#"{"type":"control_request","request_id":"p2","request":{"subtype":"can_use_tool","tool_name":"Write","input":{},"tool_use_id":"tu2","description":"notes.txt"}}"#,
            2,
        );
        assert!(matches!(&ev[..], [ChatEvent::Permission { reason: None, .. }]), "the description is not a reason: {ev:?}");
    }

    #[test]
    fn a_deny_with_words_says_what_the_tui_says() {
        assert_eq!(
            deny_message("use a temp dir"),
            "The user doesn't want to proceed with this tool use. The tool use was rejected (eg. if it was a file edit, the new_string was NOT written to the file). To tell you how to proceed, the user said:\nuse a temp dir"
        );
        let rec = recording("requests-guard");
        let sent = rec.lines.iter().filter(|(s, _)| s == "stdin").map(|(_, l)| parsed(l)).find(|v| v["type"] == "control_response").unwrap();
        let message = sent["response"]["response"]["message"].as_str().unwrap();
        let said = message.rsplit_once('\n').unwrap().1;
        assert_eq!(deny_message(said), message, "the recorded deny is the builder's");
    }

    #[test]
    fn an_options_preview_reaches_the_pane_and_is_left_out_when_absent() {
        let o: QuestionOption = serde_json::from_value(json!({"label": "A", "description": "d", "preview": "```\nx\n```"})).unwrap();
        assert_eq!(o.preview.as_deref(), Some("```\nx\n```"));
        assert_eq!(serde_json::to_value(&o).unwrap()["preview"], "```\nx\n```");
        let bare: QuestionOption = serde_json::from_value(json!({"label": "A"})).unwrap();
        assert!(serde_json::to_value(&bare).unwrap().get("preview").is_none());

        let rec = recording("requests-preview");
        let raw = rec.stdout().map(parsed).find(|v| v["request"]["subtype"] == "can_use_tool").unwrap();
        let Some(ChatEvent::Question { questions, .. }) = run(&rec).1.into_iter().find(|e| matches!(e, ChatEvent::Question { .. })) else {
            panic!("no question")
        };
        let previews: Vec<Value> = questions[0].options.iter().map(|o| json!(o.preview)).collect();
        let recorded: Vec<Value> = raw["request"]["input"]["questions"][0]["options"].as_array().unwrap().iter().map(|o| o["preview"].clone()).collect();
        assert!(recorded.iter().all(Value::is_string), "the recording's options carry previews: {recorded:?}");
        assert_eq!(previews, recorded);
    }

    #[test]
    fn every_recorded_stdin_line_is_what_the_builders_write() {
        let mut built: BTreeMap<&str, usize> = BTreeMap::new();
        for rec in all_recordings() {
            let mut t = Translator::default();
            for (i, (stream, line)) in rec.lines.iter().enumerate() {
                if stream == "stdout" {
                    t.feed(line, i as i64);
                }
                if stream != "stdin" {
                    continue;
                }
                let mut sent = parsed(line);
                if sent["type"] == "user" && sent.get("origin").is_none() && BEFORE_ORIGIN.contains(&rec.name.as_str()) {
                    sent["origin"] = json!({ "kind": "human" });
                }
                let id = sent["request_id"].as_str().unwrap_or_default().to_string();
                let (kind, rebuilt) = match (sent["type"].as_str().unwrap(), &sent["request"]["subtype"]) {
                    ("control_request", s) if s == "initialize" => {
                        let bare = sent["request"].as_object().unwrap().len() == 1;
                        ("initialize", initialize_line(&id, &if bare { InitOptions::default() } else { InitOptions::host() }))
                    }
                    ("control_request", s) if s == "interrupt" => {
                        let r = &sent["request"];
                        // The probes' `cancel_queued` and a send-now naming its message are not what ccm writes.
                        if r.get("cancel_queued").is_some() || r.get("message_uuid").is_some() {
                            continue;
                        }
                        let opts = InterruptOptions {
                            for_prompts: r["for_user_message_uuids"]
                                .as_array()
                                .map(|a| a.iter().map(|u| u.as_str().unwrap().to_string()).collect())
                                .unwrap_or_default(),
                            send_now: r["send_now"] == true,
                        };
                        let kind = if opts.send_now { "send-now" } else if opts.for_prompts.is_empty() { "interrupt" } else { "named-stop" };
                        (kind, interrupt_line_with(&id, &opts))
                    }
                    ("control_request", s) if super::super::control::check(&sent["request"]).is_ok() => {
                        assert!(s.is_string());
                        ("control", control_line(&id, &sent["request"]))
                    }
                    ("control_cancel_request", _) => ("cancel", cancel_line(&id)),
                    // The probes' `priority` is not what ccm writes.
                    ("user", _) if sent.get("priority").is_some() => continue,
                    ("user", _) if sent["message"]["content"].is_string() => {
                        let (uuid, sid, text) = (
                            sent["uuid"].as_str().unwrap(),
                            sent["session_id"].as_str().unwrap(),
                            sent["message"]["content"].as_str().unwrap(),
                        );
                        if sent.get("requeue_if_interrupted_within_ms").is_some() {
                            ("queued-prompt", queued_user_line(uuid, sid, text))
                        } else {
                            ("prompt", user_line(uuid, sid, text))
                        }
                    }
                    ("control_response", _) => {
                        let id = sent["response"]["request_id"].as_str().unwrap();
                        let answer = &sent["response"]["response"];
                        let input = t.pending_input(id).unwrap_or_else(|| panic!("{}: {id} is pending", rec.name)).clone();
                        let line = if answer["behavior"] == "deny" {
                            ("deny", deny_line(id, answer["message"].as_str().unwrap()))
                        } else if let Some(answers) = answer["updatedInput"]["answers"].as_object() {
                            let answers = answers.iter().map(|(q, a)| (q.clone(), a.as_str().unwrap().to_string())).collect();
                            ("answer", answer_line(id, &input, &answers))
                        } else {
                            ("allow", allow_line(id, &input))
                        };
                        t.answered(id);
                        line
                    }
                    _ => continue,
                };
                assert_eq!(parsed(&rebuilt), sent, "{}: {kind}", rec.name);
                *built.entry(kind).or_default() += 1;
            }
        }
        for kind in ["initialize", "prompt", "queued-prompt", "interrupt", "named-stop", "send-now", "answer", "allow", "control", "cancel"] {
            assert!(built.get(kind).is_some_and(|n| *n > 0), "no recorded {kind}: {built:?}");
        }
    }

    #[test]
    fn only_the_recordings_made_before_origin_lack_it() {
        for rec in all_recordings() {
            let prompts: Vec<Value> =
                rec.lines.iter().filter(|(s, _)| s == "stdin").map(|(_, l)| parsed(l)).filter(|v| v["type"] == "user").collect();
            let stamped = prompts.iter().filter(|v| v["origin"] == json!({ "kind": "human" })).count();
            let want = if BEFORE_ORIGIN.contains(&rec.name.as_str()) { 0 } else { prompts.len() };
            assert_eq!(stamped, want, "{}: prompts stamped with origin", rec.name);
        }
    }

    /// Each control request a recording's stdin wrote, by id, and the raw answers Claude gave it.
    fn requests_and_answers(rec: &Recording) -> (Vec<String>, BTreeMap<String, Vec<Value>>) {
        let mut asked = Vec::new();
        let mut answers: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for (stream, line) in &rec.lines {
            let v = parsed(line);
            match (stream.as_str(), v["type"].as_str()) {
                ("stdin", Some("control_request")) => asked.push(v["request_id"].as_str().unwrap().to_string()),
                ("stdout", Some("control_response")) => {
                    let id = v["response"]["request_id"].as_str().unwrap().to_string();
                    answers.entry(id).or_default().push(v["response"].clone());
                }
                _ => {}
            }
        }
        (asked, answers)
    }

    #[test]
    fn every_recorded_request_gets_one_answer_with_its_outcome() {
        let mut refused = 0;
        for rec in all_recordings() {
            let mut t = Translator::default();
            let mut got: BTreeMap<String, Vec<Result<Value, Refusal>>> = BTreeMap::new();
            for (i, line) in rec.stdout().enumerate() {
                t.feed(line, i as i64);
                for c in t.take_control() {
                    if let Control::Answer { request_id, outcome } = c {
                        got.entry(request_id).or_default().push(outcome);
                    }
                }
            }
            let (asked, answers) = requests_and_answers(&rec);
            assert!(!asked.is_empty(), "{}: the recorder's initialize at least", rec.name);
            for id in &asked {
                let raw = &answers.get(id).unwrap_or_else(|| panic!("{}: {id} was never answered", rec.name))[..];
                assert_eq!(raw.len(), 1, "{}: {id} answered once", rec.name);
                let want = if raw[0]["subtype"] == "error" {
                    refused += 1;
                    Err(Refusal {
                        error: raw[0]["error"].as_str().unwrap().to_string(),
                        code: raw[0]["error_code"].as_str().map(str::to_string),
                    })
                } else {
                    Ok(raw[0].get("response").cloned().unwrap_or(Value::Null))
                };
                assert_eq!(got.get(id).map(Vec::as_slice), Some(&[want][..]), "{}: {id}", rec.name);
            }
        }
        assert!(refused >= 2, "the control recording refuses an unknown subtype and an unknown model");
    }

    #[test]
    fn a_refusal_carries_claudes_words_and_code() {
        let (_, answers) = requests_and_answers(&recording("control"));
        let refusals: Vec<(String, Option<String>)> = answers
            .values()
            .flatten()
            .filter(|r| r["subtype"] == "error")
            .map(|r| (r["error"].as_str().unwrap().to_string(), r["error_code"].as_str().map(str::to_string)))
            .collect();
        assert!(refusals.contains(&("Unsupported control request subtype: no_such_thing".into(), Some("unsupported_request".into()))), "{refusals:?}");
        assert!(refusals.iter().any(|(e, c)| e.starts_with("Model '") && e.ends_with("' not found") && c.as_deref() == Some("not_found")), "{refusals:?}");
    }

    #[test]
    fn a_reload_hands_on_the_folders_whole_new_command_list() {
        let rec = recording("control");
        let mut t = Translator::default();
        let (mut initial, mut changed) = (None, Vec::new());
        for (i, line) in rec.stdout().enumerate() {
            t.feed(line, i as i64);
            for c in t.take_control() {
                match c {
                    Control::Answer { outcome: Ok(body), .. } if body.get("commands").is_some() && initial.is_none() => {
                        initial = Some(body["commands"].as_array().unwrap().len())
                    }
                    Control::Commands(list) => changed.push(list.as_array().unwrap().len()),
                    _ => {}
                }
            }
        }
        assert_eq!(changed.len(), 1, "one commands_changed, after reload_skills");
        assert_eq!(Some(changed[0]), initial.map(|n| n + 1), "the skill the prompt wrote is the one more");
        let mut t = Translator::default();
        t.feed(r#"{"type":"system","subtype":"commands_changed","commands":"nope"}"#, 1);
        t.feed(r#"{"type":"system","subtype":"commands_changed"}"#, 1);
        assert!(t.take_control().is_empty(), "a list or nothing");
    }

    #[test]
    fn an_interrupt_spares_the_background_subagent() {
        let rec = recording("control");
        let lines: Vec<(&str, Value)> = rec.lines.iter().map(|(s, l)| (s.as_str(), parsed(l))).collect();
        let interrupt = lines.iter().position(|(s, v)| *s == "stdin" && v["request"]["subtype"] == "interrupt");
        let interrupt = interrupt.expect("the recording interrupts");
        let stdout = |from: usize| lines[from..].iter().filter(|(s, _)| *s == "stdout").map(|(_, v)| v);
        let agent = stdout(0)
            .find(|v| v["subtype"] == "task_started" && v["task_type"] == "local_agent")
            .and_then(|v| v["task_id"].as_str())
            .expect("a background subagent started");
        assert!(!stdout(0).any(|v| v["task_id"] == agent && v["patch"]["status"] == "killed"), "the interrupt killed it");
        assert!(
            stdout(interrupt).any(|v| v["task_id"] == agent && v["subtype"] == "task_notification" && v["status"] == "completed"),
            "the subagent ended on its own after the interrupt"
        );
    }

    #[test]
    fn the_other_builders_take_the_sdk_shapes() {
        assert_eq!(
            parsed(&interrupt_line_with("r1", &InterruptOptions::default())),
            json!({"type":"control_request","request_id":"r1","request":{"subtype":"interrupt"}})
        );
        assert_eq!(
            parsed(&allow_line("r2", &json!({"command": "rm x"}))),
            json!({"type":"control_response","response":{"subtype":"success","request_id":"r2",
                "response":{"behavior":"allow","updatedInput":{"command":"rm x"}}}})
        );
        assert_eq!(
            parsed(&deny_line("r3", "The user declined.")),
            json!({"type":"control_response","response":{"subtype":"success","request_id":"r3",
                "response":{"behavior":"deny","message":"The user declined."}}})
        );
        assert_eq!(parsed(&cancel_line("r4")), json!({"type":"control_cancel_request","request_id":"r4"}));
        assert_eq!(
            parsed(&control_line("r5", &json!({"subtype": "set_model", "model": "sonnet"}))),
            json!({"type":"control_request","request_id":"r5","request":{"subtype":"set_model","model":"sonnet"}})
        );
        assert_eq!(
            parsed(&user_line("u", "s", "hi")),
            json!({"type":"user","uuid":"u","session_id":"s","parent_tool_use_id":null,
                "message":{"role":"user","content":"hi"},"origin":{"kind":"human"}})
        );
        for line in [initialize_line("a", &InitOptions::host()), user_line("u", "s", "multi\nline"), interrupt_line_with("b", &InterruptOptions::default()), cancel_line("c")] {
            assert!(!line.contains('\n'), "one line: {line}");
        }
    }

    #[test]
    fn a_stop_names_the_newest_eight_prompts_or_asks_for_the_queue_now() {
        let request = |opts: &InterruptOptions| parsed(&interrupt_line_with("r", opts))["request"].clone();
        assert_eq!(request(&InterruptOptions::default()), json!({ "subtype": "interrupt" }), "bare");
        let ten: Vec<String> = (0..10).map(|i| format!("p{i}")).collect();
        assert_eq!(
            request(&InterruptOptions { for_prompts: ten.clone(), send_now: false }),
            json!({ "subtype": "interrupt", "for_user_message_uuids": ten[2..] })
        );
        assert_eq!(
            request(&InterruptOptions { for_prompts: ten, send_now: true }),
            json!({ "subtype": "interrupt", "send_now": true }),
            "send-now names no turn"
        );
        let opts: InterruptOptions = serde_json::from_value(json!({ "forPrompts": ["a"], "sendNow": true })).unwrap();
        assert_eq!(opts, InterruptOptions { for_prompts: vec!["a".into()], send_now: true }, "the window's camelCase");
        assert_eq!(serde_json::from_value::<InterruptOptions>(json!({})).unwrap(), InterruptOptions::default());
    }

    #[test]
    fn a_prompt_written_behind_asks_to_be_put_back() {
        let mut want = parsed(&user_line("u", "s", "hi"));
        want["requeue_if_interrupted_within_ms"] = json!(10_000);
        assert_eq!(parsed(&queued_user_line("u", "s", "hi")), want);
        assert!(!queued_user_line("u", "s", "multi\nline").contains('\n'), "one line");
    }

    #[test]
    fn a_prompts_turn_names_its_prompts_on_its_first_message_only() {
        let starts = |name: &str| -> Vec<Vec<String>> {
            run(&recording(name))
                .1
                .into_iter()
                .filter_map(|e| if let ChatEvent::StreamStart { prompts, .. } = e { Some(prompts) } else { None })
                .collect()
        };
        let rec = recording("queue-send-now-all");
        let (b, c) = (prompt_uuid(&rec, "Reply with exactly: now-b"), prompt_uuid(&rec, "Reply with exactly: now-c"));
        assert!(starts("queue-send-now-all").contains(&vec![b, c]), "two prompts taken together are one turn's");
        let reply = starts("turn-reply");
        assert_eq!(reply[0].len(), 1, "{reply:?}");
        assert!(reply[1..].iter().all(Vec::is_empty), "later messages of the turn name none: {reply:?}");
        let bg = starts("background");
        assert!(bg.last().is_some_and(Vec::is_empty), "a follow-up Claude starts itself names none: {bg:?}");
    }

    #[test]
    fn an_interrupt_ends_the_turn_without_text_or_error() {
        let rec = recording("interrupt-queue-model");
        let (_, events) = run(&rec);
        assert_eq!(
            results(&events)[0],
            ChatEvent::Result { ok: false, subtype: "error_during_execution".into(), text: None, local: false, interrupted: true }
        );
        let mut t = Translator::default();
        let mut ended = false;
        for (i, line) in rec.stdout().enumerate() {
            let ev = t.feed(line, i as i64);
            ended |= ev.iter().any(|e| matches!(e, ChatEvent::Result { .. }));
            if ended && ev.contains(&ChatEvent::State { state: RunState::Idle }) {
                break;
            }
        }
        assert_eq!(t.status().unwrap().state, ReportState::Done, "an interrupted turn is done, not failed");
        assert_eq!(messages(&events), recorded_assistants(&rec));
    }

    #[test]
    fn a_message_names_the_model_it_streams_from() {
        for name in ["thinking", "turn-reply"] {
            let (_, events) = run(&recording(name));
            let models: Vec<_> = events
                .iter()
                .filter_map(|e| match e {
                    ChatEvent::StreamStart { model, .. } => Some(model.clone()),
                    _ => None,
                })
                .collect();
            assert!(!models.is_empty() && models.iter().all(|m| m.as_deref() == Some("claude-haiku-5-5")), "{name}: {models:?}");
        }
    }

    #[test]
    fn a_text_block_cut_by_an_interrupt_keeps_its_text_and_its_line() {
        let rec = recording("turn-interrupt-text");
        let (_, events) = run(&rec);
        let cut = recorded_assistants(&rec).pop().unwrap();
        let streamed: String = events
            .iter()
            .filter_map(|e| match e {
                ChatEvent::TextDelta { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(streamed, "Rivers are among the oldest features on");
        let stop = events.iter().rposition(|e| matches!(e, ChatEvent::BlockStop { index: 1 })).unwrap();
        let message = events.iter().position(|e| matches!(e, ChatEvent::Message { uuid, .. } if *uuid == cut.0)).unwrap();
        assert!(stop < message, "the line Claude sent before the block's stop is held until it: {events:?}");
    }

    #[test]
    fn an_interrupted_block_stops_without_a_message() {
        let (_, events) = run(&recording("interrupt-queue-model"));
        let end = events.iter().position(|e| matches!(e, ChatEvent::Result { .. })).unwrap();
        let start = events[..end].iter().rposition(|e| matches!(e, ChatEvent::StreamStart { .. })).unwrap();
        let turn = &events[start..end];
        let count = |f: fn(&ChatEvent) -> bool| turn.iter().filter(|e| f(e)).count();
        let started = count(|e| matches!(e, ChatEvent::BlockStart { .. }));
        assert!(started >= 1, "the turn was streaming: {turn:?}");
        // 2.1.332 may end the message without a content_block_stop for the block it cut off.
        assert!(count(|e| matches!(e, ChatEvent::Message { .. })) < started, "the interrupted block has no message: {turn:?}");
    }

    fn queue_of(events: &[ChatEvent], uuid: &str) -> Vec<QueueState> {
        events
            .iter()
            .filter_map(|e| match e {
                ChatEvent::Queue { uuid: u, state } if u == uuid => Some(*state),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn queued_prompts_report_their_lifecycle() {
        let rec = recording("interrupt-queue-model");
        let (_, events) = run(&rec);
        let of = |text: &str| queue_of(&events, &prompt_uuid(&rec, text));
        use QueueState::*;
        assert_eq!(of("Run the bash command `sleep 40` and then say done."), [Queued, Started, Cancelled]);
        assert_eq!(of("Reply with exactly: queued-one"), [Queued, Started, Completed]);
        assert_eq!(of("Reply with exactly: queued-two"), [Queued, Cancelled], "withdrawn by cancel_async_message");

        let rec = recording("interrupt-queued");
        let (_, events) = run(&rec);
        assert_eq!(queue_of(&events, &prompt_uuid(&rec, "Run the bash command `sleep 20` and then say done.")), [Queued, Started, Cancelled]);
        assert_eq!(
            queue_of(&events, &prompt_uuid(&rec, "Reply with exactly: after the interrupt")),
            [Queued, Started, Completed],
            "a prompt queued when the interrupt comes still runs"
        );
        assert_eq!(states(&events), [RunState::Running, RunState::Idle], "no idle between the interrupted turn and the queued one");
    }

    #[test]
    fn local_commands_end_in_a_local_result_with_their_output() {
        let rec = recording("local-commands");
        let (_, events) = run(&rec);
        let rs = results(&events);
        let local: Vec<_> = rs
            .iter()
            .filter_map(|e| match e {
                ChatEvent::Result { ok: true, local: true, text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(local.len(), 9);
        assert!(local[0].as_deref().unwrap().starts_with("## Context Usage"));
        assert_eq!(
            local[1].as_deref(),
            Some("Set effort level to low (this session only): Quick, straightforward implementation with minimal overhead")
        );
        assert_eq!(local[2].as_deref(), Some("Set model to `Sonnet 5.5` for this session only"));
        assert_eq!(local[6].as_deref(), Some("/login isn't available in this environment."));
        assert_eq!(local[7..], [None, None], "/compact and /clear print nothing");
        assert_eq!(rs[0], ChatEvent::Result { ok: true, subtype: "success".into(), text: None, local: false, interrupted: false });
        assert_eq!(messages(&events), recorded_assistants(&rec));
    }

    fn command_outputs(events: &[ChatEvent]) -> Vec<(String, String)> {
        events
            .iter()
            .filter_map(|e| match e {
                ChatEvent::CommandOutput { uuid, text } => Some((uuid.clone(), text.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_local_command_prints_one_output_however_often_claude_replays_it() {
        let (_, events) = run(&recording("local-commands"));
        let outs = command_outputs(&events);
        let prefixes: Vec<&str> = outs.iter().map(|(u, _)| &u[..8]).collect();
        assert_eq!(outs.len(), 8, "every command that printed, /clear's nothing left out: {prefixes:?}");
        assert!(outs[0].1.starts_with("## Context Usage"));
        assert_eq!(outs[2].1, "Set model to `Sonnet 5.5` for this session only");
        assert_eq!(outs.iter().filter(|(u, _)| u.starts_with("9bcf798c")).count(), 1, "/login's, replayed after compact_boundary, once");
        assert_eq!((&outs[7].0[..8], outs[7].1.as_str()), ("cda7b248", "Compacted"), "/compact's, from its replayed user line");

        for name in ["slash-commands", "slash-terminal-only"] {
            let rec = recording(name);
            let (_, events) = run(&rec);
            let synthetic: Vec<(String, String)> = rec
                .stdout()
                .map(parsed)
                .filter(|v| v["message"]["model"] == "<synthetic>" && v.get("local_command_source").is_some())
                .map(|v| (v["uuid"].as_str().unwrap().to_string(), user_text(&v).concat()))
                .collect();
            assert_eq!(command_outputs(&events), synthetic, "{name}");
        }
    }

    #[test]
    fn a_command_outputs_uuid_is_the_file_line_under_its_command() {
        use claude_code_manager_core::session::{display::command_label, local_command};
        for name in ["local-commands", "slash-commands", "slash-terminal-only"] {
            let rec = recording(name);
            let file: Vec<Value> = rec.lines.iter().filter(|(s, _)| s == "file").map(|(_, l)| parsed(l)).collect();
            let line = |uuid: &str| file.iter().find(|v| v["uuid"] == uuid);
            let text = |v: &Value| match v["type"].as_str() {
                Some("system") => v["content"].as_str().unwrap_or_default().to_string(),
                _ => user_text(v).concat(),
            };
            let (_, events) = run(&rec);
            for (uuid, _) in command_outputs(&events) {
                let out = line(&uuid).unwrap_or_else(|| panic!("{name}: no file line {uuid}"));
                let parent = line(out["parentUuid"].as_str().unwrap()).unwrap_or_else(|| panic!("{name}: {uuid} has no parent"));
                let t = text(parent);
                let named = if parent["type"] == "system" { local_command::command(&t) } else { command_label(&t) };
                assert!(named.is_some(), "{name}: {uuid}'s parent is not a command line: {t:?}");
            }
        }
    }

    #[test]
    fn a_synthetic_error_message_is_an_api_error_naming_its_replayed_prompt_before_the_result() {
        let cases = [
            ("errors-server", "server_error", Some(500), None, "Reply with exactly: server"),
            ("errors-overloaded", "server_error", Some(529), None, "Reply with exactly: never"),
            ("errors-rate-limit", "rate_limit", Some(429), Some("five_hour"), "Reply with exactly: limited"),
            ("errors-too-long", "invalid_request", Some(400), None, "Reply with exactly: too long"),
            ("errors-continue", "server_error", Some(500), None, "Reply with exactly: server"),
        ];
        for (name, error, status, limit, prompt) in cases {
            let rec = recording(name);
            let (_, events) = run(&rec);
            let failures: Vec<(usize, &errors::TurnFailure)> =
                events.iter().enumerate().filter_map(|(i, e)| if let ChatEvent::ApiError(f) = e { Some((i, f)) } else { None }).collect();
            let [(at, f)] = failures[..] else { panic!("{name}: one ApiError, got {failures:?}") };
            assert_eq!((f.error.as_deref(), f.status, f.limit.as_deref()), (Some(error), status, limit), "{name}");
            assert_eq!(f.prompts, [prompt], "{name}: the failed prompt, from its replayed line");
            assert!(matches!(events[at + 1..].iter().find(|e| matches!(e, ChatEvent::Result { .. })), Some(ChatEvent::Result { ok: false, .. })), "{name}");
            let synthetic: Vec<String> = rec
                .stdout()
                .map(parsed)
                .filter(|v| v["is_api_error_message"] == true)
                .map(|v| v["uuid"].as_str().unwrap().to_string())
                .collect();
            assert!(messages(&events).iter().all(|(uuid, _)| !synthetic.contains(uuid)), "{name}: no Message for the synthetic line");
        }
    }

    #[test]
    fn a_turns_replayed_prompts_are_forgotten_at_its_result() {
        let mut t = Translator::default();
        t.feed(r#"{"type":"user","isReplay":true,"uuid":"p1","parent_tool_use_id":null,"message":{"role":"user","content":"first"}}"#, 1);
        t.feed(r#"{"type":"result","subtype":"success","is_error":false,"num_turns":1,"result":"ok"}"#, 2);
        let synthetic = r#"{"type":"assistant","is_api_error_message":true,"error":"server_error","api_error_status":500,"user_message_uuids":["p1","p2"],"parent_tool_use_id":null,"uuid":"a1","message":{"id":"m1","model":"<synthetic>","content":[{"type":"text","text":"API Error: 500"}]}}"#;
        t.feed(r#"{"type":"user","isReplay":true,"uuid":"p2","parent_tool_use_id":null,"message":{"role":"user","content":[{"type":"text","text":"second"},{"type":"text","text":"part"}]}}"#, 3);
        let ev = t.feed(synthetic, 4);
        assert!(matches!(&ev[..], [ChatEvent::ApiError(f)] if f.prompts == ["second\npart"]), "{ev:?}");
    }

    #[test]
    fn failures_carry_their_error_and_end_in_error() {
        let mut t = Translator::default();
        t.feed(r#"{"type":"system","subtype":"session_state_changed","state":"running"}"#, 1);
        let ev = t.feed(
            r#"{"type":"result","subtype":"error_max_turns","is_error":true,"num_turns":3,"errors":["Reached max turns"],"terminal_reason":"max_turns"}"#,
            2,
        );
        assert_eq!(
            ev,
            [ChatEvent::Result { ok: false, subtype: "error_max_turns".into(), text: Some("Reached max turns".into()), local: false, interrupted: false }]
        );
        t.feed(r#"{"type":"system","subtype":"session_state_changed","state":"idle"}"#, 3);
        assert_eq!(t.status().unwrap().state, ReportState::Error);
        let ev = t.feed(r#"{"type":"result","subtype":"success","is_error":true,"num_turns":1,"result":"API Error: 529"}"#, 4);
        assert!(matches!(&ev[0], ChatEvent::Result { ok: false, text: Some(t), .. } if t == "API Error: 529"));
        t.feed(r#"{"type":"system","subtype":"session_state_changed","state":"running"}"#, 5);
        t.feed(r#"{"type":"system","subtype":"session_state_changed","state":"idle"}"#, 6);
        assert_eq!(t.status().unwrap().state, ReportState::Done, "a turn with no failed result is done");
    }

    #[test]
    fn permissions_block_until_answered_or_withdrawn() {
        let mut t = Translator::default();
        t.feed(r#"{"type":"system","subtype":"session_state_changed","state":"requires_action"}"#, 10);
        let ev = t.feed(
            r#"{"type":"control_request","request_id":"p1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"rm -rf x"},"tool_use_id":"tu1","decision_reason":"Dangerous rm"}}"#,
            11,
        );
        assert_eq!(
            ev,
            [ChatEvent::Permission {
                request_id: "p1".into(),
                tool_use_id: "tu1".into(),
                tool_name: "Bash".into(),
                input: json!({"command": "rm -rf x"}),
                reason: Some("Dangerous rm".into()),
                display_name: None,
                title: None,
                description: None,
                default_to_no: false,
                requires_user_interaction: false,
                agent_id: None,
            }]
        );
        let s = t.status().unwrap();
        assert_eq!((s.state, s.kind.as_deref(), s.msg.as_deref(), s.since), (ReportState::Blocked, Some("permission"), Some("Bash"), 10));
        assert_eq!(t.pending_input("p1"), Some(&json!({"command": "rm -rf x"})));
        t.answered("p1");
        assert_eq!(t.pending_input("p1"), None);
        assert_eq!(t.status().unwrap().kind, None);

        t.feed(r#"{"type":"control_request","request_id":"p2","request":{"subtype":"can_use_tool","tool_name":"Write","input":{},"tool_use_id":"tu2"}}"#, 12);
        let ev = t.feed(r#"{"type":"control_cancel_request","request_id":"p2"}"#, 13);
        assert_eq!(ev, [ChatEvent::RequestCancelled { request_id: "p2".into() }]);
        assert_eq!(t.pending_input("p2"), None);
        assert!(t.feed(r#"{"type":"control_cancel_request","request_id":"never"}"#, 14).is_empty());

        t.feed(r#"{"type":"control_request","request_id":"p3","request":{"subtype":"can_use_tool","tool_name":"Write","input":{},"tool_use_id":"tu3"}}"#, 15);
        t.feed(r#"{"type":"result","subtype":"error_during_execution","is_error":true,"num_turns":1,"errors":[],"terminal_reason":"aborted_tools"}"#, 16);
        assert_eq!(t.pending_input("p3"), None, "the turn's end drops its requests");
    }

    #[test]
    fn control_requests_ccm_does_not_surface_are_answered() {
        let mut t = Translator::default();
        t.feed(r#"{"type":"system","subtype":"session_state_changed","state":"requires_action"}"#, 1);
        let elicit = r#"{"type":"control_request","request_id":"e1","request":{"subtype":"elicitation","mcp_server_name":"srv","message":"Sign in?","mode":"url","url":"https://x"}}"#;
        assert!(t.feed(elicit, 2).is_empty());
        let unknown = r#"{"type":"control_request","request_id":"h1","request":{"subtype":"hook_callback","callback_id":"c"}}"#;
        assert!(t.feed(unknown, 3).is_empty());
        let replies: Vec<Value> = t.take_replies().iter().map(|l| parsed(l)).collect();
        assert_eq!(
            replies,
            [
                json!({"type":"control_response","response":{"subtype":"success","request_id":"e1","response":{"action":"decline"}}}),
                json!({"type":"control_response","response":{"subtype":"error","request_id":"h1",
                    "error":"unsupported control request: hook_callback"}}),
            ]
        );
        assert!(t.take_replies().is_empty(), "drained");
        let s = t.status().unwrap();
        assert_eq!((s.state, s.kind), (ReportState::Blocked, None));
        assert_eq!(t.pending_input("e1"), None);

        let ask = r#"{"type":"control_request","request_id":"p1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{},"tool_use_id":"tu"}}"#;
        assert_eq!(t.feed(ask, 4).len(), 1);
        assert!(t.take_replies().is_empty(), "can_use_tool is the user's to answer");
    }

    #[test]
    fn a_request_nobody_has_named_is_still_answered() {
        let mut t = Translator::default();
        let line = r#"{"type":"control_request","request_id":"n1","request":{"subtype":"brand_new_request"}}"#;
        assert!(t.feed(line, 1).is_empty());
        assert!(t.feed(r#"{"type":"control_request","request_id":"n2","request":{}}"#, 2).is_empty());
        assert!(t.feed(r#"{"type":"control_request","request":{"subtype":"brand_new_request"}}"#, 3).is_empty());
        let replies: Vec<Value> = t.take_replies().iter().map(|l| parsed(l)).collect();
        assert_eq!(
            replies,
            [
                json!({"type":"control_response","response":{"subtype":"error","request_id":"n1",
                    "error":"unsupported control request: brand_new_request"}}),
                json!({"type":"control_response","response":{"subtype":"error","request_id":"n2",
                    "error":"unsupported control request: (no subtype)"}}),
            ],
            "a request without a request_id cannot be answered"
        );
    }

    /// Types `claude` prints that `sdk.d.ts` does not declare.
    const UNDECLARED: &[&str] = &["command_lifecycle"];

    const SDK_WIRE: &str = include_str!("testdata/sdk-wire.txt");

    /// `sdk-wire.txt`'s entries: `type`, `system/<subtype>`, `result/<subtype>`, `control_request/<subtype> <sender>`.
    fn sdk_wire() -> Vec<&'static str> {
        SDK_WIRE.lines().filter(|l| !l.is_empty() && !l.starts_with('#')).collect()
    }

    /// A stdout line as an `sdk-wire.txt` entry; a request on stdout is the CLI's.
    fn wire_key(line: &str) -> Option<String> {
        let v: Value = serde_json::from_str(line).ok()?;
        let kind = v["type"].as_str()?;
        Some(match kind {
            "system" | "result" => format!("{kind}/{}", v["subtype"].as_str().unwrap_or_default()),
            "control_request" => format!("control_request/{} cli", v["request"]["subtype"].as_str().unwrap_or_default()),
            _ => kind.to_string(),
        })
    }

    /// The class `feed` gives a wire entry.
    fn class_of(entry: &str) -> Class {
        let name = entry.split(' ').next().unwrap();
        match name.split_once('/') {
            Some((kind, sub)) => classify(kind, Some(sub)),
            None => classify(name, None),
        }
    }

    /// The stand-in's prompts: one per first word its scenarios are picked by.
    const STAND_IN_PROMPTS: &[&str] = &[
        "hello", "code", "md", "tool bash", "tool edit", "tool write", "tool read", "tools 3", "agent", "bg", "ask",
        "ask one", "ask long", "ask parts", "ask multi", "perm bash", "perm edit", "two", "retry", "compact", "usage",
        "hold", "fail", "crash", "/context",
    ];

    /// What `scripts/fake-claude` prints for each prompt, one process per prompt on a scratch config dir; stdin ends
    /// after the prompt (and an interrupt), so a scenario waiting on an answer prints up to its question and exits.
    fn stand_in_stdout() -> Vec<String> {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let fake = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/fake-claude");
        let dir = std::env::temp_dir().join(format!("cm-protocol-fake-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (config, work) = (dir.join("config"), dir.join("work"));
        std::fs::create_dir_all(&work).unwrap();
        let mut out = Vec::new();
        for (i, prompt) in STAND_IN_PROMPTS.iter().enumerate() {
            let sid = format!("00000000-0000-4000-8000-{i:012}");
            let mut child = Command::new(&fake)
                .args(claude_args(&sid, true))
                .current_dir(&work)
                .env_clear()
                .env("PATH", std::env::var("PATH").unwrap_or_default())
                .env("HOME", &dir)
                .env("CLAUDE_CONFIG_DIR", &config)
                .envs(ENV.iter().copied())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .expect("scripts/fake-claude runs");
            let mut stdin = child.stdin.take().unwrap();
            let lines = [initialize_line("i", &InitOptions::host()), user_line(&format!("{sid}-p"), &sid, prompt), interrupt_line_with("x", &InterruptOptions::default())];
            for l in lines {
                let _ = writeln!(stdin, "{l}");
            }
            drop(stdin);
            let done = child.wait_with_output().unwrap();
            let text = String::from_utf8_lossy(&done.stdout).into_owned();
            assert!(text.lines().count() > 1, "the stand-in answered {prompt:?}");
            out.extend(text.lines().map(str::to_string));
        }
        let _ = std::fs::remove_dir_all(&dir);
        out
    }

    #[test]
    fn every_sdk_message_is_handled_or_ignored_by_name() {
        let wire = sdk_wire();
        assert!(wire.len() > 40, "sdk-wire.txt lists the SDK's types");
        let unknown: Vec<_> = wire
            .iter()
            .filter(|e| !e.ends_with(" host"))
            .filter(|e| class_of(e) == Class::Unknown)
            .collect();
        assert!(unknown.is_empty(), "classify neither handles nor names as ignored: {unknown:?}");
        for t in UNDECLARED {
            assert_ne!(classify(t, None), Class::Unknown, "{t} is on UNDECLARED, so the translator must name it");
        }
        assert_eq!(classify("brand_new_type", None), Class::Unknown);
        assert_eq!(classify("system", Some("brand_new_subtype")), Class::Unknown);
        assert_eq!(classify("control_request", Some("brand_new_request")), Class::Unknown);
        assert_eq!(classify("system", None), Class::Unknown);
    }

    #[test]
    fn every_type_recorded_or_from_the_stand_in_is_on_the_wire_list() {
        let mut known: BTreeSet<String> = sdk_wire().iter().map(|e| e.to_string()).collect();
        known.extend(UNDECLARED.iter().map(|t| t.to_string()));
        let mut seen: BTreeMap<String, String> = BTreeMap::new();
        for rec in all_recordings() {
            for (stream, line) in rec.lines.iter().filter(|(s, _)| s == "stdout") {
                let key = wire_key(line).unwrap_or_else(|| panic!("{}: an unreadable {stream} line: {line}", rec.name));
                seen.entry(key).or_insert_with(|| rec.name.clone());
            }
        }
        assert!(seen.contains_key("command_lifecycle"), "the recordings were read");
        for line in stand_in_stdout() {
            let key = wire_key(&line).unwrap_or_else(|| panic!("the stand-in printed an unreadable line: {line}"));
            seen.entry(key).or_insert_with(|| "scripts/fake-claude".into());
        }
        let strangers: Vec<_> = seen.iter().filter(|(k, _)| !known.contains(*k)).collect();
        assert!(strangers.is_empty(), "neither in sdk-wire.txt nor in UNDECLARED (type, where): {strangers:?}");
    }

    /// The `claude` version `sdk-wire.txt`'s header names.
    fn wire_claude_version() -> &'static str {
        let header = SDK_WIRE.lines().next().unwrap();
        header.rsplit_once("claude ").map(|(_, v)| v.trim()).unwrap_or_else(|| panic!("sdk-wire.txt header: {header}"))
    }

    #[test]
    fn the_recordings_and_the_wire_list_agree_on_claudes_version() {
        let want = wire_claude_version();
        let off: Vec<_> = all_recordings()
            .into_iter()
            .filter(|r| r.claude.as_deref() != Some(want))
            .map(|r| format!("{}: {:?}", r.name, r.claude))
            .collect();
        assert!(off.is_empty(), "sdk-wire.txt is for claude {want}; these are not: {off:?}");
    }

    #[test]
    #[ignore = "the stand-in says 2.1.330 until its owner moves VERSION to the recordings' version"]
    fn the_stand_in_speaks_the_recorded_version() {
        let fake = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/fake-claude")).unwrap();
        let stand_in = fake.lines().find_map(|l| l.strip_prefix("VERSION = \"")).map(|v| v.trim_end_matches('"'));
        assert_eq!(stand_in, Some(wire_claude_version()));
    }

    #[test]
    fn the_recorder_runs_the_chat_hosts_command_line_and_reads_every_scenario() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
        let record = std::fs::read_to_string(format!("{root}/scripts/record")).unwrap();
        let constant = |name: &str| -> Value {
            let line = record.lines().find_map(|l| l.strip_prefix(name)).unwrap_or_else(|| panic!("scripts/record: {name}"));
            serde_json::from_str(line).unwrap()
        };
        assert_eq!(constant("HOST_ARGS = "), json!(claude_args("{sid}", true)));
        let env: Map<String, Value> = ENV.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
        assert_eq!(constant("HOST_ENV = "), Value::Object(env));

        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/chat/testdata/scenarios");
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let s: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let steps = s["steps"].as_array().unwrap_or_else(|| panic!("{path:?} has steps"));
            for step in steps {
                let send = step.get("send").and_then(Value::as_str);
                assert!(
                    matches!(send, None | Some("prompt" | "request" | "answer" | "allow" | "deny" | "respond" | "accept_all" | "interrupt" | "line")),
                    "{path:?}: {step}"
                );
                assert!(step.get("wait").is_none_or(Value::is_object), "{path:?}: {step}");
            }
        }
    }

    #[test]
    fn the_loader_reads_the_recording_format() {
        let rec = load_recording(
            "x",
            concat!(
                r#"{"t":0,"meta":{"claude":"9.9.9","scenario":"x","args":[],"env":{}}}"#,
                "\n",
                r#"{"t":3,"stdin":"{\"type\":\"user\"}"}"#,
                "\n",
                r#"{"t":5,"stdout":"{\"type\": \"result\"}"}"#,
                "\n",
                r#"{"t":6,"file":"{\"uuid\":\"u\"}","path":"s.jsonl"}"#,
                "\n",
                r#"{"t":7,"stderr":"warning"}"#,
            ),
        );
        assert_eq!(rec.claude.as_deref(), Some("9.9.9"));
        let lines: Vec<(&str, &str)> = rec.lines.iter().map(|(s, l)| (s.as_str(), l.as_str())).collect();
        assert_eq!(
            lines,
            [("stdin", r#"{"type":"user"}"#), ("stdout", r#"{"type": "result"}"#), ("file", r#"{"uuid":"u"}"#), ("stderr", "warning")]
        );
        let meta = r#"{"t":0,"meta":{}}"#;
        for bad in [
            r#"{"type":"result"}"#.to_string(),
            format!("{meta}\n{}", r#"{"stdout":{"type":"user"}}"#),
            format!("{meta}\n{}", r#"{"stdout":"{}"}"#),
            format!("{meta}\n{}", r#"{"t":1,"file":"{}"}"#),
            format!("{meta}\n{}", r#"{"t":1,"stdout":"{}","path":"s.jsonl"}"#),
        ] {
            assert!(std::panic::catch_unwind(|| load_recording("bad", &bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_host_declares_only_per_task_stop() {
        let bare = parsed(&initialize_line("r", &InitOptions::default()));
        assert_eq!(bare["request"], json!({"subtype": "initialize"}), "no supportedDialogKinds, hooks or sdkMcpServers");
        let host = parsed(&initialize_line("r", &InitOptions::host()));
        assert_eq!(host["request"], json!({"subtype": "initialize", "perTaskStopAffordance": true}));
        let all = InitOptions {
            prompt_suggestions: true,
            agent_progress_summaries: true,
            forward_subagent_text: true,
            per_task_stop_affordance: true,
            supported_dialog_kinds: vec!["plan".into()],
            title: Some("t".into()),
        };
        let keys: BTreeSet<String> = parsed(&initialize_line("r", &all))["request"].as_object().unwrap().keys().cloned().collect();
        let want = ["subtype", "promptSuggestions", "agentProgressSummaries", "forwardSubagentText", "perTaskStopAffordance", "supportedDialogKinds", "title"];
        assert_eq!(keys, want.iter().map(|k| k.to_string()).collect());
    }

    #[test]
    fn subagent_lines_and_unknown_blocks_are_dropped() {
        let mut t = Translator::default();
        let sub = r#"{"type":"stream_event","parent_tool_use_id":"toolu_x","event":{"type":"message_start","message":{"id":"m_sub"}}}"#;
        assert!(t.feed(sub, 1).is_empty());
        let sub = r#"{"type":"assistant","parent_tool_use_id":"toolu_x","uuid":"u","message":{"id":"m_sub","content":[{"type":"text","text":"x"}]}}"#;
        assert!(t.feed(sub, 1).is_empty());
        let main = |e: &str| format!(r#"{{"type":"stream_event","parent_tool_use_id":null,"event":{e}}}"#);
        assert_eq!(t.feed(&main(r#"{"type":"message_start","message":{"id":"m1"}}"#), 2).len(), 1);
        let skipped = [
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"server_tool_use","id":"s","name":"web_search"}}"#,
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{}"}}"#,
            r#"{"type":"content_block_stop","index":0}"#,
            r#"{"type":"content_block_delta","index":7,"delta":{"type":"text_delta","text":"orphan"}}"#,
        ];
        for e in skipped {
            assert!(t.feed(&main(e), 3).is_empty(), "{e}");
        }
        let skipped_msg = r#"{"type":"assistant","parent_tool_use_id":null,"uuid":"u0","message":{"id":"m1","content":[{"type":"server_tool_use"}]}}"#;
        assert!(t.feed(skipped_msg, 4).is_empty());
    }

    #[test]
    fn feed_never_panics_on_junk_or_truncation() {
        let mut t = Translator::default();
        let junk = [
            "", "   ", "not json", "{", "[]", "null", "42", "\"str\"", "{}", r#"{"type":5}"#,
            r#"{"type":"stream_event"}"#, r#"{"type":"stream_event","event":7}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":-1,"content_block":{}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":99999999999,"content_block":{"type":"text"}}}"#,
            r#"{"type":"assistant","message":{"content":"x"}}"#, r#"{"type":"assistant","uuid":"u","message":{"id":"m","content":[]}}"#,
            r#"{"type":"control_request","request_id":"r","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":"no"}}}"#,
            r#"{"type":"control_request","request":null}"#, r#"{"type":"control_response","response":[1]}"#,
            r#"{"type":"result","num_turns":"x","errors":[1,null]}"#, r#"{"type":"command_lifecycle","state":"exploded"}"#,
            r#"{"type":"system","subtype":"session_state_changed","state":"dreaming"}"#,
            r#"{"type":"brand_new_type","subtype":"whatever"}"#, "\u{0}\u{ffff}",
        ];
        for line in junk {
            let _ = t.feed(line, 1);
            let _ = t.take_replies();
        }
        for rec in all_recordings() {
            for line in rec.stdout().step_by(7) {
                // About 200 cuts a line: the recordings' longest lines run to tens of kilobytes.
                let stride = (line.len() / 200).max(1);
                for cut in (0..line.len()).step_by(stride).filter(|&i| line.is_char_boundary(i)) {
                    assert!(t.feed(&line[..cut], 2).is_empty(), "{}", &line[..cut]);
                }
            }
        }
    }
}
