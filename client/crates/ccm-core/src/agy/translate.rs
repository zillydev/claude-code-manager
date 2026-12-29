//! The sans-IO half of `AgyDriver`: `start`, `on_line` and `input` turn ACP lines and the host's `DriverInput`s into
//! `ChatEvent`s and the lines to write, with no process, clock or thread. A turn is running while any `session/prompt`
//! RPC is in flight: a steer adds a second one, `session/cancel` only asks, and the turn ends when the last one replies.
//! A steer waits as agy's (`Steering`) until agy writes its user step: `Reconciled` reads that step and takes it in.

mod ask;
mod update;

use std::collections::HashMap;

use ccm_domain::Provider;
use ccm_domain::backend::chat::{
    Activity, Applied, ChatEvent, ChatInfo, HostPhase, PromptId, PromptStage, RunState, TurnFailure, split_unlisted,
};
use ccm_domain::backend::request::RequestAnswer;
use ccm_domain::machines::host::{AgyContinuation, AgyWire};
use serde_json::{Value, json};

use super::{FORBIDDEN_MODES, STEER_SINCE, rpc};
use crate::driver::{DriverError, DriverInput, DriverSpec};
pub use crate::line_driver::Output;
use crate::line_driver::Wire;
use ask::OpenAsk;
use update::Stream;

const SET_MODEL: &str = "set model";
const SET_EFFORT: &str = "set effort";

/// What a client request in flight was for.
#[derive(Clone, Debug, PartialEq)]
enum Pending {
    Initialize,
    Open,
    Prompt,
    SetMode(String),
    /// A `session/set_config_option`, whose reply holds every option; what it set, for a refusal.
    SetConfig(&'static str),
}

/// The running turn: every prompt sent into it (the first, then steers), each by its `session/prompt` id, and the text
/// it answered.
#[derive(Debug, Default)]
struct Turn {
    prompts: Vec<(u64, PromptId)>,
    text: String,
}

impl Turn {
    fn ids(&self) -> Vec<PromptId> {
        self.prompts.iter().map(|(_, p)| p.clone()).collect()
    }

    /// A steer is in it: agy answers a steer only at a later model call than the one running when it was sent.
    fn steered(&self) -> bool {
        self.prompts.len() > 1
    }
}

pub struct Translator {
    spec: DriverSpec,
    next_id: u64,
    pending: HashMap<u64, Pending>,
    /// agy's session id, once `session/new|resume` answered.
    session: Option<String>,
    info: ChatInfo,
    /// The base model (`configOptions`' `model`) and its thinking level as the effort.
    settings: Applied,
    /// Inputs that arrived before the session was open, and prompts sent while a model or level change is unanswered,
    /// replayed in order once the session is open and settled.
    held: Vec<DriverInput>,
    /// A thinking level asked for while a model change is unanswered: agy checks a level against the model in force, so
    /// it goes out once the change is answered.
    level_after_model: Option<String>,
    in_flight: Vec<u64>,
    turn: Option<Turn>,
    stream: Stream,
    /// Whether agy works with no prompt RPC open (a background command, a subagent).
    continuation: AgyContinuation,
    asks: Vec<OpenAsk>,
}

impl Translator {
    pub fn new(spec: DriverSpec) -> Translator {
        Translator {
            spec,
            next_id: 0,
            pending: HashMap::new(),
            session: None,
            info: ChatInfo { provider: Provider::Agy, ..ChatInfo::default() },
            settings: Applied::default(),
            held: Vec::new(),
            level_after_model: None,
            in_flight: Vec::new(),
            turn: None,
            stream: Stream::default(),
            continuation: AgyContinuation::new(),
            asks: Vec::new(),
        }
    }

    /// The session is open and takes prompts.
    pub fn live(&self) -> bool {
        self.session.is_some()
    }

    /// A turn is running or parked on a card.
    pub fn in_turn(&self) -> bool {
        !self.in_flight.is_empty() || !self.asks.is_empty()
    }

    /// agy's own id for the session, once open.
    pub fn session(&self) -> Option<&str> {
        self.session.as_deref()
    }

    fn request(&mut self, out: &mut Output, method: &str, params: Value, pending: Pending) -> u64 {
        self.next_id += 1;
        out.lines.push(rpc::request(self.next_id, method, params));
        self.pending.insert(self.next_id, pending);
        self.next_id
    }

