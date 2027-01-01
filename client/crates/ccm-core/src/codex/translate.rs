//! The sans-IO half of `CodexDriver`: `start`, `on_line` and `input` turn `codex app-server` lines and the host's
//! `DriverInput`s into `ChatEvent`s and the lines to write, with no process, clock or thread.
//!
//! The thread opens with `thread/start` (Codex mints its id, and `Info.session` rekeys the session to it) or
//! `thread/resume`, which names the model only when it comes with no effort; each prompt is a `turn/start` carrying the
//! model and effort chosen last. A turn runs from its `turn/start` to its `turn/completed`, whose `status` says how it
//! ended; a Stop asks `turn/interrupt` and settles on that `turn/completed`. `items` streams the turn's items and
//! settles each by the id its rollout line carries; `turn` reads usage, failures and the turn's end; `ask` makes cards
//! of what Codex asks and replies to them. A Stop refuses every open ask before it interrupts. An untitled session asks
//! Claude for a name (`super::title`) and sets
//! it with `thread/name/set`; `thread/name/updated` says Codex holds a name.
//!
//! One connection also streams the session's subagents' threads: their turns and items are theirs, never the
//! session's, while what they ask is shown as asked by a subagent.

mod ask;
mod items;
mod queue;
mod turn;

use std::collections::HashMap;
use std::path::PathBuf;

use ccm_domain::Provider;
use ccm_domain::backend::chat::{
    Activity, Applied, ChatEvent, ChatInfo, HostPhase, ImageAttachment, ModelChoice, PromptId, PromptStage, RunState, TurnFailure,
};
use ccm_domain::backend::request::RequestAnswer;
use ccm_domain::backend::settings::CodexConfig;
use ccm_domain::session::SessionId;
use serde_json::{Value, json};

use super::probe::models_page;
use super::rpc::{self, Incoming, RpcError};
use super::title::{Source, Title};
use crate::driver::{DriverError, DriverInput, DriverSpec, Permissions, Placement, Titled};
pub use crate::line_driver::Output;
use crate::line_driver::Wire;
use crate::util::str_at;
use ask::OpenAsk;
use items::Stream;
pub(super) use turn::Turn;

/// What a client request in flight was for.
#[derive(Clone, Debug, PartialEq)]
enum Pending {
    Initialize,
    /// A `model/list` page.
    Models,
    /// `thread/start` or `thread/resume`.
    Open,
    TurnStart,
    Interrupt,
    /// `thread/queue/list` as the thread opened: whether the CLI has a queue, and what a resumed thread's holds.
    QueueList,
    QueueAdd(PromptId),
    QueueDelete(PromptId, queue::Unqueue),
    QueueStart,
    /// A steer into the running turn, and whether this is its second try.
    Steer(Box<queue::Row>, bool),
    /// `thread/name/set` with a title Claude made.
    Name,
    /// `thread/settings/update` for Fast (`serviceTier`).
    SetSettings,
}

/// `thread/start|resume`'s permissions, as Settings → Codex chose them, and the user reviewing approvals.
fn policy(permissions: Permissions) -> Value {
    json!({
        "approvalPolicy": CodexConfig::approval_policy(permissions.auto_approve),
        "sandbox": CodexConfig::sandbox_mode(permissions.sandbox),
        "approvalsReviewer": "user",
    })
}

/// `model/list`'s pages so far.
#[derive(Debug, Default)]
struct Pages {
    models: Vec<ModelChoice>,
    default_model: Option<String>,
}

