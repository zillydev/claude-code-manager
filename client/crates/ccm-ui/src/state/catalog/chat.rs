//! The app-wide fold of every session's host envelopes: each envelope is admitted once through `Floors` (a stale or
//! replayed one drops) and folded into its session's `SessionChat`, which every window reads. Window-local state (the
//! box, its menus, the card's dwell start) lives in `state::chat`; what is folded here is the same in every window.

use ccm_core::Command;
use ccm_domain::backend::chat::{
    Activity, Applied, BackgroundTask, ChatCommand, ChatEvent, ChatInfo, ChatSnapshot, HostExit, HostPhase, ImageAttachment, PromptId,
    PromptStage, ReturnedPrompt, RunState, STOP_TASK, TurnFailure,
};
use ccm_domain::backend::composer::{ComposerCommand, Pick, folder_key, session_key, start_key};
use ccm_domain::backend::request::RequestCard;
use ccm_domain::machines::host::{LivePrompt, LiveTurn};
use ccm_domain::machines::queue::{ComposerTurn, Timed, return_to_box};
use ccm_domain::machines::request::{CardState, LockEffect, LockInput, LockStep, OpenAsks, RequestLock};
use ccm_domain::{MachineId, Provider, SessionId, WindowKey};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::Data;
use crate::chat::model;

/// A prompt handed back to the composer, its text for the box and its images for the box's attachments, for the box
/// of `to` (the window that sent its prompt or asked it back) while that window shows the session, else for any box
/// showing it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Handed {
    pub text: String,
    pub images: Vec<ImageAttachment>,
    pub to: Option<WindowKey>,
}

impl Handed {
    pub fn returned(self) -> ReturnedPrompt {
        ReturnedPrompt { text: self.text, images: self.images }
    }
}

/// One session as its host reported it, plus what the composer owes it.
#[derive(Clone, Debug, Default)]
pub struct SessionChat {
    /// The live stream and the prompts sent, until the transcript holds them.
    pub live: LiveTurn,
    /// Bumps at each prompt any window sends and each turn the host starts: a window holding the session among the
    /// unread lets go when it moves, though the whole turn ran between two of its frames.
    pub turns: u64,
    /// The cards the CLI is parked on and the one answer in flight: one per session app-wide, so a second Enter in any
    /// window meets the flight.
    pub lock: RequestLock,
    /// The questions Codex asked without waiting that no prompt has answered yet.
    pub asks: OpenAsks,
    pub phase: HostPhase,
    pub run: RunState,
    pub activity: Option<Activity>,
    /// The last turn's failure, until a new turn starts.
    pub failure: Option<TurnFailure>,
    /// How the last host ended, until another starts, and how many prompts that exit handed back.
    pub exit: Option<HostExit>,
    pub returned: u32,
    pub info: Option<ChatInfo>,
    /// What answers next.
    pub settings: Applied,
    /// The panel's last change its running host has not answered with `Settings` yet: what the panel shows and steps
    /// from until then, so a quick second press builds on the first.
    pub chosen: Option<Pick>,
    /// Agy's work outlives its prompt.
    pub detached: bool,
    /// The waiting prompts ↑ takes back, as the host last listed them (its snapshot, then each `Withdrawable`).
    pub withdrawable: Vec<PromptId>,
    /// Prompts handed back to the composer that no window has put in its box yet.
    pub unclaimed: Vec<Handed>,
    pub(in crate::state) deliveries: BTreeSet<PromptId>,
    pub(in crate::state) restored: BTreeSet<PromptId>,
    /// Count of `Returned` events folded.
    pub returns: u64,
    /// The window each prompt's text goes back to: the one that sent it, or that last asked it back.
    pub asked: BTreeMap<PromptId, WindowKey>,
    /// Prompts a queue row's Withdraw took back: their `Returned` text goes to recall (`timed`), not the box.
    pub away: BTreeSet<PromptId>,
    /// Prompts a window asked back (Edit, Withdraw, ↑) that the host has not answered for: one ask per prompt app-wide.
    pub taking: BTreeSet<PromptId>,
    pub timed: Vec<Timed>,
    /// Why the last input did nothing, numbered so a window shows each line once.
    pub line: Option<(u64, String)>,
    /// The `rev` of the last Stop on a background task the host refused: each window's panel drops its `Stopping…`.
    pub stop_refused: u64,
    /// An answer that carried the box's text went through: a box still holding exactly it empties.
    pub clear_if: Option<(u64, String)>,
    /// The host named a prompt the fold never saw sent (a host started before this app drew it): only a snapshot has
    /// its text.
    pub needs_snapshot: bool,
    /// The stored model pick went to the host ahead of this run's first prompt.
    pub replayed: bool,
    /// Prompts drawn but not yet sent, each with the window that sent it: their pick waits on the transcript that says
    /// what the session last ran on (`Shared::release_held`).
    pub held: Vec<(WindowKey, ChatCommand)>,
    /// The `rev` the failure or exit notice last changed at: a dismissed notice stays dismissed until it does again.
    pub notice_at: u64,
    /// The info is the session's own CLI's, not the provider's cached list standing in.
    pub own_info: bool,
    /// A new session's folder, from its first send until its CLI takes a prompt (its file holds the session then).
    pub folder: Option<String>,
    /// Bumps on every change, so a window redraws only the sessions that moved.
    pub rev: u64,
}