    /// The handshake: `initialize`, never advertising file writes (agy would swap its own diff edits for whole-file
    /// `client_edit_file` calls) and advertising forms (without them `ask_question` degrades to text and ends the turn).
    pub fn start(&mut self) -> Output {
        let mut out = Output { events: vec![ChatEvent::Phase { phase: HostPhase::Starting }], ..Output::default() };
        let params = json!({
            "protocolVersion": 1,
            "clientCapabilities": {
                "fs": {"readTextFile": false, "writeTextFile": false},
                "terminal": false,
                "elicitation": {"form": {}},
            },
            "clientInfo": {"name": "claude-code-manager", "version": env!("CARGO_PKG_VERSION")},
        });
        self.request(&mut out, "initialize", params, Pending::Initialize);
        out
    }

    pub fn on_line(&mut self, line: &str, now_ms: i64) -> Output {
        let mut out = Output::default();
        match rpc::parse(line) {
            Some(rpc::Incoming::Response { id, outcome }) => {
                let pending = id.as_u64().and_then(|id| self.pending.remove(&id).map(|p| (id, p)));
                if let Some((id, pending)) = pending {
                    self.on_reply(&mut out, id, pending, outcome, now_ms);
                }
            }
            Some(rpc::Incoming::Request { id, method, params }) => self.on_request(&mut out, id, &method, &params, now_ms),
            Some(rpc::Incoming::Notification { method, params }) if method == "session/update" => {
                self.on_update(&mut out, params.get("update").unwrap_or(&Value::Null), now_ms);
            }
            _ => {}
        }
        out
    }

    fn on_reply(&mut self, out: &mut Output, id: u64, pending: Pending, outcome: Result<Value, rpc::RpcError>, now_ms: i64) {
        match (pending, outcome) {
            (Pending::Initialize, Ok(result)) => {
                self.info.version = result.pointer("/agentInfo/version").and_then(Value::as_str).map(str::to_string);
                let (method, mut params) = match self.spec.resume {
                    true => ("session/resume", json!({"sessionId": self.spec.session.as_str()})),
                    false => ("session/new", json!({})),
                };
                params["cwd"] = json!(self.spec.cwd.to_string_lossy());
                params["mcpServers"] = json!([]);
                self.request(out, method, params, Pending::Open);
            }
            (Pending::Open, Ok(result)) => self.opened(out, &result, now_ms),
            (Pending::Initialize | Pending::Open, Err(err)) => {
                out.events.push(failure(TurnFailure::SESSION_START, err.to_string(), Vec::new(), None));
                out.fail_start = true;
            }
            (Pending::Prompt, outcome) => self.prompt_replied(out, id, outcome),
            (Pending::SetMode(mode), Ok(_)) => self.set(out, Applied { mode: Some(mode), ..self.settings.clone() }),
            (Pending::SetConfig(what), outcome) => {
                match outcome {
                    Ok(result) => self.config_options(out, &result),
                    Err(err) => out.events.push(refused(what, &err)),
                }
                if what == SET_MODEL
                    && !self.model_pending()
                    && let (Some(level), Some(session)) = (self.level_after_model.take(), self.session.clone())
                {
                    self.set_config(out, &session, "thought_level", level, SET_EFFORT);
                }
                if !self.settling() {
                    self.replay_held(out, now_ms);
                }
            }
            (Pending::SetMode(_), Err(err)) => out.events.push(refused("set mode", &err)),
        }
    }

    fn model_pending(&self) -> bool {
        self.pending.values().any(|p| matches!(p, Pending::SetConfig(what) if *what == SET_MODEL))
    }

    /// A model or level change is unanswered or queued: a prompt sent now could start its turn on the old settings.
    fn settling(&self) -> bool {
        self.level_after_model.is_some() || self.pending.values().any(|p| matches!(p, Pending::SetConfig(_)))
    }

    fn replay_held(&mut self, out: &mut Output, now_ms: i64) {
        for input in std::mem::take(&mut self.held) {
            match self.input(input, now_ms) {
                Ok(more) => out.merge(more),
                Err(err) => out.events.push(ChatEvent::Refused { what: "held input".into(), reason: err.to_string() }),
            }
        }
    }

