//! One session as the daemon sees it: its state (the spec's statechart), what its last turn came to, its open cards and
//! notes, and the clocks `wait` and the reaper read. It changes only through `Fact`s the host reported and the verbs
//! the machine runs, each at a `now` its caller read from the injected clock.

use ccm_domain::backend::chat::{AsyncQuestion, BackgroundTask, ModelChoice, SendMode};
use ccm_domain::backend::request::RequestCard;
use ccm_domain::session::Provider;

use super::Millis;
use crate::protocol::{SendAction, State, WatchKind};

/// What a session's host reported, already reduced from ccm-core's `ChatEvent`s.
#[derive(Clone, Debug, PartialEq)]
pub enum Fact {
    /// The CLI's first `Info`: the handshake. `native` is the id it gave the session; `models` its catalog.
    Info {
        native: Option<String>,
        models: Vec<ModelChoice>,
    },
    /// What the session runs on now, whoever chose it.
    Settings {
        model: Option<String>,
        effort: Option<String>,
    },
    /// A turn is running.
    Running,
    TurnEnded {
        ok: bool,
        interrupted: bool,
        text: Option<String>,
    },
    Failure {
        message: String,
    },
    Card(RequestCard),
    /// The CLI took the card's answer, or withdrew the card.
    CardGone {
        request: String,
    },
    /// The card's answer never went through: it asks again.
    AnswerFailed {
        request: String,
    },
    Note {
        text: String,
        questions: Vec<AsyncQuestion>,
    },
    /// Commands still running past the turn (Claude's background tasks, Agy's detached work).
    Background(u32),
    /// Those of them that the CLI can stop one by one (`stoppable`).
    Tasks(Vec<String>),
    /// Prompts sent mid-turn that the CLI holds for a later turn (ccm-core's withdrawable list).
    Waiting(u32),
    /// What the turn is doing now (`thinking`, `tool:Bash`).
    Step(Option<String>),
    Tool {
        name: String,
    },
    /// Any other stream event: the wire is not quiet.
    Wire,
    /// The CLI exited; `closed` when the daemon ended it.
    Exit {
        closed: bool,
        at_start: bool,
        why: Option<String>,
    },
}

