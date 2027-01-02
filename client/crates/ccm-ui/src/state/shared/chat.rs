//! The chat pane's app-wide side of `Shared`: commands to a session's host that the fold must see first (a sent prompt
//! drawn at once, the request flight set before its answer leaves), the stored drafts and picks, and the prompts handed
//! back to the composer, which go into exactly one box: the window showing their session, else the stored draft.

use std::collections::BTreeSet;
use std::sync::Arc;

use ccm_core::Command;
use ccm_domain::backend::chat::{ChatCommand, ImageAttachment, PromptId, ReturnedPrompt, RunState, SendMode};
use ccm_domain::backend::composer::{ComposerCommand, ComposerDoc, Pick, StashAttachment, session_key};
use ccm_domain::backend::meta::MetaCommand;
use ccm_domain::backend::request::RequestSource;
use ccm_domain::backend::transcript::Turn;
use ccm_domain::machines::request::{ComposerEnter, LockEffect, LockInput, LockStep};
use ccm_domain::{MachineId, Provider, SessionId, WindowKey};

use super::{Shared, lock};
use crate::state::catalog::{Data, Handed, Picture, SessionChat};
use crate::state::chat::Attached;

impl Shared {
    /// `key`'s window now shows `session`: texts handed back to it wait for that window's box.
    pub(in crate::state) fn showing(&self, key: &WindowKey, session: Option<SessionId>) {
        if let Some(slot) = lock(&self.registry).windows.get_mut(key) {
            slot.showing = session;
        }
    }

    /// The stored drafts and picks, with this app's writes applied.
    pub fn composer_doc(&self) -> Arc<ComposerDoc> {
        Arc::clone(&lock(&self.catalog).composer)
    }

    /// Stores a draft or pick: every window sees it at once, and the backend writes it.
    pub(in crate::state) fn compose(&self, command: ComposerCommand) {
        self.composing(|catalog| catalog.compose(command));
    }

    #[doc(hidden)]
    pub fn compose_for_test(&self, command: ComposerCommand) {
        self.compose(command);
    }

    /// The machine the draft and stashes under `key` are stored on.
    pub(in crate::state) fn composer_machine(&self, key: &str) -> MachineId {
        lock(&self.catalog).composer_machine(key)
    }

    /// The box under `key` holds `text` and `attachments`, `images` being those already read (`Data::store_draft`).
    pub(in crate::state) fn store_draft(&self, key: &str, text: String, attachments: Vec<StashAttachment>, images: &[Attached]) {
        self.composing(|catalog| catalog.store_draft(key, text, attachments, images.iter().map(|a| (a.blob.as_str(), &a.image))));
    }

    /// The draft under `from` moves into an empty box at `to` (`Data::move_draft`).
    pub(in crate::state) fn move_draft(&self, from: &str, to: &str) {
        self.composing(|catalog| catalog.move_draft(from, to, false));
    }

    /// A start screen's draft and stashes go back to its folder (`Data::park_draft`).
    pub(in crate::state) fn park_draft(&self, from: &str, to: &str) {
        self.composing(|catalog| catalog.park_draft(from, to));
    }

    /// The user edits the box under `key`: no draft still on its way lands there.
    pub(in crate::state) fn keep_box(&self, key: &str) {
        lock(&self.catalog).keep_box(key);
    }

    /// The images a box on `machine` shows, kept while it is filled again (`Data::keep_blob`).
    pub(in crate::state) fn keep_blobs(&self, machine: &MachineId, images: &[Attached]) {
        self.composing(|catalog| images.iter().for_each(|a| catalog.keep_blob(machine, &a.blob, &a.image)));
    }

    /// A stashed attachment's bytes, cached here and written to `machine` (`Data::write_stash_blob`).
    pub(in crate::state) fn write_stash_blob(&self, machine: &MachineId, blob: String, image: ImageAttachment) {
        self.composing(|catalog| catalog.write_stash_blob(machine.clone(), blob, image));
    }

    /// Asks `machine` for whichever of `blobs` `Data::ask_stash_blobs` says to read.
    pub(in crate::state) fn want_stash_blobs(&self, machine: &MachineId, blobs: BTreeSet<String>, retry: bool) {
        if blobs.is_empty() {
            return;
        }
        let asks = lock(&self.catalog).ask_stash_blobs(machine.clone(), blobs, retry);
        for blob in asks {
            self.backend.send_to(machine, Command::ReadStashBlob { blob });
        }
    }

