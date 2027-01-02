//! One window's chat pane: the box (its text and images swapped per shown session and stored as a draft), ↑/↓
//! recall, the menus over it, the line under it, the notices dismissed and the start screen. What every window shares
//! (the live turn, the cards and their flight, the activity row) is the catalog's `SessionChat`; this module reads it
//! and sends through `Shared`, so each window draws the same session the same way.

mod card_shots;
mod cards;
mod dock;
mod draft;
mod floor;
mod images;
mod keys;
pub mod lazy;
mod menus;
mod model;
mod place;
pub mod reveal;
mod secret;
mod send;
mod stash;
mod tasks;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use ccm_domain::backend::chat::{ChatCommand, ChatInfo, ImageAttachment, PromptId};
use ccm_domain::backend::composer::{ComposerCommand, StashAttachment, folder_key, session_key, start_key, tab_key};
use ccm_domain::machines::focus::escape::KeyFocus;
use ccm_domain::machines::queue::{Recall, return_to_box};
use ccm_domain::machines::request::{ARRIVAL_DWELL_MS, LockInput, SecretBox};
use ccm_domain::{Provider, SessionId};
use rune::{TextEdit, Tx};

pub use dock::{Queued, Start};
pub use floor::DockPart;
pub use keys::{CARD, DOCK, on_composer_key, on_composer_paste, on_window_paste, queue_row};
pub use menus::Slash;
pub use tasks::TasksPanel;

use super::State;
use super::catalog::SessionChat;
use super::moment::{self, Moment};
use super::shared::Ran;
use crate::chat::activity::{row_line, since_tick_ms};
use crate::chat::keys::Held;
use crate::chat::model::Menu as ModelMenu;
use crate::chat::slash::CommandList;
use crate::chat::stash::StashPanel;
use crate::chat::take_back;
use crate::chat::tasks::chip;
use crate::tokens::chat::{CLOCK_TICK, DRAFT_SAVE, STASH_HINT};

/// An image waiting in the box for the next send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attached {
    pub name: Option<String>,
    pub bytes: usize,
    /// Its file among the draft and stash blobs.
    pub blob: String,
    pub image: ImageAttachment,
    /// Its thumbnail in the transcript's image cache.
    pub thumb: u64,
}

/// The line under the box: why a send or a key did nothing, and whether it offers Send anyway.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    pub send_anyway: bool,
}