/// What the last turn or host came to, which `wait` reports once the session is quiet.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Outcome {
    #[default]
    None,
    Done,
    Failed(String),
    /// The CLI died (a crash, a failed start, or a daemon restart that found the turn running).
    HostDied(String),
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Note {
    pub text: String,
    pub questions: Vec<AsyncQuestion>,
    /// A `wait` reported it already: it wakes once.
    pub delivered: bool,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Session {
    pub id: String,
    pub shim_pid: Option<u32>,
    pub pgid: Option<i32>,
    pub provider: Provider,
    pub cwd: String,
    /// What was last asked for here, or, on OpenCode, what the session last said it runs on (`says_settings`).
    pub model: Option<String>,
    pub effort: Option<String>,
    /// They are a fork's source's, which its first prompt starts it on, on OpenCode too.
    #[serde(default)]
    pub(super) seeded: bool,
    /// The models (and their efforts) the CLI last listed, which a `send --model`/`--effort` is held to.
    #[serde(skip)]
    pub models: Vec<ModelChoice>,
    #[serde(default)]
    pub automation: Option<crate::protocol::Attempt>,
    #[serde(default)]
    pub interrupted: bool,
    pub parent: Option<String>,
    pub state: State,
    // Recovery is always cold for admission, even when ls must report an interrupted or failed turn.
    pub(super) recovered_failure: bool,
    /// When `state` last changed.
    pub since: Millis,
    /// When the current host was asked for: a CLI numbers its requests afresh each start (`1`, `2`, …), so an id is
    /// qualified by it (`request_id`) and one from an earlier host reads as stale.
    pub started: Millis,
    pub outcome: Outcome,
    pub failure: Option<String>,
    /// Every card the CLI is parked on, oldest first after any whose answer failed: a subagent's ask can open beside
    /// the main one.
    #[serde(skip)]
    pub cards: Vec<RequestCard>,
    /// Cards whose answer the host has not settled yet: they ask nothing, unless it fails.
    #[serde(skip)]
    pub(super) answered: Vec<RequestCard>,
    /// This turn's async notes, repeated in its final report.
    pub notes: Vec<Note>,
    pub background: u32,
    /// What of `background` a `stop` between turns can end.
    #[serde(skip)]
    pub tasks: Vec<String>,
    /// Prompts waiting to start a turn of their own: the turn that just ended is not the one a `send` asked about.
    pub waiting: u32,
    pub step: Option<String>,
    pub open_tool: Option<String>,
    /// The last meaningful driver event of the running turn.
    pub last_wire: Millis,
    /// When a quiet warning last went out: the next one is a whole quiet interval later.
    pub quiet_alerted: Option<Millis>,
    /// `stop` was asked: past this the host is ended if what it was to stop still runs.
    pub stop_deadline: Option<Millis>,
    /// That is background work, and the turn its end wakes.
    #[serde(default)]
    pub(super) stops_work: bool,
    /// The daemon is ending the host (close, the idle TTL, a stop's escalation).
    pub closing: bool,
}

/// A change worth a `watch` line and a journal entry.
pub type Said = (WatchKind, String);

impl Session {
    pub fn new(id: String, provider: Provider, cwd: String, now: Millis) -> Session {
        Session {
            id,
            shim_pid: None,
            pgid: None,
            provider,
            cwd,
            model: None,
            effort: None,
            seeded: false,
            models: Vec::new(),
            automation: None,
            interrupted: false,
            parent: None,
            state: State::Cold,
            recovered_failure: false,
            since: now,
            started: now,
            outcome: Outcome::None,
            failure: None,
            cards: Vec::new(),
            answered: Vec::new(),
            notes: Vec::new(),
            background: 0,
            tasks: Vec::new(),
            waiting: 0,
            step: None,
            open_tool: None,
            last_wire: now,
            quiet_alerted: None,
            stop_deadline: None,
            stops_work: false,
            closing: false,
        }
    }

    pub fn set(&mut self, state: State, now: Millis, said: &mut Vec<Said>) {
        if self.state != state {
            self.recovered_failure = false;
            self.state = state;
            self.since = now;
            said.push((WatchKind::State, state_name(state).to_owned()));
        }
        let stopping = match state {
            State::Running | State::AwaitingInput => true,
            State::BackgroundWork => self.stops_work,
            State::Starting | State::Idle | State::Failed | State::Cold => false,
        };
        if !stopping {
            (self.stop_deadline, self.stops_work) = (None, false);
        }
    }

    /// Stops the work that ran on past the last turn, where the CLI can stop it: what to stop, none while a turn runs.
    pub(super) fn stop_work(&mut self, deadline: Millis) -> Vec<String> {
        let work = if self.outcome == Outcome::None {
            Vec::new()
        } else {
            self.tasks.clone()
        };
        if !work.is_empty() {
            (self.stop_deadline, self.stops_work) = (Some(deadline), true);
        }
        work
    }

    /// Whether a turn that begins now is one that stopped work wakes, which was not asked for either.
    pub(super) fn woken_by_stop(&self) -> bool {
        self.stops_work && self.outcome != Outcome::None
    }

    /// Whether what a client asks it to run on holds already. OpenCode keeps a session's settings itself and may refuse
    /// a start over them, so with no host they hold only once the session says so.
    pub(super) fn takes_settings(&self) -> bool {
        self.provider != Provider::OpenCode || self.warm()
    }

    /// Whether what its host says it runs on is the session's own word, as OpenCode's is, since a terminal changes it
    /// too. A start repeats what it was asked for before the session is open.
    pub(super) fn says_settings(&self) -> bool {
        self.provider == Provider::OpenCode && self.warm() && self.state != State::Starting
    }

    /// A prompt is on its way: a cold session starts its CLI, any other runs (or keeps running) a turn. Answers what
    /// the CLI does with it.
    pub fn send(&mut self, mode: SendMode, now: Millis, said: &mut Vec<Said>) -> SendAction {
        let cold = !self.warm();
        // A detached card can keep a warm host awaiting input between turns.
        let mid_turn = !cold && self.outcome == Outcome::None;
        let action = match (cold, mid_turn, mode) {
            (true, ..) => SendAction::Resumed,
            (_, false, ..) => SendAction::Started,
            (_, true, SendMode::Steer) => SendAction::Steered,
            (_, true, SendMode::Interrupt) => SendAction::Interrupted,
            (_, true, SendMode::Queue) => SendAction::Queued,
        };
        if cold {
            self.started = now;
        }
        if !mid_turn {
            self.begin_turn(now);
            self.stop_deadline = None;
        }
        // Nothing this prompt starts was stopped.
        self.stops_work = false;
        let next = if cold {
            State::Starting
        } else if mid_turn || self.state == State::AwaitingInput {
            self.state
        } else {
            State::Running
        };
        self.closing = false;
        self.set(next, now, said);
        action
    }

    fn begin_turn(&mut self, now: Millis) {
        self.interrupted = false;
        self.outcome = Outcome::None;
        self.failure = None;
        self.notes.clear();
        self.last_wire = now;
        self.quiet_alerted = None;
    }

    /// Applies one host fact.
    pub fn apply(&mut self, fact: Fact, now: Millis, said: &mut Vec<Said>) {
        if !matches!(
            fact,
            Fact::Exit { .. }
                | Fact::Background(_)
                | Fact::Tasks(_)
                | Fact::Waiting(_)
                | Fact::Settings { .. }
        ) {
            self.last_wire = now;
        }
        match fact {
            Fact::Info { .. } | Fact::Wire => {
                if self.state == State::Starting {
                    self.set(State::Running, now, said);
                }
            }
            Fact::Settings { model, effort } => {
                if self.says_settings() {
                    (self.model, self.effort) = (model, effort);
                }
            }
            Fact::Running => {
                if self.state != State::Cold {
                    if self.outcome != Outcome::None {
                        self.begin_turn(now);
                    }
                    self.set(self.turn_state(), now, said);
                }
            }
            Fact::TurnEnded {
                ok,
                interrupted,
                text,
            } => self.turn_ended(ok, interrupted, text, now, said),
            Fact::Failure { message } => self.failure = Some(message),
            Fact::Card(card) => {
                if self.answered.iter().any(|c| c.id == card.id) {
                    return;
                }
                said.push((WatchKind::Card, card_line(&card)));
                if !self.cards.iter().any(|c| c.id == card.id) {
                    self.cards.push(card);
                }
                self.set(State::AwaitingInput, now, said);
            }
            Fact::CardGone { request } => {
                self.answered.retain(|c| c.id != request);
                self.cards.retain(|c| c.id != request);
                self.card_left(now, said);
            }
            Fact::AnswerFailed { request } => {
                if let Some(at) = self.answered.iter().position(|c| c.id == request) {
                    let card = self.answered.remove(at);
                    said.push((WatchKind::Card, card_line(&card)));
                    self.cards.insert(0, card);
                    self.set(State::AwaitingInput, now, said);
                }
            }
            Fact::Note { text, questions } => {
                said.push((WatchKind::Note, text.clone()));
                self.notes.push(Note {
                    text,
                    questions,
                    delivered: false,
                });
            }
            Fact::Background(count) => self.set_background(count, now, said),
            Fact::Tasks(tasks) => self.tasks = tasks,
            Fact::Waiting(count) => self.waiting = count,
            Fact::Step(label) => {
                if label != self.step {
                    said.extend(label.clone().map(|l| (WatchKind::Step, l)));
                    self.step = label;
                }
            }
            Fact::Tool { name } => {
                said.push((WatchKind::Tool, name.clone()));
                self.open_tool = Some(name);
            }
            Fact::Exit {
                closed,
                at_start,
                why,
            } => self.exited(closed, at_start, why, now, said),
        }
    }

    /// An answer to the card with the CLI's own id `request` is on its way: it asks nothing from here on, so a `wait`
    /// right after an `answer` never reports it.
    pub(super) fn answer(&mut self, request: &str, now: Millis, said: &mut Vec<Said>) {
        if let Some(at) = self.cards.iter().position(|c| c.id == request) {
            self.answered.push(self.cards.remove(at));
            self.last_wire = now;
            self.card_left(now, said);
        }
    }

    /// Whether a card is open or its answer still on its way, which keeps the host from an idle close.
    pub(super) fn holds_card(&self) -> bool {
        !self.cards.is_empty() || !self.answered.is_empty()
    }

    fn card_left(&mut self, now: Millis, said: &mut Vec<Said>) {
        if self.cards.is_empty() && self.state == State::AwaitingInput {
            // Agy can cancel the card on interrupt without clearing its detached work count.
            if self.stop_deadline.is_some() && !self.stops_work && self.outcome != Outcome::None {
                self.background = 0;
            }
            self.set(self.turn_state(), now, said);
        }
    }

    fn turn_ended(
        &mut self,
        ok: bool,
        interrupted: bool,
        text: Option<String>,
        now: Millis,
        said: &mut Vec<Said>,
    ) {
        if let Some(text) = text.filter(|t| !t.trim().is_empty()) {
            said.push((WatchKind::Reply, text));
        }
        self.cards.retain(|card| card.detached);
        self.answered.retain(|card| card.detached);
        self.open_tool = None;
        self.step = None;
        self.quiet_alerted = None;
        self.interrupted = interrupted;
        self.outcome = if !ok && !interrupted {
            let why = self
                .failure
                .take()
                .unwrap_or_else(|| "the turn failed".to_owned());
            Outcome::Failed(why)
        } else {
            Outcome::Done
        };
        self.set(self.turn_state(), now, said);
    }

    // A detached card takes priority over both a running turn and its settled outcome.
    pub(super) fn turn_state(&self) -> State {
        if !self.cards.is_empty() {
            return State::AwaitingInput;
        }
        match self.outcome {
            Outcome::None => State::Running,
            _ if self.background > 0 => State::BackgroundWork,
            Outcome::Done => State::Idle,
            Outcome::Failed(_) | Outcome::HostDied(_) => State::Failed,
        }
    }

    pub(super) fn set_background(&mut self, count: u32, now: Millis, said: &mut Vec<Said>) {
        if !self.warm() {
            return;
        }
        self.background = count;
        if matches!(
            self.state,
            State::Idle | State::BackgroundWork | State::Failed
        ) {
            self.set(self.turn_state(), now, said);
        }
    }

    fn exited(
        &mut self,
        closed: bool,
        at_start: bool,
        why: Option<String>,
        now: Millis,
        said: &mut Vec<Said>,
    ) {
        self.shim_pid = None;
        self.pgid = None;
        let was = self.state;
        self.cards.clear();
        self.answered.clear();
        (self.background, self.step, self.open_tool, self.closing) = (0, None, None, false);
        self.tasks.clear();
        // Only an open turn can contribute a pending failure to the exit reason.
        let failure = self
            .failure
            .as_ref()
            .filter(|_| self.outcome == Outcome::None);
        let mut why = match (failure, why) {
            (Some(failure), Some(why)) => format!("{failure}; {why}"),
            (Some(failure), None) => failure.clone(),
            (None, why) => why.unwrap_or_else(|| "the CLI exited".to_owned()),
        };
        if !closed && self.waiting > 0 {
            why.push_str(&format!(
                "; {} queued prompt(s) never ran: send them again",
                self.waiting
            ));
        }
        self.waiting = 0;
        if was == State::Starting && (at_start || !closed) {
            self.outcome = Outcome::HostDied(format!("the CLI did not start: {why}"));
        } else if !closed {
            self.outcome = Outcome::HostDied(why);
            return self.set(State::Failed, now, said);
        } else if self.outcome == Outcome::None
            && matches!(was, State::Running | State::AwaitingInput)
        {
            // Closing interrupts an open turn, but a detached card can outlive its turn.
            self.outcome = Outcome::Done;
        }
        self.set(State::Cold, now, said);
    }

    /// The id `wait` names `card` by and `answer` takes: its CLI's own, qualified by this host's start.
    pub fn request_id(&self, card: &RequestCard) -> String {
        format!("{:x}-{}", self.started, card.id)
    }

    /// When an idle host is reaped: `Idle` and `Failed` hosts after the TTL; background work, a turn or a card never.
    pub fn reap_at(&self, ttl: Millis) -> Option<Millis> {
        (self.shim_pid.is_none()
            && matches!(self.state, State::Idle | State::Failed)
            && !self.closing
            && self.warm())
        .then(|| self.since.saturating_add(ttl))
    }

    /// Whether a CLI runs for it: a `Failed` session whose CLI crashed is cold all the same.
    pub fn warm(&self) -> bool {
        self.state.warm()
            && !matches!(self.outcome, Outcome::HostDied(_) if self.state == State::Failed)
    }

    /// The silence a quiet wake reports, once `quiet` has passed since the wire or the last warning spoke.
    pub fn quiet_at(&self, quiet: Millis) -> Option<Millis> {
        (self.state == State::Running).then(|| {
            self.last_wire
                .max(self.quiet_alerted.unwrap_or(0))
                .saturating_add(quiet)
        })
    }
}

/// The ids of the `tasks` that their CLI can stop one by one.
pub fn stoppable(tasks: &[BackgroundTask]) -> Vec<String> {
    tasks
        .iter()
        .filter(|t| t.can_stop)
        .map(|t| t.id.clone())
        .collect()
}

pub fn state_name(state: State) -> &'static str {
    match state {
        State::AwaitingInput => "awaiting input",
        State::Failed => "failed",
        State::Starting => "starting",
        State::Running => "running",
        State::BackgroundWork => "background work",
        State::Idle => "idle",
        State::Cold => "cold",
    }
}

fn card_line(card: &RequestCard) -> String {
    use ccm_domain::backend::request::RequestBody;
    match &card.body {
        RequestBody::Questions { questions } => questions
            .iter()
            .map(|q| q.text.as_str())
            .collect::<Vec<_>>()
            .join(" · "),
        RequestBody::Permission(p) => format!("{}: {}", p.tool, p.summary),
    }
}
