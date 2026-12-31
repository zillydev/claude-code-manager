//! First prompts pressed for workspaces that do not exist yet. Each is the app's, not its window's: it goes on as the
//! backend answers, whatever the window shows by then, and leaves here exactly once, as it was pressed. The window that
//! shows its start screen opens the session with it. A quit stops them all, so each stored draft comes back, with the
//! creation its workspace was asked for under.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use ccm_domain::backend::chat::{ChatCommand, SendMode};
use ccm_domain::backend::composer::{ComposerCommand, start_key, tab_key};
use ccm_domain::backend::projects::{ProjectAction, ProjectActionOutcome, WorkspacePrep};
use ccm_domain::backend::{MetaCommand, ProjectsCommand};
use ccm_domain::{MachineId, Provider, SessionId, WindowKey};

use ccm_core::Command;
use ccm_core::hosts::{new_creation_id, new_prompt_id};

use super::{Ran, Shared, WindowEvent, lock};
use crate::state::catalog::Data;
use crate::state::chat::Attached;
use crate::state::chat::lazy::LazyTarget;

/// What a press of Send captured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pressed {
    pub text: String,
    pub images: Vec<Attached>,
    pub tab: Provider,
    /// Its repo has no main copy yet, so opening it clones it.
    pub clones: bool,
    /// The tags the window's list was filtered by, which a new session carries.
    pub tags: Vec<String>,
}

impl Pressed {
    /// Whether a box holding `text` and `images` holds just what was pressed.
    pub fn is(&self, text: &str, images: &[Attached]) -> bool {
        self.text == text.trim() && self.images.iter().map(|a| &a.image).eq(images.iter().map(|a| &a.image))
    }
}