/// Whether a host runs, its settings' model and effort, and its models: what `names::row_model_label` reads.
type HostFacts = (bool, Option<String>, Option<String>, Option<ChatInfo>);

impl SessionChat {
    pub(super) fn host_facts(&self) -> HostFacts {
        (self.hosted(), self.settings.model.clone(), self.settings.effort.clone(), self.info.clone())
    }

    /// The events `apply` can move `host_facts` with; a streamed delta never does, so it costs no compare.
    pub(super) fn moves_host_facts(event: &ChatEvent) -> bool {
        matches!(
            event,
            ChatEvent::Phase { .. } | ChatEvent::Exit { .. } | ChatEvent::Info { .. } | ChatEvent::Settings(_) | ChatEvent::Snapshot { .. }
        )
    }

    /// Folds one admitted event at `now_ms` (the clock withdrawn texts are stamped with).
    pub(super) fn apply(&mut self, event: ChatEvent, now_ms: i64) {
        self.rev += 1;
        match event {
            ChatEvent::Phase { phase } => {
                if matches!(phase, HostPhase::Starting) {
                    (self.exit, self.returned) = (None, 0);
                }
                self.phase = phase;
            }
            ChatEvent::Run { run } => self.run = run,
            ChatEvent::Prompt { ref prompt, stage } => {
                if matches!(stage, PromptStage::Started | PromptStage::Steered) {
                    (self.failure, self.folder) = (None, None);
                    self.turns += u64::from(stage == PromptStage::Started);
                    // Taken into a turn: a Withdraw that raced the CLI gets nothing back.
                    self.away.remove(prompt);
                }
                // The host answered the ask, or the CLI took the prompt: should Claude put it back, it is the user's to
                // ask for again, as the host's queue says.
                let waiting = matches!(stage, PromptStage::Queued | PromptStage::Steering | PromptStage::Sending);
                if !waiting {
                    self.taking.remove(prompt);
                }
                if stage == PromptStage::Completed {
                    self.asked.remove(prompt);
                }
                if stage == PromptStage::Cancelled {
                    let step = self.asks.returned(prompt);
                    self.effects(step);
                }
                // A steer is never given back on request, whatever the host listed before it said so.
                if !waiting || stage == PromptStage::Steering {
                    self.withdrawable.retain(|p| p != prompt);
                }
                let live = waiting || matches!(stage, PromptStage::Started | PromptStage::Steered);
                if live && !self.live.prompts().iter().any(|p| p.prompt == *prompt) {
                    self.needs_snapshot = true;
                }
                self.live.apply(&event);
            }
            ChatEvent::Request { card } => drop(self.lock.step(LockInput::Arrived(card))),
            ChatEvent::RequestCancelled { request } => {
                let step = self.lock.step(LockInput::Cancelled { request });
                self.effects(step);
            }
            ChatEvent::RequestSettled { request, ok, error } => {
                let step = self.lock.step(LockInput::Settled { request, ok, error });
                self.effects(step);
            }
            ChatEvent::Failure { failure } => {
                self.failure = Some(failure);
                self.notice_at = self.rev;
            }
            ChatEvent::Exit { ref exit } => {
                self.chosen = None;
                self.live.apply(&event);
                self.exit = Some(exit.clone());
                self.notice_at = self.rev;
                // `Exit` is the host's move to `Exited` (the registry stamps no `Phase` for it); its turn and activity
                // end with it, as the core's snapshot says.
                (self.phase, self.run, self.activity, self.detached) = (HostPhase::Exited, RunState::Idle, None, false);
                self.withdrawable.clear();
                self.taking.clear();
                let step = self.lock.step(LockInput::HostExited);
                self.effects(step);
            }
            ChatEvent::Activity { activity } => self.activity = Some(activity),
            ChatEvent::Info { info } => (self.info, self.own_info) = (Some(info), true),
            ChatEvent::Settings(applied) => {
                let models = self.info.as_ref().map(|i| i.models.as_slice()).unwrap_or_default();
                self.chosen = self.chosen.take().filter(|pick| !model::answers(pick, &applied, models));
                self.settings = applied;
            }
            ChatEvent::Detached { active } => {
                self.detached = active;
                self.live.apply(&event);
            }
            ChatEvent::Returned { returned, prompts, .. } => self.returned(returned, &prompts, now_ms),
            ChatEvent::Withdrawable { prompts, .. } => self.withdrawable = prompts,
            ChatEvent::CloseRefused { reason } => self.say(reason),
            ChatEvent::Refused { what, reason } => {
                if what == STOP_TASK {
                    self.stop_refused = self.rev;
                }
                self.chosen = None;
                self.say(reason);
            }
            ChatEvent::Snapshot { snapshot } => self.restore(&snapshot),
            other => self.live.apply_at(&other, Some(now_ms)),
        }
    }