    fn opened(&mut self, out: &mut Output, result: &Value, now_ms: i64) {
        let id = result.get("sessionId").and_then(Value::as_str).unwrap_or(self.spec.session.as_str()).to_string();
        self.info.session = ccm_domain::session::SessionId::new(id.clone()).ok();
        self.session = Some(id);
        self.models(result.get("models").unwrap_or(&Value::Null));
        let modes = result.pointer("/modes/availableModes").and_then(Value::as_array).cloned().unwrap_or_default();
        self.info.modes = modes.iter().filter_map(|m| m.get("id").and_then(Value::as_str).map(str::to_string)).collect();
        // `configOptions` names the base model and level apart; `currentModelId` stands in where it is missing.
        let (model, effort) = result.pointer("/models/currentModelId").and_then(Value::as_str).map(|id| self.split(id)).unzip();
        self.settings.model = model;
        self.settings.effort = effort.flatten();
        self.settings.mode = result.pointer("/modes/currentModeId").and_then(Value::as_str).map(str::to_string);
        self.config_options(&mut Output::default(), result);
        // A resumed conversation answers with its own model; a new one with agy's default, before the pick is set.
        if !self.spec.resume {
            self.info.default_model.clone_from(&self.settings.model);
        }
        out.events.push(ChatEvent::Info { info: self.info.clone() });
        out.events.push(self.settings_event());
        out.events.push(ChatEvent::Phase { phase: HostPhase::Live });
        let (model, level) = self.spec.model.as_deref().map(|m| self.split(m)).unzip();
        let effort = self.spec.effort.clone().or(level.flatten());
        // A model listing no levels (Orchestrator) has no `thought_level` to set.
        let runs = model.as_ref().or(self.settings.model.as_ref());
        let leveled = self.info.models.iter().find(|m| Some(&m.id) == runs).is_none_or(|m| !m.efforts.is_empty());
        let wants = [
            self.spec.mode.clone().filter(|m| self.settings.mode.as_ref() != Some(m)).map(|mode| DriverInput::SetMode { mode }),
            model.clone().filter(|m| self.settings.model.as_ref() != Some(m)).map(|m| DriverInput::SetModel { model: Some(m) }),
            effort.filter(|e| leveled && self.settings.effort.as_ref() != Some(e)).map(|e| DriverInput::SetEffort { effort: Some(e) }),
        ];
        let held = std::mem::take(&mut self.held);
        self.held = wants.into_iter().flatten().chain(held).collect();
        self.replay_held(out, now_ms);
    }

    /// Handles the host's input. Before the session is open, inputs wait and run in order once it is; a prompt also waits
    /// for an unanswered model or level change. A stop cancels the prompts still waiting.
    pub fn input(&mut self, input: DriverInput, now_ms: i64) -> Result<Output, DriverError> {
        let mut out = Output::default();
        let interrupt = matches!(input, DriverInput::Interrupt { .. });
        if interrupt {
            for held in std::mem::take(&mut self.held) {
                match held {
                    DriverInput::Prompt { prompt, .. } => out.events.push(stage(prompt, PromptStage::Cancelled)),
                    other => self.held.push(other),
                }
            }
        }
        let Some(session) = self.session.clone() else {
            if !interrupt {
                self.held.push(input);
            }
            return Ok(out);
        };
        if matches!(input, DriverInput::Prompt { .. }) && self.settling() {
            self.held.push(input);
            return Ok(out);
        }
        match input {
            DriverInput::Prompt { prompt, text, images, .. } => self.prompt(&mut out, &session, prompt, text, &images, now_ms)?,
            DriverInput::Interrupt { .. } => {
                if !self.in_flight.is_empty() || self.continuation.is_detached() {
                    out.lines.push(rpc::notification("session/cancel", json!({"sessionId": session})));
                }
                let asks = std::mem::take(&mut self.asks);
                let any = !asks.is_empty();
                for ask in asks {
                    out.lines.push(rpc::result(&ask.wire, ask::cancel(&ask)));
                    out.events.push(ChatEvent::RequestCancelled { request: ask.card.id });
                }
                if any {
                    self.run_after_asks(&mut out);
                }
            }
            DriverInput::Withdraw { .. } => return Err(DriverError::Unsupported("withdraw: agy keeps no queue".into())),
            DriverInput::Answer { card, answer } => self.answer(&mut out, &card.id, &answer, now_ms)?,
            // The base model keeps the session's thinking level (agy fits it to the model); a leveled id sets both.
            DriverInput::SetModel { model: Some(model) } => {
                let (base, level) = self.split(&model);
                self.set_config(&mut out, &session, "model", base, SET_MODEL);
                // A level queued for an earlier model change belongs to that model, never this one.
                self.level_after_model = level;
            }
            DriverInput::SetEffort { effort: Some(effort) } if self.model_pending() => self.level_after_model = Some(effort),
            DriverInput::SetEffort { effort: Some(effort) } => self.set_config(&mut out, &session, "thought_level", effort, SET_EFFORT),
            DriverInput::SetModel { model: None } | DriverInput::SetEffort { effort: None } => {}
            DriverInput::SetUltracode { .. } => return Err(DriverError::Unsupported("ultracode: Claude only".into())),
            DriverInput::SetFast { .. } => return Err(DriverError::Unsupported("fast mode: Codex only".into())),
            // agy's ACP cancels only its whole tree (`session/cancel`).
            DriverInput::StopTask { .. } => return Err(DriverError::Unsupported("stop task: Claude only".into())),
            DriverInput::SetMode { mode } => {
                if FORBIDDEN_MODES.contains(&mode.as_str()) || !self.info.modes.contains(&mode) {
                    return Err(DriverError::Unsupported(format!("mode {mode}: agy offers {}", self.info.modes.join(", "))));
                }
                let params = json!({"sessionId": session, "modeId": mode});
                self.request(&mut out, "session/set_mode", params, Pending::SetMode(mode));
            }
        }
        Ok(out)
    }