    #[doc(hidden)]
    pub fn stash_blob_for_test(&self, machine: &MachineId, blob: &str) -> Option<Picture> {
        self.stash_blob(machine, blob)
    }

    pub(in crate::state) fn stash_blob(&self, machine: &MachineId, blob: &str) -> Option<Picture> {
        lock(&self.catalog).stash_blobs.get(machine)?.get(blob).cloned()
    }

    /// `session`'s first prompt goes from its start screen in `cwd` on `provider`'s tab (`Data::first_send`).
    pub(in crate::state) fn first_send(&self, session: &SessionId, cwd: &str, provider: Provider) {
        self.composing(|catalog| catalog.first_send(session, cwd, provider));
    }

    /// The panel told `session`'s running host `pick`, which shows until the host answers (`SessionChat::chosen`).
    pub(in crate::state) fn chosen(&self, session: &SessionId, pick: Pick) {
        lock(&self.catalog).chat_mut(session).chosen = Some(pick);
        self.wake_all(None);
    }

    /// A window left `session`: a new one its CLI never took a prompt for gives its texts back to its folder.
    pub(in crate::state) fn park_unborn(&self, session: &SessionId) {
        self.composing(|catalog| catalog.park_unborn(session));
    }

    /// `f`'s drafts and picks, which every window sees at once and the backend writes.
    fn composing(&self, f: impl FnOnce(&mut Data)) {
        let writes = {
            let mut catalog = lock(&self.catalog);
            catalog.now_ms = self.now_ms();
            f(&mut catalog);
            catalog.take_writes()
        };
        writes.into_iter().for_each(|(machine, w)| self.send_on(&machine, w));
        self.wake_all(None);
    }

    /// `session`'s fold as it is now, not as this window last copied it.
    pub fn chat_now(&self, session: &SessionId) -> Option<Arc<SessionChat>> {
        lock(&self.catalog).chat.get(session).cloned()
    }

    /// Sends `command` to `session`'s host for `window`. A `Send` is folded first, so every window draws the prompt at
    /// once. Ahead of a new session's first prompt goes the provider its start screen's tab chose (`SetProvider`), and
    /// ahead of the run's first prompt the pick `ComposerDoc::replay_for` takes from what `ran` says; while that is
    /// still `Opening` and nothing stored decides it, the prompt is held (`release_held`). A `Stop` with
    /// no turn running takes held prompts back to the box; else it goes to the host at once and they wait on. An `Answer`
    /// goes through the app-wide lock, which sets the flight before it leaves (or refuses a second one).
    pub(in crate::state) fn send_chat(&self, session: &SessionId, window: &WindowKey, command: ChatCommand, ran: Ran) {
        if let ChatCommand::Answer { request, answer } = command {
            let step = self.on_chat(session, |chat| chat.lock.step(LockInput::Answer { request, answer }));
            return self.answer(session, window, &step);
        }
        let mut out = Vec::new();
        if matches!(command, ChatCommand::Stop) {
            let mut catalog = lock(&self.catalog);
            // A held prompt never left the app: with no turn of the host's to stop, the Stop is for it.
            if catalog.chat_of(session).is_some_and(|c| !c.held.is_empty() && c.run == RunState::Idle) {
                let now = self.now_ms();
                catalog.chat_mut(session).return_held(now);
                drop(catalog);
                return self.wake_all(None);
            }
        }
        if let ChatCommand::Send { prompt, text, images, mode } = &command {
            let mut catalog = lock(&self.catalog);
            let unborn = catalog.created.get(session).filter(|c| !c.sent).and_then(|c| c.provider);
            out.extend(unborn.map(|provider| (window.clone(), ChatCommand::SetProvider { provider })));
            catalog.sent_to(session);
            let provider = catalog.provider_of(session);
            let new = catalog.created.contains_key(session);
            let doc = Arc::clone(&catalog.composer);
            let chat = catalog.chat_mut(session);
            let behind = chat.busy() || chat.queued().next().is_some();
            chat.live.sent(prompt.clone(), text.clone(), images.clone(), behind);
            // One queued behind the turn answers nothing until it runs, when the transcript holds it.
            if !(behind && *mode == SendMode::Queue) {
                let step = chat.asks.sent(prompt);
                chat.effects(step);
            }
            chat.turns += 1;
            chat.asked.insert(prompt.clone(), window.clone());
            match ran {
                Ran::Opening if unborn.is_none() && (!chat.held.is_empty() || awaits_ran(chat, &doc, session, provider)) => {
                    chat.held.push((window.clone(), command));
                    drop(catalog);
                    return self.wake_all(None);
                }
                Ran::Opening => out.extend(release(chat, &doc, session, provider, None, new, window)),
                Ran::Known(ran) => out.extend(release(chat, &doc, session, provider, ran.as_ref(), new, window)),
            }
        }
        out.push((window.clone(), command));
        self.send_all(session, out);
    }

