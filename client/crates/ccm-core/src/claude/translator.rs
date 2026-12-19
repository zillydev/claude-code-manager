//! The sans-IO half of `ClaudeDriver`: `DriverInput`s become stdin lines, each stdout line becomes `ChatEvent`s and
//! the replies Claude waits on. No clock and no process: the caller passes the time and writes the lines.

mod answers;

use std::collections::{HashMap, HashSet};

use ccm_domain::SessionId;
use ccm_domain::backend::chat::{Applied, ChatEvent, ChatInfo, PromptId, PromptStage, RunState};
use serde_json::Value;

use super::activity::Tracker;
use super::info;
use super::outcome::{Outcome, text_blocks};
use super::requests::{self, Requests};
use super::stream::Stream;
use super::tasks::Tasks;
use super::title::Title;
use super::wire;
use crate::driver::{DriverError, DriverInput, Placement};
use crate::util::str_at;
use answers::Own;

/// The permission mode in which Claude asks only the prompts it protects (a removal it cannot rule out as dangerous).
const BYPASS: &str = "bypassPermissions";

/// What one stdout line stood for.
#[derive(Debug, Default, PartialEq)]
pub struct Fed {
    /// In wire order, the line's `Activity` (when the row changed) last.
    pub events: Vec<ChatEvent>,
    /// Lines to write at once: the replies to Claude's requests (it waits on every one), the settings re-read that
    /// follows a model switch's answer or a local command's output, and the ask for a title once a prompt starts or a
    /// turn ends.
    pub replies: Vec<String>,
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
    /// The init burst's `get_settings` is unanswered: prompts wait for it, so a display it asks for goes first.
    settings_pending: bool,
    run: RunState,
    info: Option<ChatInfo>,
    /// Prompts sent before Claude answered `initialize` and the first `get_settings`, as their lines: written once it
    /// has, so a Stop before then cancels them unread (as agy's held prompts are).
    held: Vec<(PromptId, String)>,
    /// Held prompts a Stop cancelled, reported once a line is read (no event leaves before one is).
    cancelled: Vec<PromptId>,
    /// The steers written and not yet answered: Claude says `queued` of them as of any prompt, which a window reads as
    /// `Steering`.
    steers: HashSet<String>,
    /// Of `steers`, those Claude took into the turn: a stop before the model read one puts it back on Claude's queue.
    taken_steers: HashSet<String>,
    /// An interrupt with `cancel_queued` is unanswered: a taken steer's `cancelled` waits for its answer, which says
    /// whether the stop put the steer back (it never ran) or the turn had it (it ran).
    cancel_unanswered: bool,
    deferred: Vec<String>,
    applied: Applied,
    mode: Option<String>,
    stream: Stream,
    requests: Requests,
    outcome: Outcome,
    activity: Tracker,
    tasks: Tasks,
    title: Title,
    /// The run was started with `--model`, so what its settings apply is the pick, never the CLI's default.
    model_flag: bool,
    /// Settings → Sessions → skip even protected prompts: in bypass mode a tool permission is allowed with no card.
    skips_protected: bool,
    /// Claude's `requires_action`, held while ccm may grant the ask it announces: shown just before a card, dropped by
    /// a grant, a later run state, a withdrawal or the turn's end.
    waiting: bool,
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
            settings_pending: false,
            run: RunState::Idle,
            info: None,
            held: Vec::new(),
            cancelled: Vec::new(),
            steers: HashSet::new(),
            taken_steers: HashSet::new(),
            cancel_unanswered: false,
            deferred: Vec::new(),
            applied: Applied::default(),
            mode: None,
            stream: Stream::default(),
            requests: Requests::default(),
            outcome: Outcome::default(),
            activity: Tracker::default(),
            tasks: Tasks::default(),
            title: Title::default(),
            model_flag: false,
            skips_protected: false,
            waiting: false,
        }
    }

    /// The run was started with `--model`.
    pub fn with_model_flag(mut self) -> Translator {
        self.model_flag = true;
        self
    }

    /// Allows the tool permissions Claude asks in bypass permissions mode for the user, so no protected prompt blocks
    /// a run; questions and plans still ask.
    pub fn skips_protected_prompts(mut self) -> Translator {
        self.skips_protected = true;
        self
    }

    /// Asks Claude to title the untitled session once it starts a typed prompt (or a model turn ends), with `first_prompt`
    /// when its file has one.
    pub fn titles_session(mut self, first_prompt: Option<String>) -> Translator {
        self.title = Title::wanted(first_prompt);
        self
    }

    /// The init burst, written before anything else: `initialize` (its answer is the `Info`), the start mode, then
    /// `get_settings` (the `Settings`, and the thinking display they ask for). Empty once written.
    pub fn start(&mut self) -> Vec<String> {
        if std::mem::replace(&mut self.started, true) {
            return Vec::new();
        }
        let mut lines = vec![wire::initialize(&self.ask(Own::Initialize))];
        if let Some(mode) = self.start_mode.take() {
            lines.push(wire::set_mode(&self.ask(Own::SetMode(mode.clone())), &mode));
        }
        lines.push(wire::get_settings(&self.ask(Own::GetSettings { first: true })));
        self.settings_pending = true;
        lines
    }

    /// The lines `input` writes, after the init burst when it has not gone out yet. A prompt waits for the answers to
    /// `initialize` and the first `get_settings`; a Stop before them cancels the waiting prompts instead of interrupting.
    pub fn input(&mut self, input: DriverInput) -> Result<Vec<String>, DriverError> {
        let lines = match input {
            DriverInput::Prompt { prompt, text, images, place } => {
                self.title.prompt(&prompt, &text);
                let steer = place == Placement::Steer;
                if steer {
                    self.steers.insert(prompt.0.clone());
                }
                let line = wire::user(&prompt, &self.session, &text, &images, steer);
                if !self.ready() {
                    self.held.push((prompt, line));
                    return Ok(self.start());
                }
                vec![line]
            }
            DriverInput::Interrupt { .. } if !self.ready() && !self.held.is_empty() => {
                self.cancelled.extend(self.held.drain(..).map(|(prompt, _)| prompt));
                Vec::new()
            }
            DriverInput::Interrupt { for_prompts, cancel_steers, .. } => {
                let own = if cancel_steers { Own::CancelQueued } else { Own::Quiet };
                self.cancel_unanswered |= cancel_steers;
                vec![wire::interrupt(&self.ask(own), &for_prompts, cancel_steers)]
            }
            DriverInput::Withdraw { .. } => {
                return Err(DriverError::Unsupported("withdraw: Claude's queued prompts wait in the client".into()));
            }
            DriverInput::Answer { card, answer } => vec![self.requests.answer(&card, &answer)?],
            // Settings read before Claude answers `set_model` can name the old model, so the re-read waits for it.
            DriverInput::SetModel { model } => vec![wire::set_model(&self.ask(Own::SetModel { reread: true }), model.as_deref())],
            DriverInput::SetEffort { effort } => {
                if let Some(e) = effort.as_deref().filter(|e| !wire::safe_effort(e)) {
                    return Err(DriverError::Unsupported(format!("effort {e:?} (Claude takes {})", wire::EFFORTS.join(", "))));
                }
                vec![
                    wire::set_effort(&self.ask(Own::SetEffort), effort.as_deref()),
                    wire::get_settings(&self.ask(Own::GetSettings { first: false })),
                ]
            }
            DriverInput::SetMode { mode } => vec![wire::set_mode(&self.ask(Own::SetMode(mode.clone())), &mode)],
            DriverInput::SetUltracode { on } => vec![
                wire::set_ultracode(&self.ask(Own::SetUltracode), on),
                wire::get_settings(&self.ask(Own::GetSettings { first: false })),
            ],
            DriverInput::SetFast { .. } => return Err(DriverError::Unsupported("fast mode: Codex only".into())),
            DriverInput::StopTask { task } => vec![wire::stop_task(&self.ask(Own::StopTask), &task)],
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
                    Some("get_settings") => Own::GetSettings { first: false },
                    Some("set_model") => Own::SetModel { reread: false },
                    Some("apply_flag_settings") if v.pointer("/request/settings/effortLevel").is_none() => Own::SetUltracode,
                    Some("apply_flag_settings") => Own::SetEffort,
                    Some("stop_task") => Own::StopTask,
                    Some("set_permission_mode") => {
                        Own::SetMode(v.get("request").and_then(|r| str_at(r, "mode")).unwrap_or_default().to_string())
                    }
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

    /// The run state Claude last reported (`session_state_changed`, or `initialize`'s `session_state`), a held wait
    /// included, so an exit during it is one during a turn.
    pub fn run(&self) -> RunState {
        if self.waiting { RunState::RequiresAction } else { self.run }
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
        if str_at(&v, "type") == Some("assistant") {
            self.tasks.assistant(&v);
        }
        match str_at(&v, "type").unwrap_or_default() {
            "stream_event" if main => {
                if let Some(event) = v.get("event") {
                    self.stream.event(event, &v, self.applied.effort.as_deref(), out);
                }
            }
            "assistant" if main => self.assistant(&v, out),
            "user" if main => self.outcome.user(&v, out),
            "result" => {
                self.waiting = false;
                self.tasks.turn_ended();
                self.stream.end_turn(out);
                self.outcome.result(&v, out);
                let description = self.title.turn_ended(&v);
                self.ask_title(description, &mut fed.replies);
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
                    if stage == PromptStage::Cancelled && self.cancel_unanswered && self.taken_steers.contains(uuid) {
                        self.deferred.push(uuid.to_string());
                        return fed;
                    }
                    let stage = match stage {
                        PromptStage::Queued if self.steers.contains(uuid) => PromptStage::Steering,
                        PromptStage::Started if self.steers.contains(uuid) => {
                            self.taken_steers.insert(uuid.to_string());
                            stage
                        }
                        PromptStage::Completed | PromptStage::Cancelled => {
                            self.steers.remove(uuid);
                            self.taken_steers.remove(uuid);
                            stage
                        }
                        _ => stage,
                    };
                    out.push(ChatEvent::Prompt { prompt: PromptId(uuid.to_string()), stage });
                    if stage == PromptStage::Started {
                        let description = self.title.started(uuid);
                        self.ask_title(description, &mut fed.replies);
                    }
                }
            }
            "control_request" => self.control_request(&v, out, &mut fed.replies),
            "control_cancel_request" => {
                self.waiting = false;
                if let Some(id) = str_at(&v, "request_id") {
                    self.requests.withdrawn(id, out);
                }
            }
            "control_response" => self.control_response(&v, out, &mut fed.replies),
            "system" => self.system(&v, out, now_ms),
            _ => {}
        }
        // `/effort ultracode`, `/model x` and the like change what answers next without a word on the wire.
        if fed.events.iter().any(|e| matches!(e, ChatEvent::CommandOutput { .. })) {
            fed.replies.push(wire::get_settings(&self.ask(Own::GetSettings { first: false })));
        }
        self.activity.events(&fed.events, now_ms);
        if *self.activity.shown() != before {
            fed.events.push(ChatEvent::Activity { activity: self.activity.shown().clone() });
        }
        fed
    }

    fn ready(&self) -> bool {
        self.live && !self.settings_pending
    }

    /// Reports the prompts a Stop cancelled once Claude is live, and writes the held ones once it is ready.
    fn release(&mut self, out: &mut Vec<ChatEvent>, replies: &mut Vec<String>) {
        if !self.live {
            return;
        }
        out.extend(self.cancelled.drain(..).map(|prompt| ChatEvent::Prompt { prompt, stage: PromptStage::Cancelled }));
        if !self.settings_pending {
            replies.extend(self.held.drain(..).map(|(_, line)| line));
        }
    }

    /// Registers a control request of ccm's under the next `ccm-N` id.
    fn ask(&mut self, own: Own) -> String {
        self.requests_sent += 1;
        let id = format!("ccm-{}", self.requests_sent);
        self.own.insert(id.clone(), own);
        id
    }

    fn ask_title(&mut self, description: Option<String>, replies: &mut Vec<String>) {
        if let Some(description) = description {
            let id = self.ask(Own::Title);
            replies.push(wire::generate_session_title(&id, &description, true));
        }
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
        let Some(block) = message.get("content").and_then(|c| c.get(0)) else { return };
        if matches!(str_at(block, "type"), Some("text" | "thinking" | "tool_use")) {
            self.stream.assistant(uuid, message_id, block, out);
        }
    }

    fn control_request(&mut self, v: &Value, out: &mut Vec<ChatEvent>, replies: &mut Vec<String>) {
        let Some(id) = str_at(v, "request_id") else { return };
        let held = std::mem::take(&mut self.waiting);
        let request = v.get("request");
        match request.and_then(|r| str_at(r, "subtype")) {
            Some("can_use_tool") if self.granting() && request.is_some_and(requests::grantable) => requests::grant(v, replies),
            Some("can_use_tool") => {
                let at = out.len();
                self.requests.ask(v, out, replies);
                if held && out.len() > at {
                    self.run = RunState::RequiresAction;
                    out.insert(at, ChatEvent::Run { run: self.run });
                }
            }
            Some("elicitation") => replies.push(wire::decline(id)),
            // Claude waits on every request it sends, so one ccm cannot serve is refused rather than left.
            other => replies.push(wire::error(id, &format!("unsupported control request: {}", other.unwrap_or("(none)")))),
        }
    }

    /// Opted in and in bypass mode: the tool permissions Claude asks now are ccm's to grant.
    fn granting(&self) -> bool {
        self.skips_protected && self.mode.as_deref() == Some(BYPASS)
    }

    fn system(&mut self, v: &Value, out: &mut Vec<ChatEvent>, now_ms: i64) {
        let Some(subtype) = str_at(v, "subtype") else { return };
        // `permissionMode` (each turn's `init`) is the mode Claude runs in, which a plan approved in a turn may change.
        if let Some(mode) = str_at(v, "permissionMode") {
            self.mode = Some(mode.to_string());
        }
        match subtype {
            "session_state_changed" => {
                if let Some(run) = v.get("state").and_then(run_state) {
                    // Claude says it waits before the ask it waits on: one ccm grants never shows the session waiting.
                    self.waiting = false;
                    if run == RunState::RequiresAction && self.granting() {
                        self.waiting = true;
                        return;
                    }
                    self.run = run;
                    out.push(ChatEvent::Run { run });
                }
            }
            "commands_changed" if v.get("commands").is_some_and(Value::is_array) => {
                let info = self.info.get_or_insert_with(ChatInfo::default);
                info.commands = info::commands(v.get("commands"));
                out.push(ChatEvent::Info { info: info.clone() });
            }
            "background_tasks_changed" | "task_started" | "task_progress" => {
                if let Some(tasks) = self.tasks.system(v, subtype, now_ms) {
                    self.activity.background(u32::try_from(tasks.len()).unwrap_or(u32::MAX));
                    out.push(ChatEvent::BackgroundTasks { tasks });
                }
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
