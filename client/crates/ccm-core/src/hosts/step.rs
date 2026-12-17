//! One pass under the hosts' lock: a driver event or a command runs through the machines, and the events, the drivers
//! to end and the prompts to keep on disk are collected for after it.

use std::sync::Arc;

use ccm_domain::Event;
use ccm_domain::backend::SessionActivity;
use ccm_domain::backend::chat::{ChatEnvelope, ChatEvent, PromptId, PromptStage, ReturnedPrompt, RunState};
use ccm_domain::backend::request::{RequestAnswer, RequestCard};
use ccm_domain::machines::focus::{RouterEffect, RouterInput};
use ccm_domain::machines::queue::{QueueEffect, QueueInput};
use ccm_domain::machines::request::{LockEffect, LockInput};
use ccm_domain::session::{Provider, SessionId};
use ccm_domain::usage::UsageUpdate;

use super::{Inner, State};
use crate::driver::{ChatDriver, DriverError, DriverInput, DriverSpec};
use crate::persist::Unread;
use crate::util::now_ms;

pub(super) struct Step<'a> {
    pub(super) inner: &'a Arc<Inner>,
    pub(super) st: &'a mut State,
    out: Vec<Event>,
    closing: Vec<Arc<dyn ChatDriver>>,
    /// The CLIs to ask what they offer once the lock is released.
    pub(super) probing: Vec<(Provider, DriverSpec)>,
    keep: Vec<Unread>,
    /// Prompts handed back to a box this pass, noted once it ends.
    pub(super) given_back: Vec<(SessionId, Vec<PromptId>)>,
    /// Handed-back prompts an ended host made sure of, forgotten once the pass ends.
    settled: Vec<(SessionId, Vec<PromptId>)>,
    /// A provider's info changed: the cache is saved once the pass ends.
    pub(super) infos_changed: bool,
}

/// What a pass leaves to do once the lock is released: drivers to end, CLIs to ask what they offer.
pub(super) struct After {
    pub(super) closing: Vec<Arc<dyn ChatDriver>>,
    pub(super) probing: Vec<(Provider, DriverSpec)>,
}