    fn set_config(&mut self, out: &mut Output, session: &str, option: &str, value: String, what: &'static str) {
        let params = json!({"sessionId": session, "configId": option, "value": value});
        self.request(out, "session/set_config_option", params, Pending::SetConfig(what));
    }

    /// A model id as base and level: a listed id is a base, a leveled one (`gemini-4-neon-high`) its base at that level.
    fn split(&self, id: &str) -> (String, Option<String>) {
        let (base, level) = split_unlisted(&self.info.models, id);
        (base.to_owned(), level.map(str::to_owned))
    }

    fn prompt(
        &mut self,
        out: &mut Output,
        session: &str,
        prompt: PromptId,
        text: String,
        images: &[ccm_domain::backend::chat::ImageAttachment],
        now_ms: i64,
    ) -> Result<(), DriverError> {
        let steer = !self.in_flight.is_empty();
        if steer && !self.steers() {
            return Err(DriverError::Unsupported(format!(
                "a prompt mid-turn needs agy {}.{}.{} or newer",
                STEER_SINCE.0, STEER_SINCE.1, STEER_SINCE.2
            )));
        }
        let mut blocks: Vec<Value> = images.iter().map(|i| json!({"type": "image", "mimeType": i.media_type, "data": i.base64})).collect();
        if !text.is_empty() || blocks.is_empty() {
            blocks.insert(0, json!({"type": "text", "text": text}));
        }
        let id = self.request(out, "session/prompt", json!({"sessionId": session, "prompt": blocks}), Pending::Prompt);
        self.in_flight.push(id);
        let took_over = self.continuation.step(AgyWire::PromptSent);
        let turn = self.turn.get_or_insert_with(Turn::default);
        turn.prompts.push((id, prompt.clone()));
        if steer {
            // The earlier RPC's `end_turn` only hands the turn over: agy streams the rest of its reply and takes the steer
            // in at its next model call, so until its user step is read it is agy's, and agy gives none back.
            self.steer_sent(out);
            out.events.push(stage(prompt, PromptStage::Steering));
        } else {
            // The turn takes over from any detached stretch: its updates are the turn's, in the turn's own message.
            self.end_message(out);
            out.events.extend(took_over);
            out.events.push(stage(prompt, PromptStage::Started));
            out.events.push(ChatEvent::Run { run: RunState::Running });
            self.activity(out, Some("requesting"), now_ms);
        }
        Ok(())
    }

    /// Whether this agy steers: 1.5.0 and newer, by `initialize`'s `agentInfo.version`.
    fn steers(&self) -> bool {
        let Some(version) = self.info.version.as_deref() else { return false };
        let mut parts = version.split(['.', '-', '+']).map(|p| p.parse::<u32>().unwrap_or(0));
        let parsed = (parts.next().unwrap_or(0), parts.next().unwrap_or(0), parts.next().unwrap_or(0));
        parsed >= STEER_SINCE
    }