    /// `session`'s held prompts leave behind the pick its run replays, `ran` being what its file says it last ran on
    /// (none: its transcript could not open, or no window waits for it any more).
    pub(in crate::state) fn release_held(&self, session: &SessionId, ran: Option<&Pick>) {
        let out = {
            let mut catalog = lock(&self.catalog);
            let Some(window) = catalog.chat_of(session).and_then(|c| c.held.first()).map(|(w, _)| w.clone()) else { return };
            let provider = catalog.provider_of(session);
            let doc = Arc::clone(&catalog.composer);
            release(catalog.chat_mut(session), &doc, session, provider, ran, false, &window)
        };
        self.send_all(session, out);
    }

    fn send_all(&self, session: &SessionId, out: Vec<(WindowKey, ChatCommand)>) {
        for (window, command) in out {
            self.send(Command::Chat { session: session.clone(), window: window.to_string(), command });
        }
        self.wake_all(None);
    }

    /// `window` asks queued `prompt` back (`away`: a row's Withdraw, whose text goes to ↑ recall, not the box), claimed
    /// against the fold as it is now so one ask app-wide wins; false when it was refused.
    pub(in crate::state) fn take_back(&self, session: &SessionId, window: &WindowKey, prompt: &PromptId, away: bool) -> bool {
        {
            let mut catalog = lock(&self.catalog);
            if !catalog.chat_of(session).is_some_and(|c| c.withdrawable().contains(prompt)) {
                return false;
            }
            let machine = catalog.machine_of(session);
            if !catalog.connected(&machine) {
                let line = format!("{} is not connected. The prompt is still in its queue.", catalog.label_of(&machine));
                catalog.chat_mut(session).say(line);
                drop(catalog);
                self.wake_all(None);
                return false;
            }
            catalog.chat_mut(session).claim(prompt, window, away);
        }
        self.send_chat(session, window, ChatCommand::Withdraw { prompt: prompt.clone() }, Ran::Known(None));
        true
    }

    /// One input on `session`'s card, stepped app-wide; an answer it makes leaves at once, the flight already set, so a
    /// second input in the same frame meets it. The step's lines and box changes are the window's, and so is the prompt
    /// that answers a question Codex left open.
    pub(in crate::state) fn lock_input(&self, session: &SessionId, window: &WindowKey, input: LockInput) -> LockStep {
        let step = self.on_chat(session, |chat| chat.card_step(input));
        self.answer(session, window, &step);
        step
    }

    /// The box's Enter on `session`, app-wide: a prompt, swallowed, or the card's.
    pub(in crate::state) fn composer_enter(&self, session: &SessionId, window: &WindowKey, text: &str, repeat: bool) -> ComposerEnter {
        if lock(&self.catalog).chat_of(session).is_none_or(|c| c.lock.may_close_idle() && c.asks.head().is_none()) {
            return ComposerEnter::Prompt;
        }
        let at_ms = self.now_ms().max(0).unsigned_abs();
        let enter = self.on_chat(session, |chat| {
            if chat.lock.may_close_idle() {
                chat.asks.composer_enter(text, repeat, at_ms)
            } else {
                chat.lock.composer_enter(text, repeat, at_ms)
            }
        });
        if let ComposerEnter::Card(step) = &enter {
            self.answer(session, window, step);
        }
        enter
    }

    /// The user closed the question Codex left open that the card shows, for good: the session's meta keeps it closed.
    pub(in crate::state) fn dismiss_ask(&self, session: &SessionId) {
        let closed = self.on_chat(session, |chat| {
            let ask = chat.asks.on_screen()?.to_owned();
            let step = chat.asks.dismiss(&ask);
            chat.effects(step);
            Some(ask)
        });
        if let Some(ask) = closed {
            self.edit_meta(MetaCommand::CloseAsk { session: session.clone(), ask });
        }
    }

