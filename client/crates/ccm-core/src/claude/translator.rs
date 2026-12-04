//! The sans-IO half of `ClaudeDriver`: `DriverInput`s become stdin lines, each stdout line becomes `ChatEvent`s and
//! the replies Claude waits on. No clock and no process: the caller passes the time and writes the lines.

use std::collections::HashMap;

use ccm_domain::SessionId;
use ccm_domain::backend::chat::{ChatEvent, ChatInfo, HostPhase, PromptId, PromptStage, RunState};
use serde_json::Value;

use super::activity::Tracker;
use super::info;
use super::outcome::{Outcome, text_blocks};
use super::requests::Requests;
use super::stream::Stream;
use super::wire;
use crate::driver::{DriverError, DriverInput};
use crate::util::str_at;

/// What one stdout line stood for.
#[derive(Debug, Default, PartialEq)]
pub struct Fed {
    /// In wire order, the line's `Activity` (when the row changed) last.
    pub events: Vec<ChatEvent>,
    /// Lines to write at once: the replies to Claude's requests (it waits on every one), and the settings re-read that
    /// follows a model switch's answer.
    pub replies: Vec<String>,
}

/// A control request ccm wrote, by its `request_id`, so its answer is read by id and never by order.
enum Own {
    Initialize,
    GetSettings,
    /// `reread`: its answer is followed by a `get_settings` (ccm's own switch, not a recorded one).
    SetModel {
        reread: bool,
    },
    SetEffort,
    SetMode(String),
    Withdraw,
    /// An interrupt, or a subtype written around the translator: its answer changes nothing here.
    Quiet,
}

/// One host's protocol state: the requests in flight both ways, the streamed message, the turn's outcome and the
/// activity row.
pub struct Translator {
    session: String,
    requests_sent: u64,
    started: bool,
    /// The permission mode the init burst asks for.
    start_mode: Option<String>,
    own: HashMap<String, Own>,
    live: bool,
    run: RunState,
    info: Option<ChatInfo>,
    /// Prompts sent before Claude answered `initialize`, as their lines: written once it has, so a Stop before then
    /// cancels them unread (as agy's held prompts are).
    held: Vec<(PromptId, String)>,
    /// Held prompts a Stop cancelled, reported with the `initialize` answer (no event leaves before a line is read).
    cancelled: Vec<PromptId>,
    applied: (Option<String>, Option<String>),
    mode: Option<String>,
    stream: Stream,
    requests: Requests,
    outcome: Outcome,
    activity: Tracker,
}

impl Translator {
    /// A translator for `session`'s host; `mode` is a permission mode to set before the first prompt.
    pub fn new(session: &SessionId, mode: Option<String>) -> Translator {
        Translator {
            session: session.as_str().to_string(),
            requests_sent: 0,
            started: false,
            start_mode: mode,
            own: HashMap::new(),
            live: false,
            run: RunState::Idle,
            info: None,
            held: Vec::new(),
            cancelled: Vec::new(),
            applied: (None, None),
            mode: None,
            stream: Stream::default(),
            requests: Requests::default(),
            outcome: Outcome::default(),
            activity: Tracker::default(),
        }
    }

    /// The init burst, written before anything else: `initialize` (its answer is the `Info`), the start mode, then
    /// `get_settings` (the `Settings`). Empty once written.
    pub fn start(&mut self) -> Vec<String> {
        if std::mem::replace(&mut self.started, true) {
            return Vec::new();
        }
        let mut lines = vec![wire::initialize(&self.ask(Own::Initialize))];
        if let Some(mode) = self.start_mode.take() {
            lines.push(wire::set_mode(&self.ask(Own::SetMode(mode.clone())), &mode));
        }
        lines.push(wire::get_settings(&self.ask(Own::GetSettings)));
        lines
    }

    /// The lines `input` writes, after the init burst when it has not gone out yet. A prompt waits for `initialize`'s
    /// answer; a Stop before it cancels the waiting prompts instead of interrupting.
    pub fn input(&mut self, input: DriverInput) -> Result<Vec<String>, DriverError> {
        let lines = match input {
            DriverInput::Prompt { prompt, text, images, behind } => {
                let line = wire::user(&prompt, &self.session, &text, &images, behind);
                if !self.live {
                    self.held.push((prompt, line));
                    return Ok(self.start());
                }
                vec![line]
            }
            DriverInput::Interrupt { .. } if !self.live && !self.held.is_empty() => {
                self.cancelled.extend(self.held.drain(..).map(|(prompt, _)| prompt));
                Vec::new()
            }
            DriverInput::Interrupt { for_prompts } => vec![wire::interrupt(&self.ask(Own::Quiet), &for_prompts)],
            DriverInput::SendNow => vec![wire::send_now(&self.ask(Own::Quiet))],
            DriverInput::Withdraw { prompt } => vec![wire::cancel_async_message(&self.ask(Own::Withdraw), &prompt)],
            DriverInput::Answer { card, answer } => vec![self.requests.answer(&card, &answer)?],
            // Settings read before Claude answers `set_model` can name the old model, so the re-read waits for it.
            DriverInput::SetModel { model } => vec![wire::set_model(&self.ask(Own::SetModel { reread: true }), model.as_deref())],
            DriverInput::SetEffort { effort } => {
                if let Some(e) = effort.as_deref().filter(|e| !wire::safe_effort(e)) {
                    return Err(DriverError::Unsupported(format!("effort {e:?} (Claude takes {})", wire::EFFORTS.join(", "))));
                }
                vec![wire::set_effort(&self.ask(Own::SetEffort), effort.as_deref()), wire::get_settings(&self.ask(Own::GetSettings))]
            }
            DriverInput::SetMode { mode } => vec![wire::set_mode(&self.ask(Own::SetMode(mode.clone())), &mode)],
        };
        let mut out = self.start();
        out.extend(lines);
        Ok(out)
    }