pub struct Translator {
    spec: DriverSpec,
    next_id: u64,
    pending: HashMap<u64, Pending>,
    /// Codex's thread id, once `thread/start|resume` answered.
    thread: Option<String>,
    /// The thread's rollout, as `thread/start|resume` named it.
    rollout: Option<PathBuf>,
    info: ChatInfo,
    /// The model, effort and fast tier the next `turn/start` names.
    settings: Applied,
    /// The thread's last reported `serviceTier` (`"priority"`, `"default"`, …).
    thread_tier: Option<String>,
    /// Inputs that arrived before the thread opened, run in order once it has.
    held: Vec<DriverInput>,
    /// `model/list` is unanswered: the open thread is announced once it is, so its `Info` names the models.
    listing: bool,
    /// The `model/list` pages read so far, which name the models only once the last one is in.
    pages: Pages,
    /// The open thread was announced (`Info`, `Settings`, `Live`).
    announced: bool,
    turn: Option<Turn>,
    stream: Stream,
    pub(super) preview: fn(&str) -> Option<ImageAttachment>,
    /// The cards Codex waits on, oldest first.
    asks: Vec<OpenAsk>,
    /// Each file change of any thread (a subagent's too) from its start to its end: its approval names it only by id.
    changes: HashMap<String, Value>,
    queued: queue::Queued,
    /// Of `DriverSpec::returned`, those not yet made sure of: all until the resumed thread's queue is listed, then
    /// those whose row is still being taken off.
    returned_left: Vec<PromptId>,
    title: Title,
}

impl Translator {
    pub fn new(spec: DriverSpec) -> Translator {
        let returned_left = spec.returned.clone();
        let title = Title::new(&spec);
        Translator {
            spec,
            next_id: 0,
            pending: HashMap::new(),
            thread: None,
            rollout: None,
            info: ChatInfo { provider: Provider::Codex, ..ChatInfo::default() },
            settings: Applied::default(),
            thread_tier: None,
            held: Vec::new(),
            listing: false,
            pages: Pages::default(),
            announced: false,
            turn: None,
            stream: Stream::default(),
            preview: |_| None,
            asks: Vec::new(),
            changes: HashMap::new(),
            queued: queue::Queued::default(),
            returned_left,
            title,
        }
    }

    /// The thread is open and takes prompts.
    pub fn live(&self) -> bool {
        self.announced
    }

    /// A turn is running.
    pub fn in_turn(&self) -> bool {
        self.turn.is_some()
    }

    /// Codex's id for the thread, once open.
    pub fn thread(&self) -> Option<&str> {
        self.thread.as_deref()
    }

    fn request(&mut self, out: &mut Output, method: &str, params: Value, pending: Pending) -> u64 {
        self.next_id += 1;
        out.lines.push(rpc::request(self.next_id, method, params));
        self.pending.insert(self.next_id, pending);
        self.next_id
    }

    pub fn start(&mut self) -> Output {
        let mut out = Output { events: vec![ChatEvent::Phase { phase: HostPhase::Starting }], ..Output::default() };
        self.next_id += 1;
        out.lines.push(rpc::initialize(self.next_id));
        self.pending.insert(self.next_id, Pending::Initialize);
        out
    }

    pub fn on_line(&mut self, line: &str, now_ms: i64) -> Output {
        let mut out = Output::default();
        match rpc::parse(line) {
            Some(Incoming::Response { id, outcome }) => {
                if let Some(pending) = id.as_u64().and_then(|id| self.pending.remove(&id)) {
                    self.on_reply(&mut out, pending, outcome, now_ms);
                }
            }
            Some(Incoming::Request { id, method, params }) => self.on_request(&mut out, id, &method, &params),
            Some(Incoming::Notification { method, params }) => self.on_notification(&mut out, &method, &params, now_ms),
            None => {}
        }
        out
    }