    /// A host's snapshot replaces what the fold knew of it; the composer's own debts (unclaimed texts, recall) stay.
    fn restore(&mut self, s: &ChatSnapshot) {
        self.live.restore(s);
        self.needs_snapshot = false;
        // The same cards keep their state (highlight, dwell, the answer in flight).
        if !self.lock.cards().map(|(c, _)| &c.id).eq(s.requests.iter().map(|c| &c.id)) {
            self.lock = RequestLock::new();
            for card in &s.requests {
                self.lock.step(LockInput::Arrived(card.clone()));
            }
        }
        (self.phase, self.run, self.activity) = (s.phase, s.run, Some(s.activity.clone()));
        (self.failure, self.exit, self.returned) = (s.failure.clone(), s.exit.clone(), s.returned);
        self.settings.clone_from(&s.settings);
        self.chosen = None;
        if s.info.is_some() {
            self.info.clone_from(&s.info);
            self.own_info = self.hosted() || s.exit.is_some();
        }
        self.notice_at = self.rev;
        self.withdrawable.clone_from(&s.withdrawable);
        let live = &self.live;
        self.taking.retain(|id| live.prompts().iter().any(|p| p.prompt == *id && !p.is_taken()));
        // Only the host's word counts: a prompt sent after the snapshot was made is drawn taken before its CLI took it.
        let listed = |p: &LivePrompt| s.prompts.iter().any(|h| h.prompt == p.prompt);
        if live.prompts().iter().any(|p| p.is_taken() && listed(p)) {
            self.folder = None;
        }
    }

    /// Texts a queue row withdrew go to recall; the rest, and every image (recall holds texts alone), wait for a
    /// window's box, the one that sent or asked for their prompt where `prompts` names it.
    fn returned(&mut self, returned: Vec<ReturnedPrompt>, prompts: &[PromptId], now_ms: i64) {
        self.returns += 1;
        for (at, ReturnedPrompt { mut text, images }) in returned.into_iter().enumerate() {
            let prompt = prompts.get(at);
            if let Some(id) = prompt
                && (self.restored.contains(id) || !self.deliveries.insert(id.clone()))
            {
                continue;
            }
            if prompt.is_some_and(|p| self.away.remove(p)) {
                self.timed.push(Timed { text: std::mem::take(&mut text), at_ms: now_ms });
                if images.is_empty() {
                    continue;
                }
            }
            let to = prompt.and_then(|p| self.asked.remove(p));
            self.unclaimed.push(Handed { text, images, to });
        }
    }