/// How far a first send got.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LazyStep {
    /// The workspace is on its way: seconds or minutes when its repo is cloned for the first time.
    Making { ask: u64 },
    /// `NewSession` is out under `ask`.
    Starting { workspace: WorkspacePrep, ask: u64 },
    /// No workspace stands.
    Failed { error: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirstSend {
    pub target: LazyTarget,
    pub pressed: Arc<Pressed>,
    pub step: LazyStep,
    /// The images its box held when its screen was left; they were pressed with it until then.
    pub left: Vec<Attached>,
    /// What the registry knows its workspace's making by. A send tried again keeps it, in this launch or a later one
    /// (`ComposerDoc::creations`), as an answer can be lost once the workspace is made.
    creation: String,
    window: WindowKey,
}

impl FirstSend {
    /// Its workspace or its session is on its way.
    pub fn under_way(&self) -> bool {
        !matches!(self.step, LazyStep::Failed { .. })
    }
}

/// A session ready for its first prompt.
pub(in crate::state) struct Started {
    pub session: SessionId,
    pub workspace: WorkspacePrep,
    pub send: FirstSend,
}

impl Data {
    fn first_sends_mut(&mut self) -> &mut BTreeMap<String, FirstSend> {
        self.versions.outcomes += 1;
        Arc::make_mut(&mut self.first_sends)
    }

    /// The session the send under `key` waits for, which takes the send out of the catalog.
    fn take_started(&mut self, key: &str) -> Option<Started> {
        let LazyStep::Starting { workspace, ask } = self.first_sends.get(key)?.step.clone() else { return None };
        let session = self.created.iter().find(|(_, made)| made.ask == ask).map(|(id, _)| id.clone())?;
        let send = self.first_sends_mut().remove(key)?;
        Some(Started { session, workspace, send })
    }
}

impl Shared {
    /// Makes `target`'s workspace for what `window` pressed; false while a send of any window is under way there.
    pub(in crate::state) fn press_first(&self, window: &WindowKey, target: LazyTarget, pressed: Arc<Pressed>) -> bool {
        let (ask, key) = (self.next_number(), target.key());
        let LazyTarget { space, repo, kind, automation, .. } = target.clone();
        let creation = {
            let mut catalog = lock(&self.catalog);
            let before = catalog.first_sends.get(&key);
            if before.is_some_and(FirstSend::under_way) {
                return false;
            }
            let stored = || catalog.composer.creation(&key).map(str::to_owned);
            let creation = before.map(|failed| failed.creation.clone()).or_else(stored).unwrap_or_else(new_creation_id);
            let left = pressed.images.clone();
            let send =
                FirstSend { target, pressed, step: LazyStep::Making { ask }, left, creation: creation.clone(), window: window.clone() };
            catalog.first_sends_mut().insert(key.clone(), send);
            creation
        };
        // Stored ahead of the ask, so whatever ends this launch leaves it to the next one.
        self.compose(ComposerCommand::SetCreation { key, id: Some(creation.clone()) });
        let action = ProjectAction::CreateWorkspace { space, repo, kind, automation, creation: Some(creation) };
        self.send_on(&MachineId::Local, Command::Projects(ProjectsCommand::Act { ask, action }));
        self.wake_all(None);
        true
    }

    /// `kind` is the type last chosen for the start screen under `key`: by its chip, by the row that opened it, or by a
    /// press of Send.
    pub(in crate::state) fn choose_kind(&self, key: &str, kind: &str) {
        lock(&self.registry).chosen_kinds.insert(key.to_owned(), kind.to_owned());
    }

    pub(in crate::state) fn chosen_kind(&self, key: &str) -> Option<String> {
        lock(&self.registry).chosen_kinds.get(key).cloned()
    }

    /// Nothing waits under `key`, so the next draft there starts as the default type.
    pub(in crate::state) fn forget_kind(&self, key: &str) {
        lock(&self.registry).chosen_kinds.remove(key);
    }

    /// The send under `key` as it is now.
    pub(in crate::state) fn first_send_at(&self, key: &str) -> Option<FirstSend> {
        lock(&self.catalog).first_sends.get(key).cloned()
    }

    /// The failed send under `key` keeps `images`, which its start screen held when the window left it.
    pub(in crate::state) fn keep_images(&self, key: &str, images: &[Attached]) {
        let mut catalog = lock(&self.catalog);
        if catalog.first_sends.get(key).is_some_and(|s| !s.under_way() && s.left != images)
            && let Some(send) = catalog.first_sends_mut().get_mut(key)
        {
            send.left = images.to_vec();
        }
    }

    /// The prompt of the failed send under `key`, this launch's or an earlier one's, was dropped, so there is nothing left
    /// to try again.
    pub(in crate::state) fn forget_failed(&self, key: &str) {
        {
            let mut catalog = lock(&self.catalog);
            match catalog.first_sends.get(key) {
                Some(send) if send.under_way() => return,
                Some(_) => drop(catalog.first_sends_mut().remove(key)),
                None => {}
            }
        }
        self.forget_creation(key);
    }

    /// The next send under `key` asks for a workspace of its own.
    fn forget_creation(&self, key: &str) {
        if self.composer_doc().creation(key).is_some() {
            self.compose(ComposerCommand::SetCreation { key: key.to_owned(), id: None });
        }
    }

    /// The seat `window` takes as it opens the start screen of `target`, never one another window shows, so no two share a
    /// box. What waits there comes first: its own send under way, then a failed one, then a draft. From `here`, the seat it
    /// already shows, it steps to the next that waits, so each can be reached. A send of another window's goes on alone.
    pub(in crate::state) fn seat(&self, window: &WindowKey, target: &LazyTarget, here: Option<u32>) -> u32 {
        let (doc, sends) = (self.composer_doc(), Arc::clone(&lock(&self.catalog).first_sends));
        let free = |seat: u32| self.showing_start_of(&target.key_at(seat)).iter().all(|w| w == window);
        let send = |seat: u32| sends.get(&target.key_at(seat));
        let rank = |seat: u32| match send(seat) {
            Some(send) if send.under_way() => (send.window == *window).then_some(0),
            Some(_) => Some(1),
            None => Some(2),
        };
        let drafts = doc.drafts.iter().filter(|(_, draft)| !draft.text.trim().is_empty()).map(|(key, _)| key);
        let seats: BTreeSet<u32> = drafts.chain(sends.keys()).filter_map(|key| target.seat_of(key)).filter(|seat| free(*seat)).collect();
        let waiting: Vec<(i32, u32)> = seats.into_iter().filter_map(|seat| Some((rank(seat)?, seat))).collect();
        if let Some(here) = here {
            let others = || waiting.iter().map(|(_, seat)| *seat).filter(|seat| *seat != here);
            return others().find(|seat| *seat > here).or_else(|| others().next()).unwrap_or(here);
        }
        let unused = || (0..).find(|seat| free(*seat) && send(*seat).is_none());
        waiting.iter().min().map(|(_, seat)| *seat).or_else(unused).unwrap_or_default()
    }

    /// The first seat of `target` where nothing waits and no other window is, for a prompt brought there.
    pub(in crate::state) fn empty_seat(&self, window: &WindowKey, target: &LazyTarget) -> u32 {
        let (doc, sends) = (self.composer_doc(), Arc::clone(&lock(&self.catalog).first_sends));
        let empty = |key: &str| doc.draft(key).trim().is_empty() && !sends.contains_key(key);
        let free = |key: &str| self.showing_start_of(key).iter().all(|w| w == window);
        (0..).find(|seat| Some(target.key_at(*seat)).is_some_and(|key| empty(&key) && free(&key))).unwrap_or_default()
    }

    /// `window` shows the start screen whose draft is under `target`; leaving one lets its send go on without it.
    pub(in crate::state) fn showing_start(&self, window: &WindowKey, target: Option<String>) {
        if let Some(slot) = lock(&self.registry).windows.get_mut(window) {
            slot.starting = target;
        }
        self.advance_first_sends();
    }

    /// The app is quitting: no send goes on, and every draft stays stored for the next launch.
    pub(crate) fn stop_first_sends(&self) {
        self.quitting.store(true, Ordering::SeqCst);
    }

    /// The session the start screen under `key` waited for, for the window that shows it.
    pub(in crate::state) fn take_first(&self, window: &WindowKey, key: &str) -> Option<Started> {
        if self.quitting.load(Ordering::SeqCst)
            || !lock(&self.registry).windows.get(window).is_some_and(|s| s.mounted && s.kind.capabilities().hosts_sessions)
        {
            return None;
        }
        lock(&self.catalog).take_started(key)
    }

    /// The model picks made on the start screen under `key` become those of the folder `cwd`'s.
    pub(in crate::state) fn move_picks(&self, key: &str, cwd: &str) {
        let doc = self.composer_doc();
        for provider in Provider::ALL {
            let from = tab_key(key, provider);
            if let Some(pick) = doc.picks.get(&from).cloned() {
                self.compose(ComposerCommand::SetPick { key: start_key(cwd, provider), pick: Some(pick) });
                self.compose(ComposerCommand::SetPick { key: from, pick: None });
            }
        }
    }

    pub(in crate::state) fn showing_start_of(&self, key: &str) -> Vec<WindowKey> {
        let registry = lock(&self.registry);
        registry.windows.iter().filter(|(_, slot)| slot.starting.as_deref() == Some(key)).map(|(k, _)| k.clone()).collect()
    }

    /// The open window a send of `window`'s speaks through: that one, else the one focused last, else any.
    fn stand_in(&self, window: &WindowKey) -> Option<WindowKey> {
        let registry = lock(&self.registry);
        if registry.windows.get(window).is_some_and(|s| s.mounted && s.kind.capabilities().hosts_sessions) {
            Some(window.clone())
        } else {
            registry.mounted_host()
        }
    }

    /// Takes each send as far as the backend's answers let it go. One a window shows the start screen of waits for that
    /// window to take its session (`take_first`).
    pub(super) fn advance_first_sends(&self) {
        if self.quitting.load(Ordering::SeqCst) {
            return;
        }
        let keys: Vec<String> = lock(&self.catalog).first_sends.keys().cloned().collect();
        for key in &keys {
            self.answered(key);
            let shown = !self.showing_start_of(key).is_empty();
            let Some(window) = self.first_send_at(key).and_then(|s| self.stand_in(&s.window)) else { continue };
            if shown {
                self.nudge(key);
                continue;
            }
            let started = lock(&self.catalog).take_started(key);
            if let Some(started) = started {
                self.deliver_first(key, &window, started);
            }
        }
    }

    /// The registry's answer to the send under `key`, once it is in: its session is asked for, or it failed, which a
    /// notice says when no window shows its start screen.
    fn answered(&self, key: &str) {
        let shown = !self.showing_start_of(key).is_empty();
        let next = self.next_number();
        let send = {
            let mut catalog = lock(&self.catalog);
            let Some(LazyStep::Making { ask }) = catalog.first_sends.get(key).map(|s| s.step.clone()) else { return };
            let step = match catalog.answers.get(&ask).cloned() {
                Some(ProjectActionOutcome::Prepared { workspace }) => LazyStep::Starting { workspace, ask: next },
                Some(ProjectActionOutcome::Failed { error }) => LazyStep::Failed { error },
                _ => return,
            };
            let Some(send) = catalog.first_sends_mut().get_mut(key) else { return };
            send.step = step;
            send.clone()
        };
        match send.step {
            LazyStep::Starting { workspace, ask } => self.new_session(&MachineId::Local, workspace.path, ask),
            LazyStep::Failed { error } if !shown => {
                if let Some(window) = self.stand_in(&send.window) {
                    self.deliver(&window, WindowEvent::FirstSendFailed { target: send.target, error });
                }
            }
            LazyStep::Making { .. } | LazyStep::Failed { .. } => {}
        }
        self.wake_all(None);
    }

    /// The windows look again at a session one of them may take: the window it was left to can have closed or moved on.
    fn nudge(&self, key: &str) {
        let mut catalog = lock(&self.catalog);
        if matches!(catalog.first_sends.get(key), Some(FirstSend { step: LazyStep::Starting { ask, .. }, .. })
            if catalog.created.values().any(|made| made.ask == *ask))
        {
            catalog.versions.outcomes += 1;
        }
    }

    /// The captured prompt goes to its session. A draft edited since the press was never sent, so it stays.
    pub(in crate::state) fn deliver_first(&self, key: &str, window: &WindowKey, started: Started) {
        let Started { session, workspace, send } = started;
        let Pressed { text, images, tab, tags, .. } = Arc::unwrap_or_clone(send.pressed);
        self.move_picks(key, &workspace.path);
        self.forget_creation(key);
        if self.composer_doc().draft(key).trim() == text {
            self.compose(ComposerCommand::SetDraft { key: key.to_owned(), text: String::new() });
        }
        if !tags.is_empty() {
            self.edit_meta(MetaCommand::SetTags { session: session.clone(), tags });
        }
        self.first_send(&session, &workspace.path, tab);
        let images = images.into_iter().map(|a| a.image).collect();
        let command = ChatCommand::Send { prompt: new_prompt_id(), text, images, mode: SendMode::Queue };
        self.send_chat(&session, window, command, Ran::Known(None));
    }
}