impl<'a> Step<'a> {
    pub(super) fn new(inner: &'a Arc<Inner>, st: &'a mut State) -> Step<'a> {
        Step {
            inner,
            st,
            out: Vec::new(),
            closing: Vec::new(),
            probing: Vec::new(),
            keep: Vec::new(),
            given_back: Vec::new(),
            settled: Vec::new(),
            infos_changed: false,
        }
    }

    /// Keeps the prompts no window could take (before they leave `pending.json`, so a crash between the two writes
    /// hands one back twice rather than never), writes the pending prompts and the provider infos that changed, sends
    /// `Activity` if it changed, and hands back the events to send and what to do off the lock.
    pub(super) fn finish(mut self) -> (Vec<Event>, After) {
        let keep = std::mem::take(&mut self.keep);
        if !keep.is_empty()
            && let Err(err) = self.inner.stores.returned.keep(keep)
        {
            self.emit(Event::Failed { what: "keep returned prompts".into(), error: err.to_string() });
        }
        let given = std::mem::take(&mut self.given_back);
        if !given.is_empty()
            && let Err(err) = self.inner.stores.returned.give_back(given)
        {
            self.emit(Event::Failed { what: "note returned prompts".into(), error: err.to_string() });
        }
        for (session, prompts) in std::mem::take(&mut self.settled) {
            if let Err(err) = self.inner.stores.returned.forget_given_back(&session, &prompts) {
                self.emit(Event::Failed { what: "forget returned prompts".into(), error: err.to_string() });
            }
        }
        self.sync_pending();
        self.st.owners.retain(|session, owners| {
            let Some(s) = self.st.sessions.get(session) else { return false };
            owners.retain(|prompt, _| s.pended.contains(prompt));
            !owners.is_empty()
        });
        self.sync_withdrawable();
        self.save_infos();
        self.activity();
        (self.out, After { closing: self.closing, probing: self.probing })
    }

    pub(super) fn emit(&mut self, event: Event) {
        self.out.push(event);
    }

    /// Sends an event the client authors about `session`, numbered after the host's own.
    pub(super) fn note(&mut self, session: &SessionId, event: ChatEvent) {
        let envelope = self.st.registry.note(session, event);
        self.emit(Event::Chat(envelope));
    }

    pub(super) fn refuse(&mut self, session: &SessionId, what: &str, reason: impl Into<String>) {
        self.note(session, ChatEvent::Refused { what: what.into(), reason: reason.into() });
    }

    /// Hands a driver over to be ended once the lock is released.
    pub(super) fn end_later(&mut self, driver: Arc<dyn ChatDriver>) {
        self.closing.push(driver);
    }

    /// A driver of generation `host` reported `event`.
    pub(super) fn driver_event(&mut self, host: u64, event: ChatEvent) {
        let Some(session) = self.st.generations.get(&host).cloned() else { return };
        if let ChatEvent::Usage { usage } = event {
            // The account's, not the session's: it takes no number in the session's stream.
            let provider = self.st.sessions.get(&session).map_or(Provider::Codex, |s| s.provider);
            return self.emit(Event::Usage { provider, update: UsageUpdate::Heard { usage } });
        }
        self.observe(&session, host, event);
    }

    /// Numbers a driver event of `host` and runs every envelope it gives through the machines.
    pub(super) fn observe(&mut self, session: &SessionId, host: u64, event: ChatEvent) {
        for envelope in self.st.registry.observe(session, host, event) {
            self.apply(envelope);
        }
    }

    fn apply(&mut self, mut envelope: ChatEnvelope) {
        let session = envelope.session.clone();
        // Before `author` lends an empty report the known models: only a list the CLI gave is this run's own.
        let listed = matches!(&envelope.event, ChatEvent::Info { info } if !info.models.is_empty());
        let row = self.author(&session, &mut envelope.event);
        let (host, event) = (envelope.host, envelope.event.clone());
        self.emit(Event::Chat(envelope));
        self.machines(&session, &event, listed);
        if let Some(row) = row {
            self.note(&session, row);
        }
        match event {
            ChatEvent::Exit { .. } => self.exited(&session, host),
            ChatEvent::Info { info } => {
                if let Some(to) = info.session.filter(|to| to != &session) {
                    self.rekey(&session, &to, host);
                }
            }
            _ => {}
        }
    }

    /// Runs one host event through the session's machines and carries out what they decide; `listed` says an `Info`'s
    /// models are the ones its CLI listed.
    fn machines(&mut self, session: &SessionId, event: &ChatEvent, listed: bool) {
        if let ChatEvent::Info { info } = event {
            self.cache_info(info, listed);
        }
        let Some(s) = self.st.sessions.get_mut(session) else { return };
        s.live.apply(event);
        let lock = match event {
            ChatEvent::Info { info } => {
                s.info = Some(info.clone());
                None
            }
            ChatEvent::Settings(applied) => {
                // The CLI's word on ultracode (a typed `/effort ultracode off`) is what the next start restores.
                if let Some(on) = applied.ultracode {
                    s.wants.ultracode = Some(on);
                }
                s.settings = applied.clone();
                None
            }
            ChatEvent::Run { run } => {
                if *run == RunState::Running && s.run == RunState::Idle {
                    (s.failure, s.exit, s.returned) = (None, None, 0);
                }
                s.run = *run;
                None
            }
            ChatEvent::Activity { activity } => {
                s.activity = activity.clone();
                None
            }
            ChatEvent::Failure { failure } => {
                s.failure = Some(failure.clone());
                None
            }
            ChatEvent::TurnEnded { .. } | ChatEvent::Detached { active: false } => {
                s.end_turn();
                None
            }
            ChatEvent::PromptSettled { prompt, uuid } => {
                s.named.push((prompt.clone(), uuid.clone()));
                None
            }
            ChatEvent::Request { card } => Some(LockInput::Arrived(card.clone())),
            ChatEvent::RequestCancelled { request } => Some(LockInput::Cancelled { request: request.clone() }),
            ChatEvent::RequestSettled { request, ok, error } => {
                Some(LockInput::Settled { request: request.clone(), ok: *ok, error: error.clone() })
            }
            ChatEvent::Exit { exit } => {
                s.exit = Some(exit.clone());
                Some(LockInput::HostExited)
            }
            _ => None,
        };
        let lock = lock.map(|input| s.lock.step(input).effects).unwrap_or_default();
        let queue = s.queue.apply(QueueInput::Event(event.clone()), now_ms());
        if matches!(event, ChatEvent::Exit { .. }) {
            let back = queue.iter().map(|e| if let QueueEffect::ReturnToComposer { returned, .. } = e { returned.len() } else { 0 });
            s.returned = u32::try_from(back.sum::<usize>()).unwrap_or(u32::MAX);
        }
        self.lock_effects(session, lock);
        self.queue_effects(session, queue);
    }

    /// Carries out the queue's decisions, in order.
    pub(super) fn queue_effects(&mut self, session: &SessionId, effects: Vec<QueueEffect>) {
        for effect in effects {
            match effect {
                QueueEffect::Write { prompt, text, images, place } => {
                    self.input(session, "send", DriverInput::Prompt { prompt, text, images, place })
                }
                QueueEffect::Interrupt { for_prompts, cancel_steers, hold_queue } => {
                    self.input(session, "stop", DriverInput::Interrupt { for_prompts, cancel_steers, hold_queue })
                }
                QueueEffect::Announce { prompt, stage } => self.note(session, ChatEvent::Prompt { prompt, stage }),
                QueueEffect::Withdraw { prompt } => self.input(session, "withdraw", DriverInput::Withdraw { prompt }),
                QueueEffect::ReturnToComposer { prompts, returned } => self.give_back(session, returned, prompts),
            }
        }
    }

    pub(super) fn lock_effects(&mut self, session: &SessionId, effects: Vec<LockEffect>) {
        for effect in effects {
            match effect {
                LockEffect::Refuse(line) => self.refuse(session, "answer", line),
                LockEffect::ReturnToComposer(texts) => {
                    self.give_back(session, texts.into_iter().map(ReturnedPrompt::from).collect(), Vec::new())
                }
                LockEffect::Answer { card, answer } => self.answer(session, *card, answer),
                // The composer is the window's: its own lock clears it.
                LockEffect::ClearBox | LockEffect::ClearBoxIf(_) => {}
            }
        }
    }

    /// Writes an answer; a driver that cannot take it settles it as failed at once, so exactly one settle follows.
    fn answer(&mut self, session: &SessionId, card: RequestCard, answer: RequestAnswer) {
        let request = card.id.clone();
        let Err(err) = self.try_input(session, DriverInput::Answer { card, answer }) else { return };
        let error = Some(err.to_string());
        let effects = self
            .st
            .sessions
            .get_mut(session)
            .map(|s| s.lock.step(LockInput::Settled { request: request.clone(), ok: false, error: error.clone() }));
        self.note(session, ChatEvent::RequestSettled { request, ok: false, error });
        self.lock_effects(session, effects.map(|s| s.effects).unwrap_or_default());
    }

    pub(super) fn try_input(&mut self, session: &SessionId, input: DriverInput) -> Result<(), DriverError> {
        let running = self.st.sessions.get(session).and_then(|s| s.driver.as_ref());
        running.map_or(Err(DriverError::Gone), |driver| driver.input(input))
    }

    /// Hands `input` to the session's driver. One that is gone says nothing: its `Exit` returns what it never took.
    pub(super) fn input(&mut self, session: &SessionId, what: &str, input: DriverInput) {
        match self.try_input(session, input) {
            Ok(()) | Err(DriverError::Gone) => {}
            Err(err) => self.refuse(session, what, err.to_string()),
        }
    }

    /// Prompts that never ran go back to the windows while the host has a home (always an open window); otherwise,
    /// and always while the app quits (its windows go with it), they are kept on disk for the session's next showing.
    /// `prompts` names each returned prompt's id where it is known.
    pub(super) fn give_back(&mut self, session: &SessionId, returned: Vec<ReturnedPrompt>, prompts: Vec<PromptId>) {
        if returned.is_empty() {
            return;
        }
        let open = self.st.router.home_window(session).is_some();
        self.hand_back(session, returned, prompts, open);
    }

    /// Persist before notification so a client disappearing between enqueue and receipt loses nothing.
    pub(super) fn hand_back(&mut self, session: &SessionId, returned: Vec<ReturnedPrompt>, prompts: Vec<PromptId>, open: bool) {
        for prompt in &prompts {
            self.note(session, ChatEvent::Prompt { prompt: prompt.clone(), stage: PromptStage::Cancelled });
        }
        if !prompts.is_empty() {
            self.given_back.push((session.clone(), prompts.clone()));
        }
        let ids = if prompts.len() == returned.len() { prompts } else { returned.iter().map(|_| super::new_prompt_id()).collect() };
        self.keep.push((session.clone(), ids.iter().cloned().map(Some).zip(returned.iter().cloned()).collect()));
        if open && !self.st.quitting {
            let mut recipients = std::collections::BTreeMap::new();
            for (id, draft) in ids.into_iter().zip(returned) {
                let owner = self.st.owners.get(session).and_then(|m| m.get(&id)).copied();
                let (prompts, returned) = recipients.entry(owner).or_insert_with(|| (Vec::new(), Vec::new()));
                prompts.push(id);
                returned.push(draft);
            }
            for (owner, (prompts, returned)) in recipients {
                self.note(session, ChatEvent::Returned { owner, returned, prompts });
            }
        }
    }

    /// The id `session` goes by now: the one a rekey moved it to, else itself.
    pub(super) fn current(&self, session: &SessionId) -> SessionId {
        self.st.forwards.get(session).unwrap_or(session).clone()
    }

    /// The CLI named the session `to` when it opened (agy's `session/new` mints its own id): every per-session state
    /// moves there, and the windows hear it.
    fn rekey(&mut self, from: &SessionId, to: &SessionId, host: u64) {
        if self.st.sessions.contains_key(to) || !self.st.registry.rekey(from, to) {
            return;
        }
        if let Some(owners) = self.st.owners.remove(from) {
            self.st.owners.insert(to.clone(), owners);
        }
        if let Some(mut s) = self.st.sessions.remove(from) {
            if let (Some(dir), Some(held)) = (self.st.launch.locks.as_ref(), s.held.take()) {
                s.held = Some(held.rekey(dir, to.as_str()).unwrap_or_else(|(kept, err)| {
                    eprintln!("ccm-core: keeping {from}'s lock for {to}: {err}");
                    kept
                }));
            }
            self.st.sessions.insert(to.clone(), s);
        }
        if let Err(err) = self.inner.stores.pending.rekey(from, to) {
            self.emit(Event::Failed { what: "keep pending prompts".into(), error: err.to_string() });
        }
        if let Some(entry) = self.st.catalog.remove(from) {
            self.st.catalog.insert(to.clone(), entry);
        }
        if let Some(minted) = self.st.minted.remove(from) {
            self.st.minted.insert(to.clone(), minted);
        }
        for current in self.st.forwards.values_mut().filter(|c| *c == from) {
            current.clone_from(to);
        }
        self.st.forwards.insert(from.clone(), to.clone());
        self.st.generations.insert(host, to.clone());
        let home = self.st.router.home_window(from).cloned();
        self.router(RouterInput::HostEnded { session: from.clone() });
        if let Some(window) = home {
            self.router(RouterInput::HostStarted { session: to.clone(), window });
        }
        self.emit(Event::SessionRekeyed { from: from.clone(), to: to.clone() });
    }

    /// The host of generation `host` exited and every window heard it: the session is free for the next.
    fn exited(&mut self, session: &SessionId, host: u64) {
        self.st.forwards.retain(|_, current| current != session);
        self.settle_told(session, host);
        self.st.registry.release(session, host);
        self.inner.released.notify_all();
        self.st.generations.remove(&host);
        self.router(RouterInput::HostEnded { session: session.clone() });
        if let Some(s) = self.st.sessions.get_mut(session) {
            s.host_ended(host);
        }
    }

    /// The handed-back prompts the ended host of generation `host` made sure its CLI never runs are forgotten; the
    /// rest stay noted for the next start.
    fn settle_told(&mut self, session: &SessionId, host: u64) {
        let Some(s) = self.st.sessions.get_mut(session) else { return };
        let told = std::mem::take(&mut s.told);
        let closing = s.closing.as_ref().filter(|(generation, _)| *generation == host).map(|(_, d)| d);
        let Some(driver) = s.driver.as_ref().or(closing) else { return };
        let left = driver.returned_unsettled();
        let settled: Vec<PromptId> = told.into_iter().filter(|p| !left.contains(p)).collect();
        if !settled.is_empty() {
            self.settled.push((session.clone(), settled));
        }
    }

    pub(super) fn router(&mut self, input: RouterInput) {
        let effects = self.st.router.step(input);
        if self.st.quitting {
            return;
        }
        for effect in effects {
            match effect {
                RouterEffect::OpenSession { window, session } => {
                    self.emit(Event::OpenSession { window: window.map(|w| w.to_string()), session });
                }
                RouterEffect::ReleaseHosts { .. } => {}
            }
        }
    }

    /// Ends `session`'s host: every prompt it never took goes back (`Close` or `Quit`), and its driver is handed back.
    pub(super) fn end_host(&mut self, session: &SessionId, why: QueueInput) -> Option<Arc<dyn ChatDriver>> {
        let host = self.st.registry.slot(session).map(|slot| slot.host);
        if let Some(closing) = self.st.registry.close(session) {
            self.emit(Event::Chat(closing.envelope));
        }
        let s = self.st.sessions.get_mut(session)?;
        let effects = s.queue.apply(why, now_ms());
        let driver = s.driver.take();
        if let (Some(host), Some(driver)) = (host, &driver) {
            s.closing = Some((host, Arc::clone(driver)));
        }
        self.queue_effects(session, effects);
        driver
    }

    pub(super) fn close(&mut self, session: &SessionId, why: QueueInput) {
        if let Some(driver) = self.end_host(session, why) {
            self.end_later(driver);
        }
    }

    /// Every session with a host and its home window, as the windows and the status file see it; sent when it changed.
    fn activity(&mut self) {
        let now: Vec<SessionActivity> = self
            .st
            .registry
            .slots()
            .map(|(id, slot)| SessionActivity {
                session: id.clone(),
                state: self.st.sessions.get(id).map(|s| s.state()).unwrap_or_default(),
                phase: slot.phase,
                window: self.st.router.home_window(id).map(ToString::to_string),
            })
            .collect();
        for a in &now {
            self.st.router.step(RouterInput::HostRun { session: a.session.clone(), run: a.state });
        }
        if now != self.st.activity {
            self.st.activity = now.clone();
            self.emit(Event::Activity(now));
        }
    }
}