    pub(in crate::state) fn restored(&mut self) -> Vec<PromptId> {
        let done = std::mem::take(&mut self.deliveries);
        self.restored.extend(done.iter().cloned());
        done.into_iter().collect()
    }

    /// The texts waiting for a box, whichever box they are for.
    pub fn unclaimed_texts(&self) -> Vec<String> {
        self.unclaimed.iter().map(|h| h.text.clone()).collect()
    }

    /// Whether a text (not only images) waits for a box.
    pub fn unclaimed_text(&self) -> bool {
        self.unclaimed.iter().any(|h| !h.text.is_empty())
    }

    /// The texts waiting for a box, taken for a stored draft, which holds text alone: their images wait on for the
    /// next box to show the session.
    pub(in crate::state) fn take_unclaimed_texts(&mut self) -> Vec<String> {
        let texts = self.unclaimed.iter_mut().map(|h| std::mem::take(&mut h.text)).collect();
        self.unclaimed.retain(|h| !h.images.is_empty());
        texts
    }

    /// What the lock's step owes the composer: lines, emptied boxes and texts handed back. Answers never come from an
    /// event, only from a window's input.
    pub(in crate::state) fn effects(&mut self, step: LockStep) {
        for effect in step.effects {
            match effect {
                LockEffect::Refuse(line) => self.say(line),
                LockEffect::ClearBoxIf(text) => self.clear_if = Some((self.rev, text)),
                LockEffect::ReturnToComposer(texts) => {
                    self.unclaimed.extend(texts.into_iter().map(|text| Handed { text, ..Handed::default() }))
                }
                LockEffect::Answer { .. } | LockEffect::ClearBox => {}
            }
        }
    }

    /// The card the dock shows: the one the CLI is parked on, else the questions Codex left open.
    pub fn card(&self) -> Option<(&RequestCard, &CardState)> {
        if self.lock.may_close_idle() { self.asks.head() } else { self.lock.head() }
    }

    /// One input on the card `card` shows.
    pub(in crate::state) fn card_step(&mut self, input: LockInput) -> LockStep {
        if self.lock.may_close_idle() { self.asks.step(input) } else { self.lock.step(input) }
    }

    pub(in crate::state) fn say(&mut self, line: String) {
        self.line = Some((self.rev, line));
    }

    /// Prompts sent and not yet taken, oldest first: the queue tray's rows.
    pub fn queued(&self) -> impl Iterator<Item = &LivePrompt> {
        self.live.prompts().iter().filter(|p| !p.is_taken())
    }

    /// The prompts ↑ in an empty box takes back: those the host lists that the fold still draws in the queue and no
    /// window has asked back already.
    pub fn withdrawable(&self) -> Vec<PromptId> {
        let open = |id: &&PromptId| !self.taking.contains(*id) && self.queued().any(|p| p.prompt == **id);
        self.withdrawable.iter().filter(open).cloned().collect()
    }

    /// `window` asks `prompt` back, `away` for a row's Withdraw (its text goes to recall, not a box): false when it is
    /// not the host's to give back now, or another ask has it.
    pub(in crate::state) fn claim(&mut self, prompt: &PromptId, window: &WindowKey, away: bool) -> bool {
        if !self.withdrawable().contains(prompt) {
            return false;
        }
        self.taking.insert(prompt.clone());
        self.asked.insert(prompt.clone(), window.clone());
        if away {
            self.away.insert(prompt.clone());
        } else {
            self.away.remove(prompt);
        }
        true
    }

    /// A host runs for the session or is on its way.
    pub fn hosted(&self) -> bool {
        matches!(self.phase, HostPhase::Starting | HostPhase::Live | HostPhase::Closing)
    }

