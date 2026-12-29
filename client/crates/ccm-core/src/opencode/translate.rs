//! The sans-IO half of OpenCode's driver: what its service says and answers in, chat events and calls out, with no
//! socket, thread or clock. Only events and reads change what it holds; an answer says no more than that a call arrived.

mod asks;
mod calls;
mod family;
mod look;
mod mint;
mod open;
mod output;
mod prompts;
mod settings;
mod stream;
mod sync;
mod turn;
mod who;

use std::collections::BTreeMap;
use std::time::Duration;

use ccm_domain::Provider;
use ccm_domain::backend::chat::{Activity, Applied, ChatEvent, ChatInfo, HostPhase, PromptId, TurnFailure};
use claude_code_manager_core::store::opencode::call::Media;
use serde_json::{Map, Value};

use super::lists::Lists;
use super::{Home, Locator};
use crate::driver::{DriverError, DriverInput, DriverSpec, Placement};
use crate::service_driver::{Heard, Say};
use crate::timing;
use crate::util::str_at;
use crate::wire::{Output, Wire};
use calls::{Calls, Timer};
pub use mint::Mint;

type Out = Output<Say>;

/// What the translator must be told, as it looks nothing up itself.
pub struct Setup {
    pub spec: DriverSpec,
    /// What the session's commands run with.
    pub environment: BTreeMap<String, String>,
    /// The folders ccm reads, and whether a session is in their database.
    pub home: Home,
    pub listed: fn(&Locator) -> bool,
    pub mint: Mint,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Conn {
    /// No event stream. `stopped`: the user stopped the service, which only their next send starts.
    Down {
        stopped: bool,
    },
    Opening,
    Syncing,
    Up,
}

/// When something was, by the event or the row that says so: its time, then its id, which sort as things happened.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Stamp(i64, String);

impl Stamp {
    fn of(created: &Value, id: Option<&str>) -> Stamp {
        let id = id.and_then(|id| id.split_once('_')).map_or("", |(_, id)| id);
        Stamp(created.as_i64().unwrap_or(0), id.to_owned())
    }

    fn event(event: &Value) -> Stamp {
        Stamp::of(&event["created"], str_at(event, "id"))
    }