    fn answer(&mut self, out: &mut Output, card: &str, answer: &RequestAnswer, now_ms: i64) -> Result<(), DriverError> {
        let at =
            self.asks.iter().position(|a| a.card.id == card).ok_or_else(|| DriverError::Unsupported(format!("no open request {card}")))?;
        let reply = ask::reply(&self.asks[at], answer)?;
        let ask = self.asks.remove(at);
        out.lines.push(rpc::result(&ask.wire, reply));
        out.events.push(ChatEvent::RequestSettled { request: ask.card.id, ok: true, error: None });
        self.run_after_asks(out);
        if let RequestAnswer::Dismiss { interrupt: true, .. } = answer {
            out.merge(self.input(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false }, now_ms)?);
        }
        Ok(())
    }

    fn on_request(&mut self, out: &mut Output, id: Value, method: &str, params: &Value, now_ms: i64) {
        let ask = match method {
            "session/request_permission" => Some(ask::permission(&id, params)),
            "elicitation/create" if params.get("mode").and_then(Value::as_str) == Some("form") => ask::form(&id, params),
            "elicitation/create" => None,
            _ => {
                out.lines.push(rpc::error(&id, rpc::METHOD_NOT_FOUND, &format!("{method}: this client serves no files or terminals")));
                return;
            }
        };
        let Some(mut ask) = ask else { return out.lines.push(rpc::result(&id, ask::declined())) };
        self.detach_if_idle(out, now_ms);
        ask.card.detached = self.in_flight.is_empty();
        out.events.push(ChatEvent::Request { card: ask.card.clone() });
        self.asks.push(ask);
        out.events.push(ChatEvent::Run { run: RunState::RequiresAction });
    }

    /// Once no card is open, the run goes back to the turn, or to idle when only detached work asked.
    fn run_after_asks(&self, out: &mut Output) {
        if self.asks.is_empty() {
            let run = if self.in_flight.is_empty() { RunState::Idle } else { RunState::Running };
            out.events.push(ChatEvent::Run { run });
        }
    }

    fn activity(&mut self, out: &mut Output, label: Option<&str>, now_ms: i64) {
        // ACP's `usage_update.used` is the whole context window, not the step's tokens, so agy's activity names none.
        let activity = Activity { label: label.map(str::to_string), since_ms: label.map(|_| now_ms), ..Activity::default() };
        out.events.push(ChatEvent::Activity { activity });
    }

    fn settings_event(&self) -> ChatEvent {
        ChatEvent::Settings(self.settings.clone())
    }

    /// The settings are `applied` (agy offers no ultracode); reported when they changed.
    fn set(&mut self, out: &mut Output, applied: Applied) {
        let changed = self.settings != applied;
        self.settings = applied;
        if changed {
            out.events.push(self.settings_event());
        }
    }
}

/// A tool call's input: ACP's `rawInput`, or agy's own `args` (the same JSON).
fn raw_input(call: &Value) -> Option<&Value> {
    call.get("rawInput").or_else(|| call.get("args")).filter(|v| !v.is_null())
}

fn stage(prompt: PromptId, stage: PromptStage) -> ChatEvent {
    ChatEvent::Prompt { prompt, stage }
}

/// A failed turn; `stop_reason` is the `stopReason` agy ended it with, when it ended one.
fn failure(kind: &str, message: String, prompts: Vec<PromptId>, stop_reason: Option<&str>) -> ChatEvent {
    let stop_reason = stop_reason.map(str::to_string);
    let failure = TurnFailure {
        kind: kind.into(),
        status: None,
        message,
        resets_at: None,
        action_url: None,
        prompts,
        texts: Vec::new(),
        stop_reason,
        limit: None,
    };
    ChatEvent::Failure { failure }
}

fn refused(what: &str, err: &rpc::RpcError) -> ChatEvent {
    ChatEvent::Refused { what: what.into(), reason: err.to_string() }
}

impl Wire for Translator {
    type Say = String;
    type Heard = str;

    fn start(&mut self) -> Output {
        Translator::start(self)
    }

    fn hear(&mut self, line: &str, now_ms: i64) -> Output {
        Translator::on_line(self, line, now_ms)
    }

    fn input(&mut self, input: DriverInput, now_ms: i64) -> Result<Output, DriverError> {
        Translator::input(self, input, now_ms)
    }

    fn live(&self) -> bool {
        Translator::live(self)
    }

    fn in_turn(&self) -> bool {
        Translator::in_turn(self)
    }
}