    /// Notes a line that reached stdin without being built here (a recorded session's), so the answers to its control
    /// requests and the echo of its answers are read as if it had been.
    pub fn sent(&mut self, line: &str) {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return };
        match str_at(&v, "type") {
            Some("control_request") => {
                let Some(id) = str_at(&v, "request_id") else { return };
                let own = match v.get("request").and_then(|r| str_at(r, "subtype")) {
                    Some("initialize") => {
                        self.started = true;
                        Own::Initialize
                    }
                    Some("get_settings") => Own::GetSettings,
                    Some("set_model") => Own::SetModel { reread: false },
                    Some("apply_flag_settings") => Own::SetEffort,
                    Some("set_permission_mode") => {
                        Own::SetMode(v.get("request").and_then(|r| str_at(r, "mode")).unwrap_or_default().to_string())
                    }
                    Some("cancel_async_message") => Own::Withdraw,
                    _ => Own::Quiet,
                };
                self.own.insert(id.to_string(), own);
            }
            Some("control_response") => {
                if let Some(id) = v.get("response").and_then(|r| str_at(r, "request_id")) {
                    self.requests.answered_elsewhere(id);
                }
            }
            _ => {}
        }
    }

    /// Claude answered `initialize`: the host is live.
    pub fn live(&self) -> bool {
        self.live
    }

    /// The run state Claude last reported (`session_state_changed`, or `initialize`'s `session_state`).
    pub fn run(&self) -> RunState {
        self.run
    }

    /// The CLI is gone: settles every block whose line Claude already wrote, so nothing it wrote leaves with the exit.
    pub fn finish(&mut self) -> Vec<ChatEvent> {
        let mut out = Vec::new();
        self.stream.flush(&mut out);
        out
    }

    /// The events one stdout line stands for; an unknown or malformed line is none.
    pub fn feed(&mut self, line: &str, now_ms: i64) -> Fed {
        let mut fed = Fed::default();
        let before = self.activity.shown().clone();
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { return fed };
        let out = &mut fed.events;
        let main = v.get("parent_tool_use_id").is_none_or(Value::is_null);
        match str_at(&v, "type").unwrap_or_default() {
            "stream_event" if main => {
                if let Some(event) = v.get("event") {
                    self.stream.event(event, &v, out);
                }
            }
            "assistant" if main => self.assistant(&v, out),
            "user" if main => self.outcome.user(&v, out),
            "result" => {
                self.stream.end_turn(out);
                self.outcome.result(&v, out);
            }
            "command_lifecycle" => {
                let stage = match str_at(&v, "state") {
                    Some("queued") => PromptStage::Queued,
                    Some("started") => PromptStage::Started,
                    Some("completed") => PromptStage::Completed,
                    Some("cancelled") => PromptStage::Cancelled,
                    _ => return fed,
                };
                if let Some(uuid) = str_at(&v, "command_uuid") {
                    out.push(ChatEvent::Prompt { prompt: PromptId(uuid.to_string()), stage });
                }
            }
            "control_request" => self.control_request(&v, out, &mut fed.replies),
            "control_cancel_request" => {
                if let Some(id) = str_at(&v, "request_id") {
                    self.requests.withdrawn(id, out);
                }
            }
            "control_response" => self.control_response(&v, out, &mut fed.replies),
            "system" => self.system(&v, out, now_ms),
            _ => {}
        }
        self.activity.events(&fed.events, now_ms);
        if *self.activity.shown() != before {
            fed.events.push(ChatEvent::Activity { activity: self.activity.shown().clone() });
        }
        fed
    }

    /// Registers a control request of ccm's under the next `ccm-N` id.
    fn ask(&mut self, own: Own) -> String {
        self.requests_sent += 1;
        let id = format!("ccm-{}", self.requests_sent);
        self.own.insert(id.clone(), own);
        id
    }

    fn assistant(&mut self, v: &Value, out: &mut Vec<ChatEvent>) {
        // Claude's synthetic error message has no stream: it is the turn's failure, not a block of the reply.
        if self.outcome.api_error(v, out) {
            return;
        }
        let (Some(uuid), Some(message)) = (str_at(v, "uuid"), v.get("message")) else { return };
        if str_at(message, "model") == Some("<synthetic>") && v.get("local_command_source").is_some() {
            return self.outcome.command_output(uuid, text_blocks(message), out);
        }
        let Some(message_id) = str_at(message, "id") else { return };
        let block = message.get("content").and_then(|c| c.get(0)).and_then(|b| str_at(b, "type"));
        if matches!(block, Some("text" | "thinking" | "tool_use")) {
            self.stream.assistant(uuid, message_id, out);
        }
    }

    fn control_request(&mut self, v: &Value, out: &mut Vec<ChatEvent>, replies: &mut Vec<String>) {
        let Some(id) = str_at(v, "request_id") else { return };
        match v.get("request").and_then(|r| str_at(r, "subtype")) {
            Some("can_use_tool") => self.requests.ask(v, out, replies),
            Some("elicitation") => replies.push(wire::decline(id)),
            // Claude waits on every request it sends, so one ccm cannot serve is refused rather than left.
            other => replies.push(wire::error(id, &format!("unsupported control request: {}", other.unwrap_or("(none)")))),
        }
    }

    fn control_response(&mut self, v: &Value, out: &mut Vec<ChatEvent>, replies: &mut Vec<String>) {
        let Some(response) = v.get("response") else { return };
        let Some(id) = str_at(response, "request_id") else { return };
        if self.requests.echo(id, response, out) {
            return;
        }
        // A request of nobody's (one withdrawn, an id answered twice) is dropped.
        let Some(own) = self.own.remove(id) else { return };
        let body = response.get("response").unwrap_or(&Value::Null);
        let refusal = (str_at(response, "subtype") == Some("error"))
            .then(|| str_at(response, "error").unwrap_or("Claude refused the request").to_string());
        let refused = |what: &str, reason: String| ChatEvent::Refused { what: what.to_string(), reason };
        match (own, refusal) {
            (Own::Initialize, refusal) => {
                self.live = true;
                out.push(ChatEvent::Phase { phase: HostPhase::Live });
                replies.extend(self.held.drain(..).map(|(_, line)| line));
                out.extend(self.cancelled.drain(..).map(|prompt| ChatEvent::Prompt { prompt, stage: PromptStage::Cancelled }));
                if let Some(reason) = refusal {
                    return out.push(refused("initialize", reason));
                }
                self.mode = str_at(body, "current_permission_mode").map(str::to_string);
                if let Some(info) = info::from_initialize(body) {
                    self.info = Some(info.clone());
                    out.push(ChatEvent::Info { info });
                }
                if let Some(run) = body.get("session_state").and_then(run_state) {
                    self.run = run;
                    out.push(ChatEvent::Run { run });
                }
            }
            // While a model switch is unanswered the read may predate it; the re-read after its answer is the one shown.
            (Own::GetSettings, None) if self.own.values().any(|o| matches!(o, Own::SetModel { reread: true })) => {}
            (Own::GetSettings, None) => {
                if let Some(applied) = info::applied(body) {
                    self.applied = applied;
                    out.push(self.settings());
                }
            }
            (Own::SetMode(mode), None) => {
                self.mode = Some(mode);
                out.push(self.settings());
            }
            (Own::Withdraw, None) if body.get("cancelled").and_then(Value::as_bool) == Some(false) => {
                out.push(refused("withdraw", "Claude had already taken the prompt".to_string()));
            }
            // Refused or not, the settings skipped while it was unanswered are read again.
            (Own::SetModel { reread }, refusal) => {
                if let Some(reason) = refusal {
                    out.push(refused("set model", reason));
                }
                if reread {
                    replies.push(wire::get_settings(&self.ask(Own::GetSettings)));
                }
            }
            (Own::SetEffort, Some(reason)) => out.push(refused("set effort", reason)),
            (Own::SetMode(_), Some(reason)) => out.push(refused("set mode", reason)),
            (Own::Withdraw, Some(reason)) => out.push(refused("withdraw", reason)),
            _ => {}
        }
    }

    fn settings(&self) -> ChatEvent {
        let (model, effort) = self.applied.clone();
        ChatEvent::Settings { model, effort, mode: self.mode.clone() }
    }

    fn system(&mut self, v: &Value, out: &mut Vec<ChatEvent>, now_ms: i64) {
        let Some(subtype) = str_at(v, "subtype") else { return };
        match subtype {
            "session_state_changed" => {
                if let Some(run) = v.get("state").and_then(run_state) {
                    self.run = run;
                    out.push(ChatEvent::Run { run });
                }
            }
            "commands_changed" if v.get("commands").is_some_and(Value::is_array) => {
                let info = self.info.get_or_insert_with(ChatInfo::default);
                info.commands = info::commands(v.get("commands"));
                out.push(ChatEvent::Info { info: info.clone() });
            }
            _ => self.activity.system(v, subtype, now_ms),
        }
    }
}

fn run_state(v: &Value) -> Option<RunState> {
    match v.as_str()? {
        "idle" => Some(RunState::Idle),
        "running" => Some(RunState::Running),
        "requires_action" => Some(RunState::RequiresAction),
        _ => None,
    }
}