    pub fn composer_turn(&self) -> ComposerTurn {
        ComposerTurn::of(self.run, self.starting() || self.live.turn_pending(), self.activity.as_ref(), self.info.as_ref())
    }

    /// An open turn still owns its prompts and transcript while it waits on background tasks.
    pub fn busy(&self) -> bool {
        self.composer_turn() != ComposerTurn::Idle
    }

    /// Work that outlived its turn runs on in the host: Claude's background tasks, Agy's detached work.
    pub fn outlived(&self) -> bool {
        self.hosted() && self.activity.as_ref().is_some_and(|a| a.background > 0)
    }

    /// What its live host runs in the background, oldest first; none once the host is gone.
    pub fn background_tasks(&self) -> &[BackgroundTask] {
        self.activity.as_ref().filter(|_| self.hosted()).map_or(&[], |a| a.background_tasks.as_slice())
    }

    /// The folder a new session's texts go back to: its CLI never took a prompt and none is on its way to it.
    pub fn unborn(&self) -> Option<&str> {
        self.folder.as_deref().filter(|_| !self.busy() && self.queued().next().is_none())
    }

    /// The held prompts, which never left the app, come back to the box each was sent from.
    pub(in crate::state) fn return_held(&mut self, now_ms: i64) {
        for (_, command) in std::mem::take(&mut self.held) {
            if let ChatCommand::Send { prompt, text, images, .. } = command {
                self.apply(ChatEvent::Prompt { prompt: prompt.clone(), stage: PromptStage::Cancelled }, now_ms);
                let returned = vec![ReturnedPrompt { text, images }];
                self.apply(ChatEvent::Returned { owner: None, returned, prompts: vec![prompt] }, now_ms);
            }
        }
    }

    /// The host starts for a prompt sent to it, no turn running yet.
    pub fn starting(&self) -> bool {
        self.phase == HostPhase::Starting && !self.live.prompts().is_empty()
    }
}

impl Data {
    /// The CLI renamed `from`: its fold, its floors' successor and its draft and pick follow it to `to`.
    pub(super) fn rekey_chat(&mut self, machine: &MachineId, from: &SessionId, to: &SessionId) {
        let chat = Arc::make_mut(&mut self.chat);
        if let Some(fold) = chat.remove(from) {
            chat.insert(to.clone(), fold);
            self.versions.chat += 1;
        }
        let now = self.now_ms;
        let docs = self.docs_mut(machine);
        docs.floors.forget(from);
        docs.composer = Arc::new(docs.composer.rekeyed(from, to, now));
        self.merge_docs();
        self.versions.composer += 1;
    }

    /// `session`, a new one no file lists whose first prompt never reached its CLI, gives its stored draft and the
    /// texts handed back to it to its folder's draft, after what that holds, and its stashes to the folder's; any other
    /// session keeps them.
    pub(in crate::state) fn park_unborn(&mut self, session: &SessionId) {
        let Some(cwd) = self.chat_of(session).and_then(SessionChat::unborn).filter(|_| self.row(session).is_none()) else {
            return;
        };
        let (cwd, key) = (cwd.to_owned(), session_key(session));
        let handed = if self.chat_of(session).is_some_and(SessionChat::unclaimed_text) {
            self.chat_mut(session).take_unclaimed_texts()
        } else {
            Vec::new()
        };
        let text = return_to_box(self.composer.draft(&key), &handed);
        let stashed = !self.composer.stashes(&key).is_empty();
        if text.trim().is_empty() && !stashed {
            return;
        }
        let folder = folder_key(&cwd);
        if !text.trim().is_empty() {
            let parked = return_to_box(&text, &[self.composer.draft(&folder).to_owned()]);
            self.compose(ComposerCommand::SetDraft { key: folder.clone(), text: parked });
            self.compose(ComposerCommand::SetDraft { key: key.clone(), text: String::new() });
        }
        if stashed {
            self.compose(ComposerCommand::MoveDraft { from: key, to: folder });
        }
    }