#[derive(Default)]
pub struct ChatPane {
    /// The box. The view borrows it; its text belongs to `key`'s draft, except while a card holds it (`secret.rs`).
    pub draft: TextEdit,
    /// Who owns the box while a card with a secret question waits, and the draft parked for it.
    secret_box: SecretBox,
    key: Option<String>,
    /// The draft last stored under `key`, and the pause after typing before it is stored again.
    saved: images::Saved,
    save: Option<Moment<()>>,
    pub attachments: Vec<Attached>,
    /// The stored draft's images not in `attachments` yet: still read, or their read failed in a way that may pass.
    restoring: Vec<StashAttachment>,
    /// The line said that one of `restoring` failed to read.
    restore_told: bool,
    /// Dropped image files asked of the backend, by path, until their bytes arrive; a catalog copy older than
    /// `files_asked` (its picture version) still holds an earlier read of them.
    files: Vec<String>,
    files_asked: u64,
    recall: Option<Recall>,
    /// Prompts ↑ took back, oldest first: the box takes their texts together, in this order, once each is back.
    taking: Vec<(PromptId, String)>,
    /// Texts and images handed back that this box took since the user last edited it.
    claimed: Vec<String>,
    claimed_images: Vec<StashAttachment>,
    /// The card this window last showed, so the lock's dwell starts when it is drawn here.
    shown_card: Option<String>,
    card_shots: card_shots::CardShots,
    /// The dock's parts as last laid out, which floor the card and the box in a short pane.
    floors: floor::DockFloors,
    /// This window asked for the shown session's snapshot and waits for it.
    snapshot_asked: bool,
    /// The fold's revision the live tail was last drawn from: another session's events leave the tail alone.
    live_seen: Option<u64>,
    /// The fold's line and box-clear numbers this window already took.
    line_seen: u64,
    clear_seen: u64,
    pub slash: Option<Slash>,
    pub model: Option<ModelMenu>,
    /// The model panel's height with nothing typed, which a search keeps; endless when it filled its room.
    pub model_h: Option<f32>,
    held: Held,
    /// Notices dismissed, by session and the fold's notice number.
    dismissed: BTreeSet<(SessionId, u64)>,
    /// The new session this window shows, until the window leaves it: left before any file lists it, its draft goes
    /// back under its folder's key.
    fresh: Option<Fresh>,
    /// The start screen of a workspace not made yet.
    pub lazy: Option<lazy::LazyScreen>,
    pub keys_open: bool,
    /// The background tasks' panel over the activity row's chip, and the fold's last refused Stop it took.
    pub tasks: Option<TasksPanel>,
    /// The anchored Prompt Stash popover, its brief post-stash confirmation hint, decoded thumbnails and pending blob restore.
    pub stash: Option<StashPanel>,
    pub stash_hint: Option<Moment<()>>,
    stash_thumbs: BTreeMap<String, u64>,
    pending_stash: Option<stash::PendingPop>,
    /// The entry whose last restore was refused for an unreadable image: the next gives its text without it.
    refused_stash: Option<String>,
    stop_seen: u64,
    /// No control had focus when the frame began: a card arriving may give the box focus.
    pub(in crate::state) focus_free: bool,
    /// Shift+Tab gave the waiting card the keys.
    pub card_focused: bool,
    pub line: Option<Line>,
    /// Queued rows opened to their whole text.
    pub queue_open: Vec<PromptId>,
    /// Image files are dragged over the dock.
    pub drop_hover: bool,
    /// The pane below the header as last laid out, which caps the box and the dock and says whether it is narrow.
    pane: [f32; 4],
    /// When a clock on the activity row next shows another figure, and when the shown card's dwell ends, by the
    /// backend's clock.
    tick_at: Option<i64>,
    dwell_until: Option<i64>,
    /// When the shown limit notice's limit resets.
    resets_at: Option<i64>,
}

impl ChatPane {
    pub fn recall(&self) -> Option<&Recall> {
        self.recall.as_ref()
    }

    /// The pane below the header as last laid out (zero before its first layout).
    pub fn pane(&self) -> [f32; 4] {
        self.pane
    }

    /// The new session waits for its first prompt: the dock is centred under its folder.
    pub fn start_screen(&self) -> bool {
        self.fresh.as_ref().is_some_and(|f| !f.sent)
    }
}

/// A new session, by its id and folder, whether a prompt went from its start screen, and the provider tab the start
/// screen shows, which its first prompt runs on.
#[derive(Debug)]
struct Fresh {
    session: SessionId,
    cwd: String,
    sent: bool,
    tab: Provider,
}

impl State {
    /// The shown session's fold, as this window last copied it.
    pub fn chat(&self) -> Option<&SessionChat> {
        self.data.chat_of(self.active.as_ref()?)
    }

    /// The CLI the shown view chats with: a start screen's tab, else the session's; none on a rewound branch, which no
    /// turn extends.
    pub fn chat_provider(&self) -> Option<Provider> {
        if self.transcript.branched() {
            return None;
        }
        self.start_tab().or_else(|| self.shown_provider())
    }

    /// The CLI that wrote the shown session, whether or not this client chats with it.
    pub fn shown_provider(&self) -> Option<Provider> {
        self.data.provider_of(self.active.as_ref()?)
    }

    /// The start screen's provider tab, while the shown session waits for its first prompt.
    pub fn start_tab(&self) -> Option<Provider> {
        let lazy = self.chat.lazy.as_ref().map(|l| l.tab);
        lazy.or_else(|| self.chat.fresh.as_ref().filter(|f| !f.sent).map(|f| f.tab))
    }

    /// What the shown view's CLI offers: a start screen's tab's provider's last word, else the session's fold's.
    pub fn chat_info(&self) -> Option<&ChatInfo> {
        match self.start_tab() {
            Some(tab) => self.data.info_on(&self.active_machine(), tab),
            None => self.chat()?.info.as_ref(),
        }
    }

    /// The machine the shown session runs on; This Mac with none shown.
    pub fn active_machine(&self) -> ccm_domain::MachineId {
        self.active.as_ref().map(|id| self.data.machine_of(id)).unwrap_or_default()
    }