    fn row(row: &Value) -> Stamp {
        Stamp::of(&row["time"]["created"], str_at(row, "id"))
    }
}

pub struct Translator {
    spec: DriverSpec,
    environment: BTreeMap<String, String>,
    home: Home,
    /// Where the pictures of its calls are.
    media: Media,
    listed: fn(&Locator) -> bool,
    mint: Mint,
    /// OpenCode's id for the session, minted here for a new one.
    session: String,
    /// The folder, as the service writes it in its events.
    folder: String,
    conn: Conn,
    /// Which run of the service the stream is on.
    instance: String,
    /// The session is open: its `Info` went out and it takes prompts.
    opened: bool,
    failed: bool,
    closing: bool,
    calls: Calls,
    opening: open::Opening,
    sync: Option<sync::Sync>,
    look: Option<look::Look>,
    who: Option<who::Who>,
    /// Inputs that wait for the connection, or for a Stop to settle.
    held: Vec<DriverInput>,
    /// Prompts the service has not taken into a turn, oldest first.
    ours: Vec<prompts::Sent>,
    /// What the service's inbox holds, by message.
    inbox: BTreeMap<String, prompts::Item>,
    turn: Option<turn::Turn>,
    stop: Option<turn::Stop>,
    /// A turn whose Stop the host saw settle while the service was stopped; the service will resume it.
    owed: Option<turn::Owed>,
    /// The newest end of a turn known. Nothing older says anything new.
    ended: Stamp,
    /// When the newest turn began that a read of the session showed.
    busy_ms: i64,
    /// When the last resync ended, by our clock: what the service resumes it starts right after its own start.
    synced_ms: i64,
    stream: stream::Stream,
    asks: asks::Asks,
    family: family::Family,
    info: ChatInfo,
    settings: Applied,
    /// The model and effort asked for that no event confirmed yet.
    picked: Option<super::api::ModelRef>,
    lists: Lists,
    rules: Vec<Value>,
    title: Option<String>,
    /// Prompts handed back to the box that the service may still run, by message or, from an earlier host, by `PromptId`.
    returned: BTreeMap<String, PromptId>,
}

impl Translator {
    pub fn new(setup: Setup) -> Translator {
        let Setup { spec, environment, home, listed, mint } = setup;
        let folder = spec.cwd.to_string_lossy().into_owned();
        let session = if spec.resume { spec.session.as_str().to_owned() } else { String::new() };
        let returned = spec.returned.iter().map(|p| (p.0.clone(), p.clone())).collect();
        Translator {
            spec,
            environment,
            media: Media::of(&home),
            home,
            listed,
            mint,
            session,
            folder,
            conn: Conn::Down { stopped: false },
            instance: String::new(),
            opened: false,
            failed: false,
            closing: false,
            calls: Calls::default(),
            opening: open::Opening::default(),
            sync: None,
            look: None,
            who: None,
            held: Vec::new(),
            ours: Vec::new(),
            inbox: BTreeMap::new(),
            turn: None,
            stop: None,
            owed: None,
            ended: Stamp::default(),
            busy_ms: 0,
            synced_ms: 0,
            stream: stream::Stream::default(),
            asks: asks::Asks::default(),
            family: family::Family::default(),
            info: ChatInfo { provider: Provider::OpenCode, ..ChatInfo::default() },
            settings: Applied::default(),
            picked: None,
            lists: Lists::default(),
            rules: Vec::new(),
            title: None,
            returned,
        }
    }

    /// One event of the service's, of any session.
    fn event(&mut self, out: &mut Out, event: &Value, now: i64) {
        let kind = str_at(event, "type").unwrap_or_default();
        let data = &event["data"];
        match kind {
            "permission.asked" if !self.is_old(event, data) => return self.asked(out, data),
            "form.created" if !self.is_old(event, &data["form"]) => return self.form_created(out, event),
            "permission.asked" | "form.created" => return,
            "permission.replied" => return self.card_gone(out, str_at(data, "requestID").unwrap_or_default()),
            "form.replied" | "form.cancelled" => return self.card_gone(out, str_at(data, "id").unwrap_or_default()),
            "experimental.job.updated" => return self.job_updated(out, &data["info"], now),
            "session.created" => return self.session_created(event),
            "agent.updated" | "model.updated" | "provider.updated" | "command.updated" | "skill.updated" => {
                return self.list_updated(out, kind, event);
            }
            _ => {}
        }
        let session = str_at(data, "sessionID").unwrap_or_default();
        let Some(kind) = kind.strip_prefix("session.") else { return };
        if session != self.session {
            return self.child_event(out, session, kind, data);
        }
        match kind {
            "deleted" => return self.gone(out),
            "renamed" => return self.named(out, str_at(data, "title")),
            "model.selected" => return self.model_selected(out, &data["model"]),
            "agent.selected" => return self.agent_selected(out, str_at(data, "agent").unwrap_or_default()),
            "permissions" => return self.rules = data["permissions"].as_array().cloned().unwrap_or_default(),
            "inbox.enqueued" => return self.enqueued(out, data, now),
            "inbox.cancelled" => return self.inbox_cancelled(out, str_at(data, "inboxID").unwrap_or_default(), now),
            _ => {}
        }
        // All that is left is a turn's, and a turn that a read already saw end is heard of to its end afterwards.
        let stamp = Stamp::event(event);
        if stamp <= self.ended {
            return;
        }
        match kind {
            "execution.started" => self.started(out, stamp, now),
            "execution.succeeded" => self.over(out, stamp, turn::Outcome::Succeeded, now),
            "execution.failed" => self.over(out, stamp, turn::Outcome::Failed(data["error"].clone()), now),
            // The service goes down, and its next run resumes the turn.
            "execution.interrupted" if str_at(data, "reason") == Some("shutdown") => self.paused(out, now),
            "execution.interrupted" => self.over(out, stamp, turn::Outcome::Interrupted, now),
            "inbox.delivered" => self.delivered(out, str_at(data, "inboxID").unwrap_or_default(), stamp, now),
            _ if self.turn.is_some() => self.turn_event(out, kind, data, now),
            "tool.progress" | "tool.success" => self.jobs_started(out, None, &data["metadata"]),
            _ => {}
        }
    }