    /// The prompt that would have answered Codex's open questions was not sent.
    pub(in crate::state) fn ask_unsent(&self, session: &SessionId) {
        self.on_chat(session, |chat| chat.asks.unsent());
    }

    fn on_chat<R>(&self, session: &SessionId, step: impl FnOnce(&mut SessionChat) -> R) -> R {
        let out = step(lock(&self.catalog).chat_mut(session));
        self.wake_all(None);
        out
    }

    fn answer(&self, session: &SessionId, window: &WindowKey, step: &LockStep) {
        for effect in &step.effects {
            if let LockEffect::Answer { card, answer } = effect
                && card.source != RequestSource::CodexAsk
            {
                let command = ChatCommand::Answer { request: card.id.clone(), answer: answer.clone() };
                self.send(Command::Chat { session: session.clone(), window: window.to_string(), command });
            }
        }
    }

    /// The prompts handed back to `session` for `window`'s box (those for it, for no window in particular, or for a
    /// window no longer showing the session), but for one of each of `hold`: this box takes them, and the rest wait in
    /// the fold.
    pub(in crate::state) fn claim_returned(&self, session: &SessionId, window: &WindowKey, hold: &[String]) -> Vec<ReturnedPrompt> {
        let showing = self.showing_windows(session);
        let mut catalog = lock(&self.catalog);
        let Some(unclaimed) = catalog.chat_of(session).map(|c| c.unclaimed.clone()) else { return Vec::new() };
        let ours = |h: &Handed| h.to.as_ref().is_none_or(|to| to == window || !showing.contains(to));
        let (mine, others): (Vec<Handed>, Vec<Handed>) = unclaimed.into_iter().partition(ours);
        let (kept, taken) = crate::chat::take_back::split(mine.into_iter().map(Handed::returned).collect(), hold);
        // Nothing to take leaves the fold (and every window's version) as it was.
        if !taken.is_empty() {
            let kept = kept.into_iter().map(|r| Handed { text: r.text, images: r.images, to: Some(window.clone()) });
            catalog.chat_mut(session).unclaimed = kept.chain(others).collect();
        }
        taken
    }

    /// A partial take-back or a parked image still needs delivery if the connection drops.
    pub(in crate::state) fn acknowledge_restored(&self, session: &SessionId) {
        let ids = {
            let mut catalog = lock(&self.catalog);
            if !catalog.chat_of(session).is_some_and(|c| c.unclaimed.is_empty() && !c.deliveries.is_empty()) {
                return;
            }
            catalog.chat_mut(session).restored()
        };
        let machine = lock(&self.catalog).machine_of(session);
        self.backend.ack_returned_on(&machine, session, &ids);
    }

    /// The windows showing `session` now.
    fn showing_windows(&self, session: &SessionId) -> BTreeSet<WindowKey> {
        let registry = lock(&self.registry);
        registry.windows.iter().filter(|(_, slot)| slot.showing.as_ref() == Some(session)).map(|(k, _)| k.clone()).collect()
    }

    /// The transcript holds what the fold drew live: it lets go, so the fold stays small (a queued prompt the file
    /// already shows leaves the queue). The questions Codex left open are the ones the transcript now ends on.
    pub(in crate::state) fn hand_over(&self, session: &SessionId, turns: &[Turn]) {
        let mut asked = crate::chat::asks::open(turns);
        let mut catalog = lock(&self.catalog);
        if let Some(meta) = catalog.meta.sessions.get(session.as_str()) {
            asked.retain(|a| !meta.closed_asks.contains(&a.id));
        }
        let live = catalog.chat_of(session).map(|c| c.live.clone());
        if let Some(mut live) = live
            && live.hand_over(turns)
        {
            catalog.chat_mut(session).live = live;
        }
        if catalog.chat_of(session).map_or(asked.is_empty(), |c| c.asks.holds(&asked)) {
            return;
        }
        let chat = catalog.chat_mut(session);
        let step = chat.asks.follow(asked);
        chat.effects(step);
        drop(catalog);
        self.wake_all(None);
    }