    fn on_reply(&mut self, out: &mut Output, pending: Pending, outcome: Result<Value, RpcError>, now_ms: i64) {
        match (pending, outcome) {
            (Pending::Initialize, Ok(result)) => {
                self.info.version = str_at(&result, "userAgent").and_then(super::probe::version);
                out.lines.push(rpc::initialized());
                self.request(out, "model/list", json!({}), Pending::Models);
                self.listing = true;
                let mut params = policy(self.spec.permissions);
                let method = if self.spec.resume {
                    params["threadId"] = json!(self.spec.session.as_str());
                    params["excludeTurns"] = json!(true);
                    if self.spec.moved {
                        params["cwd"] = json!(self.spec.cwd.to_string_lossy());
                    }
                    // Codex restores a thread's stored level unless the resume names a model: one wanted with none takes
                    // Codex's own.
                    if let (Some(model), None) = (&self.spec.model, &self.spec.effort) {
                        params["model"] = json!(model);
                    }
                    "thread/resume"
                } else {
                    params["cwd"] = json!(self.spec.cwd.to_string_lossy());
                    if let Some(model) = &self.spec.model {
                        params["model"] = json!(model);
                    }
                    "thread/start"
                };
                if let Some(on) = self.spec.fast {
                    params["serviceTier"] = if on { json!("priority") } else { json!("default") };
                }
                self.request(out, method, params, Pending::Open);
            }
            (Pending::Models, Ok(result)) => {
                let page = models_page(&result);
                self.pages.models.extend(page.models);
                self.pages.default_model = self.pages.default_model.take().or(page.default_model);
                match page.next_cursor {
                    Some(cursor) => {
                        self.request(out, "model/list", json!({"cursor": cursor}), Pending::Models);
                    }
                    None => {
                        let pages = std::mem::take(&mut self.pages);
                        self.info.models = pages.models;
                        if self.info.default_model.is_none() && !self.spec.resume {
                            self.info.default_model = pages.default_model;
                        }
                        self.listed(out, now_ms);
                    }
                }
            }
            // A list cut short names no models, so the ones the provider's cache lists stay.
            (Pending::Models, Err(_)) => {
                self.pages = Pages::default();
                self.listed(out, now_ms);
            }
            (Pending::Open, Ok(result)) => self.opened(out, &result, now_ms),
            (Pending::Initialize | Pending::Open, Err(err)) => {
                out.events.push(turn::failure(TurnFailure::SESSION_START, None, err.message, Vec::new(), Vec::new()));
                out.fail_start = true;
            }
            (Pending::TurnStart, outcome) => self.turn_started(out, outcome),
            (Pending::Interrupt, Ok(_)) => {}
            (Pending::Interrupt, Err(err)) => {
                // The turn runs on: the next Stop asks again.
                if let Some(turn) = self.turn.as_mut() {
                    turn.interrupting = false;
                }
                out.events.push(ChatEvent::Refused { what: "stop".into(), reason: err.to_string() });
            }
            (Pending::QueueList, outcome) => self.queue_listed(out, outcome),
            (Pending::QueueAdd(prompt), outcome) => self.queue_added(out, &prompt, outcome),
            (Pending::QueueDelete(prompt, why), outcome) => self.queue_deleted(out, prompt, why, outcome),
            (Pending::QueueStart, _) => self.queue_started(),
            (Pending::Steer(row, retried), outcome) => self.steered(out, *row, retried, outcome),
            (Pending::Name, Ok(_)) => {}
            (Pending::Name, Err(err)) => eprintln!("ccm-core: Codex kept no name for its thread: {}", err.message),
            (Pending::SetSettings, Ok(_)) => {}
            (Pending::SetSettings, Err(err)) => {
                out.events.push(ChatEvent::Refused { what: "set fast mode".into(), reason: err.to_string() })
            }
        }
    }

    fn opened(&mut self, out: &mut Output, result: &Value, now_ms: i64) {
        let Some(id) = result.pointer("/thread/id").and_then(Value::as_str).map(str::to_owned) else {
            out.events.push(turn::failure(TurnFailure::SESSION_START, None, "Codex opened no thread".into(), Vec::new(), Vec::new()));
            out.fail_start = true;
            return;
        };
        self.info.session = SessionId::new(id.clone()).ok();
        self.request(out, "thread/queue/list", json!({"threadId": id}), Pending::QueueList);
        self.thread = Some(id);
        self.rollout = result.pointer("/thread/path").and_then(Value::as_str).map(PathBuf::from);
        let model = str_at(result, "model").map(str::to_owned);
        if !self.spec.resume && self.spec.model.is_none() {
            self.info.default_model.clone_from(&model);
        }
        self.thread_tier = str_at(result, "serviceTier").map(str::to_owned);
        self.settings = Applied {
            model: self.spec.model.clone().or(model),
            effort: self.spec.effort.clone().or_else(|| str_at(result, "reasoningEffort").map(str::to_owned)),
            mode: None,
            ultracode: None,
            fast: None,
        };
        self.announce(out, now_ms);
    }

