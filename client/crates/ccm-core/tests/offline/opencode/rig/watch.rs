//! What only the moment shows of a chat: whether ccm may do what it does just then, by what the service knows.

use std::collections::BTreeSet;

use ccm_core::service_driver::{Call, Say};
use ccm_domain::backend::chat::{ChatEvent, PromptStage, RunState};

use super::super::model::{From, Service};
use super::Rig;

/// What only the moment shows, kept for the properties.
#[derive(Default)]
pub struct Watch {
    /// Prompts let go of while the service was stopped, which it may start before ccm can take them back.
    pub returned_stopped: Vec<String>,
    /// What went wrong, for the property it belongs to.
    pub wrong: Vec<String>,
    /// Requests the user answered, until the wire said what came of it.
    pub answered: Vec<String>,
    /// The private turn that ran by the last read of the session that the wire heard, by when it began.
    pub(super) private_read: Option<i64>,
    /// The same of a read whose answer is on its way.
    pub(super) reading: Option<Option<i64>>,
    /// How many of those reads under way no prompt waits for any more.
    pub(super) void_reads: usize,
    /// The turns' starts the wire heard of.
    pub(super) started: Vec<String>,
    /// Turns that ended by the wire's word, but for those of a stopped service, and turns it opened.
    ended: usize,
    opened: usize,
    open: bool,
    /// The host closed the chat.
    pub closing: bool,
    /// The user's Stop has not settled.
    pub(super) stopping: bool,
    /// The end it is to show was told.
    told: bool,
    /// Prompts said to go into the turn that runs.
    steering: BTreeSet<String>,
    /// The turn that runs had its first prompt.
    begun: bool,
    /// Calls said to be over.
    over: BTreeSet<String>,
    /// One settled while the service was stopped, and is carried out once it runs again.
    owing: bool,
    /// The wire heard that the service was stopped, and of no stream since.
    pub(super) down: bool,
    /// The interrupts said since, each with how many turns the wire had heard start.
    leaving: Vec<(u64, usize)>,
    /// The service was stopped at some time.
    pub stopped: bool,
    /// Settings the wire refused.
    pub refusals: usize,
    /// The runs of the service the wire heard of, and whether its first call there gave the environment.
    pub ups: Vec<(u32, Option<bool>)>,
}

impl Watch {
    pub(super) fn stop(&mut self) {
        (self.stopping, self.told) = (true, false);
    }

    /// Whether a turn of ours alone started job `id`.
    pub fn jobs_of_ours(&self, service: &Service, id: &str) -> bool {
        service.job_turns.iter().find(|(job, _)| job == id).is_some_and(|(_, turn)| turn.is_none_or(|t| !service.is_shared(t)))
    }
}

impl Rig {
    pub(super) fn notice(&mut self, said: &Say) {
        let Say::Call(call) = said else { return };
        if let Some((_, first @ None)) = self.watch.ups.last_mut() {
            *first = Some(call.path.ends_with("/environment"));
        }
        // A Stop of the user's that has not settled yet is still carried out.
        if self.watch.closing && !self.watch.stopping && !self.watch.owing && call.path.ends_with("/interrupt") {
            self.watch.leaving.push((call.id, self.watch.started.len()));
        }
        // The service may run one of its own beside it by now, which a prompt joins.
        let served = self.service.truth.len() > self.service.before_private;
        if call.path.ends_with("/prompt") && self.service.private.is_some() && self.watch.private_read == self.busy() && !served {
            self.watch.wrong.push(format!("posted {} beside another program's turn", call.path));
        }
    }