    /// After a drain, a window's close or the quit: the composer writes the fold made go out, prompts handed back to a
    /// session no window shows go into its stored draft, images included where its machine stores them (a new session's
    /// whose CLI never took a prompt, with that draft, into its folder's), its held prompts leave, and such a session's fold lets go of the
    /// turns its file holds, which the transcript reads when a window shows it again.
    pub(in crate::state) fn chat_absorbed(&self) {
        let shown: BTreeSet<SessionId> = lock(&self.registry).windows.values().filter_map(|s| s.showing.clone()).collect();
        let held: Vec<SessionId>;
        let delivered: Vec<SessionId>;
        let writes = {
            let mut catalog = lock(&self.catalog);
            // A window still showing a session the CLI just renamed shows the new id until it follows the rename.
            let shown: BTreeSet<SessionId> =
                shown.iter().flat_map(|id| [Some(id.clone()), catalog.rekeyed.get(id).cloned()]).flatten().collect();
            let unshown: Vec<SessionId> = catalog.chat.keys().filter(|id| !shown.contains(*id)).cloned().collect();
            held = unshown.iter().filter(|id| catalog.chat_of(id).is_some_and(|c| !c.held.is_empty())).cloned().collect();
            for id in unshown {
                catalog.park_unborn(&id);
                let images = catalog.keeps_draft_images(&catalog.machine_of(&id)) == Some(true);
                let Some(chat) = catalog.chat_of(&id) else { continue };
                let (orphaned, retired) = (chat.orphaned(images), chat.live.has_ended());
                if retired {
                    catalog.chat_mut(&id).live.retire_ended();
                }
                if orphaned {
                    let handed = catalog.chat_mut(&id).take_unclaimed(images);
                    catalog.hand_to_draft(&session_key(&id), handed);
                }
            }
            delivered =
                catalog.chat.iter().filter(|(_, c)| !c.deliveries.is_empty() && c.unclaimed.is_empty()).map(|(id, _)| id.clone()).collect();
            catalog.take_writes()
        };
        writes.into_iter().for_each(|(machine, w)| self.send_on(&machine, w));
        for session in delivered {
            self.acknowledge_restored(&session);
        }
        held.iter().for_each(|id| self.release_held(id, None));
    }
}

/// What the sending window's transcript says the session last ran on (`model::ran`), or `Opening` while it has not
/// landed.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::state) enum Ran {
    Known(Option<Pick>),
    Opening,
}

/// Whether the pick a send of `session` replays depends on its file: none was replayed, no host runs, none is stored, and
/// the session does not keep its settings itself.
fn awaits_ran(chat: &SessionChat, doc: &ComposerDoc, session: &SessionId, provider: Option<Provider>) -> bool {
    !chat.replayed && !chat.hosted() && !doc.picks.contains_key(&session_key(session)) && !provider.is_some_and(Provider::keeps_settings)
}

/// `chat`'s held prompts (to `window` when none is), behind the pick its run replays once: none once replayed or
/// while a host runs. `new`: no list holds the session yet.
fn release(
    chat: &mut SessionChat,
    doc: &ComposerDoc,
    session: &SessionId,
    provider: Option<Provider>,
    ran: Option<&Pick>,
    new: bool,
    window: &WindowKey,
) -> Vec<(WindowKey, ChatCommand)> {
    let held = std::mem::take(&mut chat.held);
    let to = held.first().map_or(window, |(w, _)| w).clone();
    let mut out = Vec::new();
    if !chat.replayed && !chat.hosted() {
        let pick = provider.and_then(|p| doc.replay_for(&session_key(session), p, ran, new));
        let commands = pick.zip(provider).map(|(pick, provider)| replay(pick, provider)).unwrap_or_default();
        out.extend(commands.into_iter().map(|c| (to.clone(), c)));
    }
    chat.replayed = true;
    out.extend(held);
    out
}

/// The commands that set a host of `provider` to `pick`, part by part: model, effort, then Claude's ultracode, an
/// explicit off included (it overrides a CLI setting that turns it on).
pub(super) fn replay(pick: &Pick, provider: Provider) -> Vec<ChatCommand> {
    let mut out = Vec::new();
    if let Some(model) = &pick.model {
        out.push(ChatCommand::SetModel { model: Some(model.clone()) });
    }
    if let Some(effort) = &pick.effort {
        out.push(ChatCommand::SetEffort { effort: Some(effort.clone()) });
    }
    if let Some(on) = pick.ultracode.filter(|_| provider == Provider::Claude) {
        out.push(ChatCommand::SetUltracode { on });
    }
    if let Some(on) = pick.fast.filter(|_| provider == Provider::Codex) {
        out.push(ChatCommand::SetFast { on });
    }
    out
}