    /// The shown session's `/` commands; only its own host's list is the whole of what its CLI takes.
    pub fn chat_commands(&self) -> Option<CommandList> {
        let own = self.start_tab().is_none() && self.chat().is_some_and(|c| c.own_info);
        crate::chat::slash::list(self.chat_info(), own)
    }

    /// The key the shown session's model choices are stored under: a start screen's folder and tab, else the session.
    pub(super) fn pick_key(&self) -> Option<String> {
        if let Some(lazy) = &self.chat.lazy {
            return Some(tab_key(&lazy.target.key(), lazy.tab));
        }
        match self.chat.fresh.as_ref().filter(|f| !f.sent) {
            Some(f) => Some(start_key(&f.cwd, f.tab)),
            None => self.active.as_ref().map(session_key),
        }
    }

    /// The tab a start screen opens on for `provider`: that one, unless its machine runs none of its sessions.
    pub(super) fn offered_tab(&self, provider: Provider) -> Provider {
        if self.data.runs(&self.active_machine(), provider) { provider } else { Provider::default() }
    }

    /// The start screen shows `provider`'s tab; the draft stays as it is.
    pub fn show_start_tab(&mut self, provider: Provider) {
        let provider = self.offered_tab(provider);
        if let Some(lazy) = &mut self.chat.lazy {
            lazy.tab = provider;
        } else if let Some(fresh) = self.chat.fresh.as_mut().filter(|f| !f.sent) {
            fresh.tab = provider;
        }
    }

    /// Whether the notice the fold holds now was dismissed in this window.
    pub fn notice_dismissed(&self) -> bool {
        let (Some(id), Some(chat)) = (&self.active, self.chat()) else { return false };
        self.chat.dismissed.contains(&(id.clone(), chat.notice_at))
    }

    /// The box moves to the session this window shows now (`was` before): the outgoing draft is stored, the incoming
    /// one restored and a snapshot requested even when a cached fold exists.
    pub(super) fn chat_shown(&mut self, was: Option<SessionId>) {
        if let (Some(from), Some(to)) = (&was, self.active.clone())
            && self.data.rekeyed.get(from) == Some(&to)
        {
            return self.chat_rekeyed(to);
        }
        self.leave_secret();
        self.store_draft();
        if self.chat.fresh.as_ref().is_some_and(|f| Some(&f.session) == was.as_ref()) {
            self.park_fresh();
        }
        self.chat.fresh = None;
        self.leave_lazy();
        let pane = &mut self.chat;
        (pane.recall, pane.shown_card, pane.slash, pane.model, pane.line) = (None, None, None, None, None);
        (pane.stash, pane.stash_hint, pane.pending_stash, pane.refused_stash) = (None, None, None, None);
        // The transcript's image cache these ids point into is cleared on a switch too.
        pane.stash_thumbs.clear();
        pane.card_shots = Default::default();
        pane.taking.clear();
        pane.claimed.clear();
        pane.claimed_images.clear();
        pane.live_seen = None;
        pane.attachments.clear();
        pane.restoring.clear();
        pane.files.clear();
        pane.held.clear();
        pane.keys_open = false;
        self.shared.showing(&self.key, self.active.clone());
        let Some(session) = self.active.clone() else {
            self.chat.key = None;
            return;
        };
        if let Some(cwd) = self.fresh_session() {
            let cwd = cwd.to_owned();
            let sent = self.data.created.get(&session).is_some_and(|c| c.sent);
            let doc = self.shared.composer_doc();
            let tab = self.offered_tab(doc.start_provider(&cwd).unwrap_or(self.config().ui.default_new_provider));
            if !sent {
                self.shared.compose(ComposerCommand::MoveDraft { from: folder_key(&cwd), to: session_key(&session) });
            }
            self.chat.fresh = Some(Fresh { session: session.clone(), cwd, sent, tab });
        }
        self.show_draft(session_key(&session));
        // A line or emptied box the fold numbered before this showing is not news here.
        let now = self.shared.chat_now(&session);
        let seen = |at: Option<u64>| at.unwrap_or(0);
        self.chat.line_seen = seen(now.as_ref().and_then(|c| c.line.as_ref().map(|l| l.0)));
        self.chat.clear_seen = seen(now.as_ref().and_then(|c| c.clear_if.as_ref().map(|c| c.0)));
        self.chat.snapshot_asked = true;
        self.send_chat(ChatCommand::Snapshot);
        self.send_chat(ChatCommand::TakeReturned);
        self.follow_chat();
    }