    pub(super) fn see(&mut self, event: &ChatEvent) {
        let between =
            matches!(event, ChatEvent::Run { run: RunState::Idle }) || (matches!(event, ChatEvent::Run { .. }) && !self.watch.open);
        if between && !self.watch.steering.is_empty() {
            self.watch.wrong.push(format!("{:?} still go into a turn that is over", self.watch.steering));
        }
        match event {
            ChatEvent::Prompt { prompt, stage } => {
                if *stage == PromptStage::Cancelled && self.watch.down {
                    self.watch.returned_stopped.push(prompt.0.clone());
                }
                if *stage == PromptStage::Started && std::mem::replace(&mut self.watch.begun, true) {
                    self.watch.wrong.push(format!("{prompt:?} started a turn that had started"));
                }
                if *stage == PromptStage::Steering {
                    self.watch.steering.insert(prompt.0.clone());
                } else {
                    self.watch.steering.remove(&prompt.0);
                }
            }
            ChatEvent::Run { run: RunState::Running } if !std::mem::replace(&mut self.watch.open, true) => {
                self.watch.opened += 1;
                let turns = self.service.root().map_or(0, |r| self.service.turns_of(&r).count());
                if self.watch.opened > turns {
                    self.watch.wrong.push("a turn opened that the service never ran".into());
                }
            }
            ChatEvent::Run { run: RunState::Idle } if !self.watch.open => {
                self.watch.owing |= self.watch.stopping && self.watch.down;
                (self.watch.stopping, self.watch.told) = (false, false);
            }
            ChatEvent::Run { run: RunState::Idle } => self.watch.wrong.push("idle in the middle of a turn".into()),
            ChatEvent::TurnEnded { interrupted, local, .. } => {
                if !std::mem::take(&mut self.watch.open) {
                    let stop = *interrupted && self.watch.stopping && !self.watch.told;
                    if !stop && !local {
                        self.watch.wrong.push("a turn ended that never ran".into());
                    }
                } else if !self.watch.down {
                    self.watch.ended += 1;
                    let over = |r: String| self.service.turns_of(&r).filter(|t| t.outcome.is_some()).count();
                    if self.watch.ended > self.service.root().map_or(0, over) {
                        self.watch.wrong.push("a turn ended that still runs".into());
                    }
                }
                (self.watch.told, self.watch.begun) = (true, false);
            }
            ChatEvent::ToolDone { tool_id, .. } if !self.watch.over.insert(tool_id.clone()) => {
                self.watch.wrong.push(format!("{tool_id} ended twice"));
            }
            ChatEvent::Refused { reason, .. } if reason.starts_with("Another OpenCode window") => {
                // What a command or a compaction became may be another client's, and wait for that one's reasons.
                if !self.service.disturbed && self.commands == 0 && !self.compacted() {
                    self.watch.wrong.push(format!("nobody stopped anything: {reason}"));
                }
            }
            ChatEvent::Request { card } => {
                self.cards.insert(card.id.clone(), card.clone());
            }
            ChatEvent::RequestCancelled { request } => {
                let asked = self.service.cards.iter().any(|c| c.id == *request && c.session != "global");
                match self.cards.remove(request) {
                    None => self.watch.wrong.push(format!("{request} was withdrawn without being open")),
                    Some(_) if asked && !self.watch.closing => self.watch.wrong.push(format!("{request} was withdrawn while it is asked")),
                    Some(_) => {}
                }
            }
            ChatEvent::RequestSettled { request, ok, .. } => {
                if *ok {
                    self.cards.remove(request);
                }
                match self.watch.answered.iter().position(|a| a == request) {
                    Some(at) => drop(self.watch.answered.remove(at)),
                    None => self.watch.wrong.push(format!("an answer to {request} settled that nobody gave")),
                }
            }
            _ => {}
        }
    }

    /// Whether `call` reads the root session itself.
    pub(super) fn reads_session(&self, call: &Call) -> bool {
        self.service.root().is_some_and(|r| call.path == format!("/api/session/{r}"))
    }

    /// The Stop takes back every prompt that the reads under way were for.
    pub(super) fn void_reads(&mut self) {
        let reads = |s: &&Say| matches!(s, Say::Call(c) if self.reads_session(c));
        let answered = self.flight.as_ref().is_some_and(|(said, answer)| answer.is_some() && reads(&said));
        let under_way = self.flight.iter().filter(|(_, answer)| answer.is_none()).map(|(said, _)| said);
        let void = under_way.chain(&self.says).filter(reads).count();
        self.watch.void_reads = void;
        self.watch.reading = self.watch.reading.take().filter(|_| !answered);
    }

    /// When the root session's newest turn began.
    pub(super) fn busy(&self) -> Option<i64> {
        self.service.sessions.get(&self.service.root()?).map(|s| s.busy)
    }

    /// Whether ccm may do what `call` does, by what the service knows and what ccm was told.
    pub(super) fn judge(&mut self, call: &Call) {
        if self.commands > 0 {
            // A terminal's prompt sent in the same moment as a command cannot be told from what the command makes.
            return;
        }
        let foreign = |turn: usize| self.service.is_shared(turn);
        if let Some((_, heard)) = self.watch.leaving.iter().find(|(id, _)| *id == call.id) {
            let turn = self.service.root().and_then(|r| self.service.open_turn(&r));
            // One that started since ccm looked is stopped with it: an interrupt names no turn.
            let known = |turn: usize| self.watch.started[..*heard].contains(&self.service.truth[turn].started);
            if turn.is_some_and(|t| known(t) && self.service.truth[t].items.first() == Some(&From::Foreign)) {
                self.watch.wrong.push("closing stopped a terminal's turn".into());
            }
        }
        let card = self.service.cards.iter().find(|c| call.path.contains(&format!("/{}", c.id)));
        if let Some(card) = card.filter(|c| !self.watch.answered.contains(&c.id)) {
            let starter = self.service.starters.iter().find(|(child, _)| *child == card.session).and_then(|(_, turn)| *turn);
            let turn = starter.or_else(|| self.service.open_turn(&card.session));
            // Of forms it may only send back those that no card shows.
            let sure = if card.form { card.body["fields"][0]["type"] == "external" } else { !card.body["save"].is_null() };
            if turn.is_none_or(foreign) || !sure {
                self.watch.wrong.push(format!("ccm answered {} by itself", card.body));
            }
        }
    }

    /// Panics with what went wrong so far.
    pub fn check(&self) {
        assert!(self.watch.wrong.is_empty(), "{:#?}", self.watch.wrong);
    }
}