    /// `session`'s first prompt goes from its start screen in `cwd` on `provider`'s tab: until its CLI takes one its
    /// texts are the folder's; it runs on `provider`, standing in with that provider's info, and the tab's pick becomes
    /// the session's (none: the provider's default, as the tab showed) while the folder's start picks are spent, as
    /// its draft is.
    pub(in crate::state) fn first_send(&mut self, session: &SessionId, cwd: &str, provider: Provider) {
        if self.created.get(session).is_some_and(|c| !c.sent)
            && let Some(made) = Arc::make_mut(&mut self.created).get_mut(session)
        {
            made.provider = Some(provider);
            self.versions.outcomes += 1;
        }
        let info = self.info_on(&self.machine_of(session), provider).cloned();
        let chat = self.chat_mut(session);
        chat.folder = Some(cwd.to_owned());
        if !chat.own_info {
            chat.info = info;
        }
        let key = session_key(session);
        let tab = self.composer.picks.get(&start_key(cwd, provider)).cloned();
        if tab.is_some() || self.composer.picks.contains_key(&key) {
            self.compose(ComposerCommand::SetPick { key, pick: tab });
        }
        for key in Provider::ALL.map(|p| start_key(cwd, p)) {
            if self.composer.picks.contains_key(&key) {
                self.compose(ComposerCommand::SetPick { key, pick: None });
            }
        }
    }

    /// A new session's first launch could not run its CLI: its start screen opens again, on the tab it sent from with
    /// that tab's pick, so the user can send again or choose the other provider.
    pub(super) fn unsend(&mut self, session: &SessionId) {
        let Some(made) = self.created.get(session).filter(|c| c.sent).cloned() else { return };
        if let Some(c) = Arc::make_mut(&mut self.created).get_mut(session) {
            c.sent = false;
        }
        self.chat_mut(session).replayed = false;
        self.versions.outcomes += 1;
        let (key, provider) = (session_key(session), made.provider);
        if let (Some(pick), Some(provider)) = (self.composer.picks.get(&key).cloned(), provider) {
            self.compose(ComposerCommand::SetPick { key: start_key(&made.cwd, provider), pick: Some(pick) });
            self.compose(ComposerCommand::SetPick { key, pick: None });
        }
    }

    /// The host's ultracode or fast setting becomes the session's stored pick, so a restart's replay asks for what the
    /// CLI last said rather than the menu's older choice. A session that keeps its settings itself has the pick once its
    /// host says any, and replaying it later would undo another client's switch.
    pub(super) fn follow_settings(&mut self, session: &SessionId, applied: &Applied) {
        let key = session_key(session);
        let Some(pick) = self.composer.picks.get(&key) else { return };
        if self.provider_of(session).is_some_and(Provider::keeps_settings) {
            if self.chat_of(session).is_some_and(SessionChat::hosted) {
                self.compose(ComposerCommand::SetPick { key, pick: None });
            }
            return;
        }
        let mut next = pick.clone();
        if applied.ultracode.is_some_and(|on| pick.ultracode.unwrap_or(false) != on) {
            next.ultracode = applied.ultracode;
        }
        if applied.fast.is_some_and(|on| pick.fast.unwrap_or(false) != on) {
            next.fast = applied.fast;
        }
        if next != *pick {
            self.compose(ComposerCommand::SetPick { key, pick: Some(next) });
        }
    }

    /// `machine` dropped: prompts held for a run's pick (`Shared::release_held`) never go out on their own once it is
    /// back, so each comes back to the box it was sent from.
    pub(super) fn return_held(&mut self, machine: &MachineId) {
        let held: Vec<SessionId> =
            self.chat.iter().filter(|(id, c)| !c.held.is_empty() && self.machine_of(id) == *machine).map(|(id, _)| id.clone()).collect();
        let now = self.now_ms;
        for id in held {
            self.chat_mut(&id).return_held(now);
        }
    }

    /// `machine` reattached: an answer in flight on the dead connection may never have reached its CLI, so its card
    /// takes answers again rather than waiting for a settle that will not come.
    pub(super) fn unsettle_answers(&mut self, machine: &MachineId) {
        let flying: Vec<(SessionId, String)> = self
            .chat
            .iter()
            .filter(|(id, _)| self.machine_of(id) == *machine)
            .filter_map(|(id, c)| Some((id.clone(), c.lock.in_flight()?.to_owned())))
            .collect();
        let now = self.now_ms;
        for (id, request) in flying {
            let error = Some("The connection dropped before the answer was confirmed.".to_owned());
            self.chat_mut(&id).apply(ChatEvent::RequestSettled { request, ok: false, error }, now);
        }
    }