    /// `model/list` answered its last page (or failed): an open thread waiting for it is announced.
    fn listed(&mut self, out: &mut Output, now_ms: i64) {
        self.listing = false;
        self.announce(out, now_ms);
    }

    /// Whether `model` offers Codex Fast mode, and whether it is active given `picked` and the thread's `serviceTier`.
    fn resolve_fast(&self, model: Option<&str>, picked: Option<bool>) -> Option<bool> {
        let listed = model.and_then(|id| self.info.models.iter().find(|m| m.id == id));
        let tier = match self.thread_tier.as_deref() {
            Some("priority") => Some(true),
            Some("default" | "standard" | "flex") => Some(false),
            _ => None,
        };
        match listed {
            Some(m) if m.fast_description.is_some() => Some(picked.or(tier).or(m.default_fast).unwrap_or(false)),
            Some(_) => None,
            None => picked.or(tier),
        }
    }

    /// Once the thread is open and the models listed: its `Info` (which rekeys a new session to Codex's id), its
    /// settings and `Live`, then the inputs that waited for it.
    fn announce(&mut self, out: &mut Output, now_ms: i64) {
        if self.announced || self.listing || self.thread.is_none() {
            return;
        }
        self.announced = true;
        self.settings.fast = self.resolve_fast(self.settings.model.as_deref(), self.spec.fast);
        out.events.push(ChatEvent::Info { info: self.info.clone() });
        out.events.push(ChatEvent::Settings(self.settings.clone()));
        out.events.push(ChatEvent::Phase { phase: HostPhase::Live });
        for input in std::mem::take(&mut self.held) {
            match self.input(input, now_ms) {
                Ok(more) => out.merge(more),
                Err(err) => out.events.push(ChatEvent::Refused { what: "held input".into(), reason: err.to_string() }),
            }
        }
    }

    fn on_notification(&mut self, out: &mut Output, method: &str, params: &Value, now_ms: i64) {
        if method == "serverRequest/resolved" {
            return self.resolved(out, params.get("requestId").unwrap_or(&Value::Null));
        }
        if method == "account/rateLimits/updated" {
            let usage = super::usage::limits(params.get("rateLimits").unwrap_or(&Value::Null), now_ms);
            return out.events.push(ChatEvent::Usage { usage });
        }
        self.note_change(method, params);
        if let (Some(own), Some(said)) = (self.thread.as_deref(), str_at(params, "threadId"))
            && own != said
        {
            return;
        }
        match method {
            "turn/started" => self.turn_running(out, params, now_ms),
            "turn/completed" => self.turn_completed(out, params),
            "error" => self.error(out, params, now_ms),
            "thread/tokenUsage/updated" => self.usage(out, params, now_ms),
            "thread/name/updated" => {
                if let Some(name) = str_at(params, "threadName").map(str::trim).filter(|n| !n.is_empty()) {
                    self.title.named();
                    out.events.push(ChatEvent::Named { name: name.to_owned() });
                }
            }
            "thread/settings/updated" => {
                if let Some(settings) = params.get("threadSettings").filter(|s| s.is_object())
                    && settings.get("serviceTier").is_some()
                {
                    let said = str_at(settings, "serviceTier").map(str::to_owned);
                    // `null` names no tier, so it never turns Fast back on over a tier named to turn it off.
                    self.thread_tier = said.or_else(|| self.thread_tier.take().filter(|tier| tier == "default"));
                    let fast = self.resolve_fast(self.settings.model.as_deref(), None);
                    self.set(out, Applied { fast, ..self.settings.clone() });
                }
            }
            "item/started"
            | "item/completed"
            | "item/commandExecution/outputDelta"
            | "item/agentMessage/delta"
            | "item/reasoning/summaryTextDelta"
            | "item/reasoning/summaryPartAdded" => self.item_event(out, method, params, now_ms),
            _ => {}
        }
    }