    /// Whether what the session asked in `event` was asked in a turn that is known to be over.
    fn is_old(&self, event: &Value, ask: &Value) -> bool {
        str_at(ask, "sessionID") == Some(&self.session) && Stamp::event(event) <= self.ended
    }

    /// The session cannot be opened, or is no more: the transport ends.
    fn fail(&mut self, out: &mut Out, why: String) {
        let failure = TurnFailure {
            kind: TurnFailure::SESSION_START.into(),
            status: None,
            message: why,
            resets_at: None,
            action_url: None,
            prompts: Vec::new(),
            texts: Vec::new(),
            stop_reason: None,
            limit: None,
        };
        out.events.push(ChatEvent::Failure { failure });
        out.fail_start = true;
        self.failed = true;
    }

    fn gone(&mut self, out: &mut Out) {
        self.fail(out, super::GONE.to_owned());
    }

    fn activity(&mut self, out: &mut Out, label: Option<&str>, now: i64) {
        let tokens = self.turn.as_ref().map(|t| t.tokens).filter(|t| *t > 0);
        let activity = Activity { label: label.map(str::to_owned), since_ms: label.map(|_| now), tokens, ..Activity::default() };
        out.events.push(ChatEvent::Activity { activity });
    }

    /// Whether `input` has to wait. A prompt sent while a Stop settles would be stopped with the turn.
    fn waits(&self, input: &DriverInput) -> bool {
        let stopping = self.stop.is_some() || self.owed.is_some();
        self.conn != Conn::Up || (stopping && matches!(input, DriverInput::Prompt { .. }))
    }

    /// Takes the inputs that waited, in order, as far as they still need not.
    fn drain(&mut self, out: &mut Out, now: i64) {
        for input in std::mem::take(&mut self.held) {
            if self.waits(&input) {
                self.held.push(input);
                continue;
            }
            let card = if let DriverInput::Answer { card, .. } = &input { Some(card.id.clone()) } else { None };
            let Err(err) = self.take(out, input, now) else { continue };
            out.events.push(match card {
                Some(request) => asks::too_late(request),
                None => ChatEvent::Refused { what: "held input".into(), reason: err.to_string() },
            });
        }
    }

    fn take(&mut self, out: &mut Out, input: DriverInput, now: i64) -> Result<(), DriverError> {
        match input {
            DriverInput::Prompt { place: Placement::Queue, .. } | DriverInput::Withdraw { .. } => {
                Err(DriverError::Unsupported("a queue of OpenCode's own: the client holds queued prompts".into()))
            }
            DriverInput::Prompt { prompt, text, images, .. } => {
                self.send(out, prompt, text, images, now);
                Ok(())
            }
            DriverInput::Interrupt { .. } => {
                self.interrupt(out, now);
                Ok(())
            }
            DriverInput::Answer { card, answer } => self.answer(out, &card, &answer),
            DriverInput::SetModel { model } => self.set_model(out, model.as_deref()),
            DriverInput::SetEffort { effort } => self.set_effort(out, effort.as_deref()),
            DriverInput::SetMode { mode } => self.set_agent(out, &mode),
            DriverInput::SetUltracode { .. } => Err(DriverError::Unsupported("ultracode: Claude only".into())),
            DriverInput::SetFast { .. } => Err(DriverError::Unsupported("fast mode: Codex only".into())),
            DriverInput::StopTask { task } => {
                self.stop_task(out, &task);
                Ok(())
            }
        }
    }