    /// `command` applied to the stored drafts and picks at once, on the machine its key belongs to, and queued for
    /// the backend (`take_writes`). A draft moving between machines (a remote start screen's first send) is set on
    /// one and cleared on the other; its stashes go as `move_stashes` carries them.
    pub(in crate::state) fn compose(&mut self, command: ComposerCommand) {
        if let ComposerCommand::MoveDraft { from, to } = &command
            && self.composer_machine(from) != self.composer_machine(to)
        {
            let text = self.composer.draft(from).to_owned();
            let (from, to) = (from.clone(), to.clone());
            if !text.is_empty() && self.composer.draft(&to).trim().is_empty() {
                self.compose(ComposerCommand::SetDraft { key: to.clone(), text });
                self.compose(ComposerCommand::SetDraft { key: from.clone(), text: String::new() });
            }
            self.move_stashes(&from, &to);
            return;
        }
        let machine = match &command {
            ComposerCommand::Load => MachineId::Local,
            ComposerCommand::SetDraft { key, .. }
            | ComposerCommand::SetPick { key, .. }
            | ComposerCommand::MoveDraft { from: key, .. }
            | ComposerCommand::PushStash { key, .. }
            | ComposerCommand::RemoveStash { key, .. }
            | ComposerCommand::ClearStashes { key }
            | ComposerCommand::SetCreation { key, .. } => self.composer_machine(key),
        };
        let now = self.now_ms;
        let docs = self.docs_mut(&machine);
        docs.composer = Arc::new(docs.composer.edited(command.clone(), now));
        self.merge_docs();
        self.write(machine, Command::Composer(command));
        self.versions.composer += 1;
    }

    /// The machine a draft or pick key is stored on: a session's own; start screens and defaults stay on This Mac.
    pub(super) fn composer_machine(&self, key: &str) -> MachineId {
        SessionId::new(key.to_owned()).map_or(MachineId::Local, |id| self.machine_of(&id))
    }

    /// `info` is what its provider's CLI offers now: every session standing in with its provider's info shows it.
    pub(super) fn stand_in(&mut self, machine: &MachineId, info: &ChatInfo) {
        if self.info_on(machine, info.provider) != Some(info) {
            Arc::make_mut(&mut self.docs_mut(machine).infos).insert(info.provider, info.clone());
            self.merge_lists();
            self.versions.infos += 1;
        }
        let standing: Vec<SessionId> = self
            .chat
            .iter()
            .filter(|(id, fold)| !fold.own_info && self.provider_of(id) == Some(info.provider) && self.machine_of(id) == *machine)
            .map(|(id, _)| id.clone())
            .collect();
        for id in standing {
            self.chat_mut(&id).info = Some(info.clone());
        }
    }

    /// The CLI `session` runs under: the list's, else the one a new session's first send chose, else what its host said.
    pub fn provider_of(&self, session: &SessionId) -> Option<Provider> {
        let created = self.created.get(session).and_then(|c| c.provider);
        self.row(session).map(|r| r.provider).or(created).or_else(|| Some(self.chat_of(session)?.info.as_ref()?.provider))
    }

    /// `session`'s fold, if any event or snapshot reached it.
    pub fn chat_of(&self, session: &SessionId) -> Option<&SessionChat> {
        self.chat.get(session).map(|c| &**c)
    }

    /// `session`'s fold to change, made if missing; the change counts for every window.
    pub(in crate::state) fn chat_mut(&mut self, session: &SessionId) -> &mut SessionChat {
        self.versions.chat += 1;
        let chat = Arc::make_mut(Arc::make_mut(&mut self.chat).entry(session.clone()).or_default());
        chat.rev += 1;
        chat
    }
}

#[cfg(test)]
pub(super) mod tests;