    /// The CLI renamed the shown session: the box, its menus and recall stay as they are, now under the new id (the
    /// fold already moved what was stored under the old one).
    fn chat_rekeyed(&mut self, to: SessionId) {
        if let Some(fresh) = self.chat.fresh.as_mut() {
            fresh.session = to.clone();
        }
        let key = session_key(&to);
        self.chat.saved = images::Saved::of(&self.shared.composer_doc(), &key);
        self.chat.key = Some(key);
        self.store_draft();
        self.shared.showing(&self.key, Some(to));
        self.follow_chat();
    }

    /// `command` to the shown session's host, from this window.
    pub(super) fn send_chat(&mut self, command: ChatCommand) {
        if let Some(session) = self.active.clone() {
            let ran = if matches!(command, ChatCommand::Send { .. }) { self.ran_for_send() } else { Ran::Known(None) };
            self.shared.send_chat(&session, &self.key, command, ran);
        }
    }

    /// The fold moved: the box takes texts handed back to it, a line or an emptied box the host's answer left, and the
    /// card now at the head of the lock is shown here; the transcript's live tail is drawn again.
    pub(super) fn follow_chat(&mut self) {
        let Some(session) = self.active.clone() else { return };
        let Some(chat) = self.data.chat.get(&session).map(Arc::clone) else { return };
        let unsent = self.data.created.get(&session).is_some_and(|c| !c.sent);
        if let Some(fresh) = self.chat.fresh.as_mut().filter(|f| f.sent && unsent) {
            fresh.sent = false;
        }
        if !chat.needs_snapshot {
            self.chat.snapshot_asked = false;
        } else if !self.chat.snapshot_asked {
            self.chat.snapshot_asked = true;
            self.send_chat(ChatCommand::Snapshot);
        }
        // An answer that reached its CLI leaves the box first, so a draft the card parked comes back alone.
        if let Some((at, text)) = chat.clear_if.as_ref().filter(|(at, _)| *at > self.chat.clear_seen) {
            self.chat.clear_seen = *at;
            if self.chat.draft.text == *text {
                self.set_box(String::new());
                self.store_draft();
            }
        }
        // Before texts are handed back (a card holding the box parks them) and before a card is shown (a parked
        // draft is no early draft).
        self.sync_secret_box();
        // One the queue gives back again was never answered (its connection dropped): nothing waits for it.
        let open = chat.withdrawable();
        self.chat.taking.retain(|(id, _)| !open.contains(id));
        let taken = |id: &PromptId| chat.live.prompts().iter().any(|p| p.prompt == *id && p.is_taken());
        let pending = take_back::waiting(&self.chat.taking, &chat.unclaimed_texts(), taken);
        let hold: Vec<String> = if pending { self.chat.taking.iter().map(|(_, t)| t.clone()).collect() } else { Vec::new() };
        if !chat.unclaimed.is_empty() {
            let order = if pending { Vec::new() } else { std::mem::take(&mut self.chat.taking) };
            let returned = take_back::ordered(self.shared.claim_returned(&session, &self.key, &hold), &order);
            let texts: Vec<String> = returned.iter().map(|r| r.text.clone()).filter(|t| !t.trim().is_empty()).collect();
            if !texts.is_empty() {
                if !self.chat.secret_box.give_back(&texts) {
                    let text = return_to_box(&self.chat.draft.text, &texts);
                    self.set_box(text);
                }
                self.chat.claimed.extend(texts);
            }
            let held = self.chat.attachments.len();
            for image in returned.into_iter().flat_map(|r| r.images) {
                self.attach_image(None, image);
            }
            self.chat.claimed_images.extend(self.chat.attachments[held..].iter().map(Attached::stored));
            // The host lets go of what it handed back only once the draft holds it.
            self.store_draft();
            self.shared.acknowledge_restored(&session);
        }
        if let Some((at, line)) = chat.line.as_ref().filter(|(at, _)| *at > self.chat.line_seen) {
            self.chat.line_seen = *at;
            self.chat.line = Some(Line { text: line.clone(), send_anyway: false });
        }
        self.show_card(&session, &chat);
        self.follow_card_shots();
        self.chat_files();
        self.follow_tasks();
        if self.chat.live_seen != Some(chat.rev) {
            self.chat.live_seen = Some(chat.rev);
            self.follow_live();
        }
    }