    /// The session's commands know which session they run in, whatever the daemon's own environment says.
    fn variables(&self) -> Map<String, Value> {
        let own = ("CCM_SESSION_ID".to_owned(), self.session.clone());
        self.environment.clone().into_iter().chain([own]).map(|(k, v)| (k, Value::String(v))).collect()
    }
}

impl Wire for Translator {
    type Say = Say;
    type Heard = Heard;

    fn start(&mut self) -> Out {
        Out { events: vec![ChatEvent::Phase { phase: HostPhase::Starting }], ..Out::default() }
    }

    fn hear(&mut self, heard: &Heard, now_ms: i64) -> Out {
        let mut out = Out::default();
        if self.failed {
            return out;
        }
        match heard {
            Heard::Up { instance, version } => self.up(&mut out, instance, version, now_ms),
            Heard::Down { stopped } => self.down(&mut out, *stopped, now_ms),
            Heard::Event(event) => self.heard(&mut out, event, now_ms),
            Heard::Reply { id, status, body } => self.replied(&mut out, *id, *status, body, now_ms),
            Heard::Holders { id, programs } => self.holders(&mut out, *id, programs, now_ms),
        }
        self.rest(&mut out, now_ms);
        out
    }

    fn input(&mut self, input: DriverInput, now_ms: i64) -> Result<Out, DriverError> {
        let mut out = Out::default();
        match input {
            // A Stop overtakes what waits, which it is there to stop too.
            DriverInput::Interrupt { .. } => self.take(&mut out, input, now_ms)?,
            input if self.waits(&input) => {
                if matches!(input, DriverInput::Prompt { .. }) {
                    out.merge(self.wake());
                }
                self.held.push(input);
            }
            input => self.take(&mut out, input, now_ms)?,
        }
        self.rest(&mut out, now_ms);
        Ok(out)
    }

    /// Also before it is known that somebody stopped the service: the transport remembers it until then. The first start
    /// waits for no send.
    fn wake(&mut self) -> Out {
        let lost = matches!(self.conn, Conn::Down { .. }) && !self.instance.is_empty();
        Out { lines: if lost { vec![Say::Start] } else { Vec::new() }, ..Out::default() }
    }

    fn live(&self) -> bool {
        self.opened
    }

    fn in_turn(&self) -> bool {
        self.turn.is_some()
    }

    fn closing(&mut self) -> Out {
        let mut out = Out::default();
        self.closing = true;
        self.held.clear();
        if self.conn == Conn::Up {
            self.leave(&mut out);
        }
        out
    }

    fn closed_clean(&self) -> bool {
        self.left()
    }

    /// No time for a service that is not there to answer.
    fn close_flush(&self) -> Duration {
        if matches!(self.conn, Conn::Down { .. } | Conn::Opening) { Duration::ZERO } else { timing::OPENCODE_CLOSE }
    }

    fn returned_unsettled(&self) -> Vec<PromptId> {
        self.returned.values().cloned().collect()
    }

    fn due(&self) -> Option<i64> {
        self.calls.due()
    }

    fn tick(&mut self, now_ms: i64) -> Out {
        let mut out = Out::default();
        for timer in self.calls.rung(now_ms) {
            match timer {
                Timer::Plugins => self.ask_plugins(&mut out),
                Timer::Again => self.say_again(&mut out, now_ms),
                Timer::Look => self.look(&mut out, now_ms),
                Timer::Active => self.ask_active(&mut out),
                Timer::Command => self.command_ran(&mut out, now_ms),
                Timer::Output => self.read_output(&mut out),
                Timer::Woken => self.tell_jobs(&mut out),
            }
        }
        self.rest(&mut out, now_ms);
        out
    }
}