    /// Keeps a file change while it runs, whichever thread runs it.
    fn note_change(&mut self, method: &str, params: &Value) {
        let item = params.get("item").filter(|i| str_at(i, "type") == Some("fileChange"));
        let Some(id) = item.and_then(|i| str_at(i, "id")) else { return };
        match method {
            "item/started" => {
                self.changes.insert(id.to_owned(), item.cloned().unwrap_or_default());
            }
            "item/completed" => {
                self.changes.remove(id);
            }
            _ => {}
        }
    }

    /// Handles the host's input. Before the thread opens, inputs wait and run in order once it has; a Stop cancels
    /// the prompts still waiting.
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
        let Some(thread) = self.thread.clone().filter(|_| self.announced) else {
            if !interrupt {
                self.held.push(input);
            }
            return Ok(out);
        };
        match input {
            DriverInput::Prompt { prompt, text, images, place } => {
                let row = queue::Row::new(prompt, text, images);
                self.prompt(&mut out, &thread, row, place, now_ms);
            }
            DriverInput::Interrupt { hold_queue, .. } => {
                self.withdraw_asks(&mut out);
                self.stop_unanswered_steers(&mut out);
                if let Some(turn) = self.turn.as_mut() {
                    turn.hold_queue = hold_queue;
                }
                self.interrupt(&mut out, &thread);
            }
            DriverInput::Withdraw { prompt } => self.withdraw(&mut out, &prompt),
            DriverInput::Answer { card, answer } => self.answer(&mut out, &card.id, &answer, now_ms)?,
            DriverInput::SetModel { model } => {
                let model = model.or_else(|| self.info.default_model.clone());
                let fast = self.resolve_fast(model.as_deref(), self.settings.fast);
                self.set(&mut out, Applied { model, fast, ..self.settings.clone() });
            }
            DriverInput::SetEffort { effort } => self.set(&mut out, Applied { effort, ..self.settings.clone() }),
            DriverInput::SetMode { mode } => return Err(DriverError::Unsupported(format!("mode {mode}: Codex takes no mode here"))),
            DriverInput::SetUltracode { .. } => return Err(DriverError::Unsupported("ultracode: Claude only".into())),
            DriverInput::SetFast { on } => {
                // Off is named too: `null` leaves the thread on the model's own default tier, which can be Fast.
                let tier = if on { "priority" } else { "default" };
                self.thread_tier = Some(tier.to_owned());
                self.request(&mut out, "thread/settings/update", json!({"threadId": thread, "serviceTier": tier}), Pending::SetSettings);
                self.set(&mut out, Applied { fast: Some(on), ..self.settings.clone() });
            }
            DriverInput::StopTask { .. } => return Err(DriverError::Unsupported("stop task: Claude only".into())),
        }
        Ok(out)
    }

    /// A prompt goes where the host placed it: a turn of its own (ahead of rows a stop left paused), a steer into the
    /// running turn, or the thread's queue. A turn Codex started meanwhile puts a turn's prompt on the queue behind it;
    /// a CLI with no queue (the host holds what is queued) gives one that raced its `Info` back.
    fn prompt(&mut self, out: &mut Output, thread: &str, row: queue::Row, place: Placement, now_ms: i64) {
        match place {
            Placement::Steer => {
                out.events.push(stage(row.prompt.clone(), PromptStage::Steering));
                return self.steer(out, row, false);
            }
            Placement::Turn | Placement::Ahead if self.turn.is_none() && !self.queued.starting => {
                self.start_turn(out, thread, row.prompt, row.text, &row.images);
                if let Some(turn) = self.turn.as_mut() {
                    turn.ahead = place == Placement::Ahead;
                }
                return self.activity(out, Some("requesting"), now_ms);
            }
            Placement::Turn | Placement::Ahead | Placement::Queue => {}
        }
        if self.queued.missing {
            out.events.push(stage(row.prompt, PromptStage::Cancelled));
            let reason = "this Codex has no queue: send it again once the reply ends".to_owned();
            return out.events.push(ChatEvent::Refused { what: "send".into(), reason });
        }
        self.enqueue(out, thread, row);
    }

    /// `turn/start` for `prompt`, with the model and effort chosen last.
    fn start_turn(&mut self, out: &mut Output, thread: &str, prompt: PromptId, text: String, images: &[ImageAttachment]) {
        let mut params = json!({
            "threadId": thread,
            "input": input_items(&text, images),
            "clientUserMessageId": prompt.0,
        });
        if let Some(model) = &self.settings.model {
            params["model"] = json!(model);
        }
        if let Some(effort) = &self.settings.effort {
            params["effort"] = json!(effort);
        }
        if self.settings.fast == Some(true) {
            params["serviceTier"] = json!("priority");
        } else if self.settings.fast == Some(false) && self.thread_tier.as_deref() == Some("priority") {
            params["serviceTier"] = json!("default");
        }
        self.request(out, "turn/start", params, Pending::TurnStart);
        if let Some(source) = self.title.prompt(&text) {
            self.ask_title(out, source);
        }
        self.turn = Some(Turn::new(None, vec![(prompt.clone(), text)]));
        self.stream.reset();
        out.events.push(stage(prompt, PromptStage::Started));
        out.events.push(ChatEvent::Run { run: RunState::Running });
    }

    /// A request of Codex's: a card for an approval or a question, a refusal for anything else.
    fn on_request(&mut self, out: &mut Output, id: Value, method: &str, params: &Value) {
        let agent = str_at(params, "threadId").filter(|t| self.thread.as_deref().is_some_and(|own| own != *t)).map(str::to_owned);
        let asked = match method {
            "item/commandExecution/requestApproval" => Some(ask::command(&id, params, agent)),
            "item/fileChange/requestApproval" => {
                let item = str_at(params, "itemId").and_then(|item| self.changes.get(item));
                Some(ask::file_change(&id, params, item, agent))
            }
            "mcpServer/elicitation/request" => ask::mcp(&id, params, agent).or_else(|| {
                out.lines.push(rpc::result(&id, ask::declined()));
                None
            }),
            "item/tool/requestUserInput" => ask::question(&id, params, agent).or_else(|| {
                out.lines.push(rpc::result(&id, ask::unanswered()));
                None
            }),
            _ => {
                out.lines.push(rpc::error(&id, rpc::METHOD_NOT_FOUND, &format!("{method}: this client does not serve it")));
                None
            }
        };
        let Some(asked) = asked else { return };
        out.events.push(ChatEvent::Request { card: asked.card.clone() });
        self.asks.push(asked);
        out.events.push(ChatEvent::Run { run: RunState::RequiresAction });
    }

    fn answer(&mut self, out: &mut Output, card: &str, answer: &RequestAnswer, now_ms: i64) -> Result<(), DriverError> {
        let at =
            self.asks.iter().position(|a| a.card.id == card).ok_or_else(|| DriverError::Unsupported(format!("no open request {card}")))?;
        let reply = ask::reply(&self.asks[at], answer)?;
        let asked = self.asks.remove(at);
        out.lines.push(rpc::result(&asked.wire, reply));
        out.events.push(ChatEvent::RequestSettled { request: asked.card.id, ok: true, error: None });
        self.run_after_asks(out);
        if let RequestAnswer::Dismiss { interrupt: true, .. } = answer {
            out.merge(self.input(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false }, now_ms)?);
        }
        Ok(())
    }

    /// Codex no longer waits on request `id` (answered elsewhere, or withdrawn by an interrupt): its card goes.
    fn resolved(&mut self, out: &mut Output, id: &Value) {
        let Some(at) = self.asks.iter().position(|a| &a.wire == id) else { return };
        let asked = self.asks.remove(at);
        out.events.push(ChatEvent::RequestCancelled { request: asked.card.id });
        self.run_after_asks(out);
    }

    /// A Stop refuses every open ask, so Codex hears it before the interrupt.
    fn withdraw_asks(&mut self, out: &mut Output) {
        if self.asks.is_empty() {
            return;
        }
        for asked in std::mem::take(&mut self.asks) {
            out.lines.push(rpc::result(&asked.wire, ask::cancel(&asked)));
            out.events.push(ChatEvent::RequestCancelled { request: asked.card.id });
        }
        self.run_after_asks(out);
    }

    /// The session's own turn ended: an ask of its thread Codex did not resolve is gone with it.
    pub(super) fn drop_turn_asks(&mut self, out: &mut Output) {
        let own = self.thread.clone();
        let (gone, kept) = std::mem::take(&mut self.asks).into_iter().partition(|a: &OpenAsk| a.thread.is_none() || a.thread == own);
        self.asks = kept;
        out.events.extend(gone.into_iter().map(|a: OpenAsk| ChatEvent::RequestCancelled { request: a.card.id }));
    }

    /// Once no card is open, the run goes back to the turn, or to idle when none runs.
    fn run_after_asks(&self, out: &mut Output) {
        if self.asks.is_empty() {
            let run = if self.turn.is_some() { RunState::Running } else { RunState::Idle };
            out.events.push(ChatEvent::Run { run });
        }
    }

    /// `turn/interrupt` for the running turn, once `turn/start` has named it.
    fn interrupt(&mut self, out: &mut Output, thread: &str) {
        let Some(turn) = self.turn.as_mut() else { return };
        match turn.id.clone() {
            Some(id) if !turn.interrupting => {
                turn.interrupting = true;
                self.request(out, "turn/interrupt", json!({"threadId": thread, "turnId": id}), Pending::Interrupt);
            }
            Some(_) => {}
            None => turn.interrupting = true,
        }
    }

    fn activity(&mut self, out: &mut Output, label: Option<&str>, now_ms: i64) {
        let tokens = self.turn.as_ref().map(|t| t.tokens).filter(|t| *t > 0);
        let activity = Activity { label: label.map(str::to_owned), since_ms: label.map(|_| now_ms), tokens, ..Activity::default() };
        out.events.push(ChatEvent::Activity { activity });
    }

    /// Asks Claude for the thread's name from `source`, off the driver's threads.
    fn ask_title(&mut self, out: &mut Output, source: Source) {
        let Some(thread) = self.thread.as_deref() else { return };
        out.title = self.title.ask(source, thread, self.rollout.as_deref());
    }

    /// What the title asked for came to: a name Claude made is set as the thread's own.
    pub fn titled(&mut self, titled: Titled) -> Output {
        let mut out = Output::default();
        if let (Some(name), Some(thread)) = (self.title.answered(titled), self.thread.clone()) {
            self.request(&mut out, "thread/name/set", json!({"threadId": thread, "name": name}), Pending::Name);
        }
        out
    }

    /// The settings are `applied`; reported when they changed.
    fn set(&mut self, out: &mut Output, applied: Applied) {
        if self.settings != applied {
            self.settings = applied;
            out.events.push(ChatEvent::Settings(self.settings.clone()));
        }
    }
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

    fn closing(&mut self) -> Output {
        Translator::closing(self)
    }

    fn closed_clean(&self) -> bool {
        self.queued.closed_clean()
    }

    fn returned_unsettled(&self) -> Vec<PromptId> {
        self.returned_left.clone()
    }

    fn titled(&mut self, titled: Titled, _now_ms: i64) -> Output {
        Translator::titled(self, titled)
    }
}

/// A prompt as `turn/start`'s `input`: its text, then each image as a data URL.
fn input_items(text: &str, images: &[ImageAttachment]) -> Value {
    let mut items: Vec<Value> = Vec::with_capacity(images.len() + 1);
    if !text.is_empty() || images.is_empty() {
        items.push(json!({"type": "text", "text": text}));
    }
    items.extend(images.iter().map(|i| json!({"type": "image", "url": format!("data:{};base64,{}", i.media_type, i.base64)})));
    Value::Array(items)
}

fn stage(prompt: PromptId, stage: PromptStage) -> ChatEvent {
    ChatEvent::Prompt { prompt, stage }
}