    /// The waiting card is drawn in this window: its dwell starts now, and the box's text says whether it is an
    /// early draft.
    fn show_card(&mut self, session: &SessionId, chat: &SessionChat) {
        let head = chat.card().map(|(card, _)| card.id.clone());
        let unshown = chat.card().is_some_and(|(_, state)| state.shown_at.is_none());
        if head == self.chat.shown_card && !unshown {
            return;
        }
        // A card that leaves while it has the keys hands them back to the box.
        if self.chat.shown_card.is_some() && std::mem::take(&mut self.chat.card_focused) {
            self.chat.draft.focused = true;
        }
        if head.is_some() && head != self.chat.shown_card {
            // A typed `/co` is the card's write-in now, not a command to pick; the card takes the dock's keys.
            self.chat.slash = None;
            self.chat.tasks = None;
            self.chat.stash = None;
            // A reader with nothing focused (and nothing open) gets the box, which takes the card's keys.
            let open = !self.overlays.layers().is_empty() || self.chat.model.is_some() || self.chat.keys_open;
            if self.chat.focus_free && self.focus == KeyFocus::Body && !open {
                self.chat.draft.focused = true;
            }
        }
        self.chat.shown_card.clone_from(&head);
        if head.is_some() {
            let now_ms = self.shared.now_ms();
            let input = LockInput::Shown { now_ms: now_ms.max(0).unsigned_abs(), box_text: self.chat.draft.text.clone() };
            self.shared.lock_input(session, &self.key, input);
            self.chat.dwell_until = Some(now_ms.saturating_add_unsigned(ARRIVAL_DWELL_MS));
        }
    }

    /// The window came back to the front: a card it shows is shown afresh, so its dwell starts again.
    pub(super) fn chat_refocused(&mut self) {
        self.chat.shown_card = None;
        self.follow_chat();
    }

    /// The draft's pause, the activity row's 1 Hz clock, the shown card's dwell and a limit's reset: each wakes the window when due;
    /// true when what draws changed.
    pub(super) fn flush_chat(&mut self, now: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        if moment::flush(&mut self.chat.save, DRAFT_SAVE, now, tx) {
            self.store_draft();
        }
        if moment::flush(&mut self.chat.stash_hint, STASH_HINT, now, tx) {
            changed = true;
        }
        let now_ms = self.shared.now_ms();
        let next = self.chat().and_then(|c| {
            let provider = self.chat_provider()?;
            row_line(c.activity.as_ref(), c.phase, c.run, provider, now_ms)?.next_tick_ms(now_ms)
        });
        // A lone task's chip shows its clock between turns.
        let chip = self.chat().and_then(|c| chip(c.background_tasks(), c.busy(), false, now_ms)?.since);
        let next = [next, chip.map(|from| since_tick_ms(from, now_ms))].into_iter().flatten().min();
        let (stop_expired, panel_at) = self.flush_tasks(now_ms);
        changed |= stop_expired;
        let due = |at: Option<i64>| at.is_some_and(|at| now_ms >= at);
        changed |= due(self.chat.tick_at);
        self.chat.tick_at = [next.map(|ms| now_ms + ms), panel_at].into_iter().flatten().min();
        if due(self.chat.dwell_until) {
            self.chat.dwell_until = None;
            changed = true;
        }
        // A usage limit's notice reads differently once the limit resets.
        let resets = self.chat_notice().and_then(|n| n.changes_at_ms);
        changed |= due(self.chat.resets_at);
        self.chat.resets_at = resets;
        let soonest = [self.chat.tick_at, self.chat.dwell_until, resets].into_iter().flatten().min();
        if let Some(at) = soonest {
            let left = Duration::from_millis((at - now_ms).max(1).unsigned_abs());
            tx.wake_after(left.min(CLOCK_TICK));
        }
        changed
    }
}
