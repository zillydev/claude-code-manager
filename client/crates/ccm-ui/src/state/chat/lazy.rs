//! The start screen for a workspace that does not exist yet: "+ New" under a space or a repo opens it at once, and only
//! its first send makes the workspace, with the repo open in it, and starts the session. What was pressed goes on by
//! itself (`shared::first_send`), and what is typed meanwhile stays a draft. A send that fails leaves the text and its
//! images to send again.

use std::borrow::Cow;
use std::sync::Arc;

use ccm_domain::backend::composer::{ComposerCommand, automation_space, lazy_key, lazy_seat};
use ccm_domain::backend::projects::{Place, ProjectsDoc, RepoRecord, WorkspaceKind};
use ccm_domain::machines::queue::return_to_box;
use ccm_domain::{MachineId, Provider, SessionId};

use super::Attached;
use crate::list::ProjectPick;
use crate::list::filter::last_turn_ms;
use crate::list::paths::abbreviate;
use crate::list::registry::{capitalized, kind_name, new_name, workspace_label};
use crate::list::time::ago;
use crate::state::automations::UNTITLED;
pub use crate::state::shared::LazyStep;
use crate::state::shared::Pressed;
use crate::state::{Menu, State, display_name};
use crate::tokens::chat::RECENT_SESSIONS;

/// What the first send makes: a workspace of type `kind` in `space`, with `repo` (its id) open in it. A target's draft and
/// its send are one whatever the type, so switching that keeps both.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LazyTarget {
    pub space: String,
    pub repo: Option<String>,
    /// None until one is chosen: the one work starts as there.
    pub kind: Option<String>,
    /// Which of the start screens open on this target it is, given as one opens (`Shared::seat`).
    pub seat: u32,
    /// It makes an automation, whose type the harness names.
    pub automation: bool,
}

impl LazyTarget {
    pub fn space(name: &str) -> LazyTarget {
        LazyTarget { space: name.to_owned(), repo: None, kind: None, seat: 0, automation: false }
    }

    pub fn repo(repo: &RepoRecord) -> LazyTarget {
        LazyTarget { space: repo.space.clone(), repo: Some(repo.id.clone()), kind: None, seat: 0, automation: false }
    }

    pub fn of_kind(self, kind: &str) -> LazyTarget {
        LazyTarget { kind: Some(kind.to_owned()), ..self }
    }

    pub fn automating(self) -> LazyTarget {
        LazyTarget { automation: true, kind: None, ..self }
    }

    /// What its key takes for its space, so an automation's draft is apart from a workspace's.
    fn keyed(&self) -> Cow<'_, str> {
        if self.automation { automation_space(&self.space).into() } else { self.space.as_str().into() }
    }

    /// The type it makes: under a repo, always the type grouped by repo; else the one chosen while the harness defines
    /// it, or the space's default. Nothing here says an automation's.
    pub fn makes<'a>(&self, doc: &'a ProjectsDoc) -> Option<&'a WorkspaceKind> {
        let space = doc.space(&self.space).filter(|_| !self.automation)?;
        if self.repo.is_some() {
            return space.starting_kind(true);
        }
        self.kind.as_deref().and_then(|key| space.work_kinds().find(|k| k.key == key)).or_else(|| space.starting_kind(false))
    }

    /// What it makes, as an untitled one goes by, and the repo or space that goes in.
    pub fn says(&self, doc: &ProjectsDoc) -> (String, String) {
        let repo = self.repo.as_ref().and_then(|id| doc.repo(id)).map(|r| r.name.clone());
        let name = if self.automation { UNTITLED.to_owned() } else { new_name(self.makes(doc).map_or("workspace", |k| &k.key)) };
        (name, repo.unwrap_or_else(|| capitalized(&self.space)))
    }

    /// What its draft, its picks and its send are kept under.
    pub fn key(&self) -> String {
        self.key_at(self.seat)
    }

    pub fn key_at(&self, seat: u32) -> String {
        lazy_key(&self.keyed(), self.repo.as_deref(), seat)
    }

    /// The seat `key` is of, if it is a start screen's on this target.
    pub fn seat_of(&self, key: &str) -> Option<u32> {
        lazy_seat(&self.keyed(), self.repo.as_deref(), key)
    }
}

/// The lazy start screen this window shows.
#[derive(Debug)]
pub struct LazyScreen {
    pub target: LazyTarget,
    pub(super) tab: Provider,
    /// The user changed the box here since the press, or since the screen opened.
    pub(super) edited: bool,
}

/// What the lazy start screen says over and under its box.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LazyStart {
    /// What the workspace goes by until it is named.
    pub name: String,
    /// The space or repo the workspace goes in.
    pub place: String,
    /// The folder, `<uuid>` standing for its name until it is made.
    pub folder: String,
    /// Nothing was pressed yet, or it failed: the next send makes the folder.
    pub unsent: bool,
    /// The type it makes, and whether that can still be switched.
    pub kind: Option<String>,
    pub switches: bool,
    pub repo: Option<String>,
    /// The latest sessions under the target: id, name, workspace and how long ago they last moved.
    pub recent: Vec<(SessionId, String, String, String)>,
}

impl State {
    /// Opens a start screen of `target` that no other window shows, in place of whatever this one does, its stored draft in
    /// the box.
    pub fn open_lazy(&mut self, target: LazyTarget) {
        let here = self.chat.lazy.as_ref().and_then(|l| target.seat_of(&l.target.key()));
        self.leave_for_lazy();
        let seat = self.shared.seat(&self.key, &target, here);
        self.show_lazy(LazyTarget { seat, ..target });
    }

    /// Whatever the window shows gives way to a lazy start screen, as does a new session still on its way.
    pub(super) fn leave_for_lazy(&mut self) {
        self.dismiss_refused_start();
        self.pending_new = None;
        if self.active.is_some() {
            self.show(None);
        } else {
            self.chat_shown(None);
        }
        self.leave_page();
    }

    /// Shows the start screen of `target` at its seat, once the window left what it showed.
    pub(super) fn show_lazy(&mut self, mut target: LazyTarget) {
        let key = target.key();
        let doc = self.shared.composer_doc();
        let tab = self.offered_tab(doc.last_tab(&key).unwrap_or(self.config().ui.default_new_provider));
        let text = doc.draft(&key).to_owned();
        self.chat.draft.replace_text(text.clone());
        self.chat.draft.focused = true;
        (self.chat.key, self.chat.saved) = (Some(key), text);
        self.shared.showing_start(&self.key, self.chat.key.clone());
        let send = self.shared.first_send_at(&target.key());
        if let Some(send) = send.as_ref().filter(|s| s.under_way()) {
            target.kind.clone_from(&send.target.kind);
        } else if target.repo.is_some() || target.automation {
            target.kind = None;
            self.shared.forget_kind(&target.key());
        } else if let Some(kind) = &target.kind {
            self.shared.choose_kind(&target.key(), kind);
        } else if send.is_some() || !self.chat.draft.text.is_empty() {
            // What waits here, a draft or a send that failed, comes back as the type last chosen for it.
            target.kind = self.shared.chosen_kind(&target.key());
        } else {
            self.shared.forget_kind(&target.key());
        }
        let tab = send.as_ref().filter(|s| s.under_way()).map_or(tab, |s| s.pressed.tab);
        self.chat.lazy = Some(LazyScreen { target, tab, edited: false });
        for image in send.into_iter().flat_map(|send| send.left) {
            self.attach_image(image.name, image.bytes, image.image);
        }
    }

    /// The shown screen's failed send, while the box lacks some of what was pressed.
    fn lazy_lacks(&self) -> Option<Arc<Pressed>> {
        let send = self.data.first_sends.get(&self.chat.lazy.as_ref()?.target.key()).filter(|s| !s.under_way())?;
        let held = |image: &Attached| self.chat.attachments.iter().any(|a| a.image == image.image);
        let whole = self.chat.draft.text.contains(&send.pressed.text) && send.pressed.images.iter().all(held);
        (!whole).then(|| Arc::clone(&send.pressed))
    }

    /// Whether a prompt cleared or changed since it was pressed can be put back.
    pub fn lazy_restores(&self) -> bool {
        self.lazy_lacks().is_some()
    }

    /// Restore prompt: what was pressed is back in the box, ahead of what it holds.
    pub fn restore_pressed(&mut self) {
        let Some(pressed) = self.lazy_lacks() else { return };
        if !self.chat.draft.text.contains(&pressed.text) {
            self.set_box(return_to_box(&self.chat.draft.text, std::slice::from_ref(&pressed.text)));
            self.store_draft();
        }
        for image in &pressed.images {
            if !self.chat.attachments.iter().any(|a| a.image == image.image) {
                self.attach_image(image.name.clone(), image.bytes, image.image.clone());
            }
        }
        self.chat.draft.focused = true;
    }

    pub fn lazy_step(&self) -> Option<&LazyStep> {
        self.data.first_sends.get(&self.chat.lazy.as_ref()?.target.key()).map(|s| &s.step)
    }

    /// The send under way clones its repo first.
    pub fn lazy_clones(&self) -> bool {
        self.chat.lazy.as_ref().and_then(|l| self.data.first_sends.get(&l.target.key())).is_some_and(|s| s.pressed.clones)
    }

    /// The box holds a prompt already on its way, and nothing the user has yet to send.
    pub fn lazy_sending(&self) -> bool {
        let send = self.chat.lazy.as_ref().and_then(|l| self.data.first_sends.get(&l.target.key())).filter(|s| s.under_way());
        send.is_some_and(|s| s.pressed.is(&self.chat.draft.text, &self.chat.attachments))
    }

    /// A send would meet one already under way.
    pub fn lazy_busy(&self) -> bool {
        matches!(self.lazy_step(), Some(LazyStep::Making { .. } | LazyStep::Starting { .. }))
    }

    /// The window leaves the lazy screen: a send under way goes on without it.
    pub(super) fn leave_lazy(&mut self) {
        self.keep_failed();
        if self.chat.lazy.take().is_some() {
            self.shared.showing_start(&self.key, None);
        }
    }

    /// The screen's failed send keeps the images the box holds, or is over with when the box holds nothing.
    pub(super) fn keep_failed(&self) {
        let Some(screen) = &self.chat.lazy else { return };
        if !self.box_has_content() {
            self.shared.forget_failed(&screen.target.key());
        } else {
            self.shared.keep_images(&screen.target.key(), &self.chat.attachments);
        }
    }

    /// The shown start screen's target as its send has it, or as the next one will.
    fn lazy_making(&self) -> Option<&LazyTarget> {
        let target = &self.chat.lazy.as_ref()?.target;
        Some(self.data.first_sends.get(&target.key()).filter(|s| s.under_way()).map_or(target, |s| &s.target))
    }

    /// What the shown start screen makes, as `LazyTarget::says`.
    pub fn lazy_says(&self) -> Option<(String, String)> {
        Some(self.lazy_making()?.says(&self.data.projects))
    }

    /// The types the start screen can switch to; none under a repo (which always makes the type grouped by repo) or
    /// once its send is under way.
    pub fn lazy_kinds(&self) -> Vec<&WorkspaceKind> {
        let doc = &self.data.projects;
        let Some(target) = self.chat.lazy.as_ref().map(|l| &l.target).filter(|t| t.repo.is_none() && !t.automation && !self.lazy_busy())
        else {
            return Vec::new();
        };
        let now = target.makes(doc).map(|k| &k.key);
        doc.space(&target.space).into_iter().flat_map(|s| s.work_kinds()).filter(|k| Some(&k.key) != now).collect()
    }

    /// The type chip: its menu, while there is another type to switch to.
    pub fn press_kind(&mut self) {
        if !self.lazy_kinds().is_empty() {
            self.open_menu(Menu::Kind);
        }
    }

    pub fn set_lazy_kind(&mut self, kind: &str) {
        if !self.lazy_busy()
            && let Some(screen) = &mut self.chat.lazy
            && screen.target.repo.is_none()
        {
            screen.target.kind = Some(kind.to_owned());
            self.shared.choose_kind(&screen.target.key(), kind);
        }
    }

    /// The repo was archived after the screen opened: a workspace under it would start out of sight, so a notice offers
    /// the repo back and the draft stays in the box.
    fn lazy_refused(&mut self) -> bool {
        let repo = self.chat.lazy.as_ref().and_then(|l| l.target.repo.as_ref()).and_then(|id| self.data.projects.repo(id));
        let Some(archived) = repo.filter(|r| r.archived_at_ms.is_some()).map(|r| r.id.clone()) else { return false };
        self.refuse_start(&archived);
        true
    }

    /// Sends the box, which `submit_as` found fit to send.
    pub(super) fn lazy_send(&mut self) {
        let Some((target, tab)) = self.chat.lazy.as_ref().map(|l| (l.target.clone(), l.tab)) else { return };
        if self.lazy_busy() || self.lazy_refused() {
            return;
        }
        self.store_draft();
        self.settle_report(&target.key());
        // Sent as the chip shows it, whatever the harness makes the default by then.
        let target = LazyTarget { kind: target.makes(&self.data.projects).map(|k| k.key.clone()), ..target };
        if let Some(kind) = &target.kind {
            self.shared.choose_kind(&target.key(), kind);
        }
        let repo = target.repo.as_ref().and_then(|id| self.data.projects.repo(id));
        let pressed = Pressed {
            clones: repo.is_some_and(|r| !std::path::Path::new(&r.path).exists()),
            text: self.chat.draft.text.trim().to_owned(),
            images: self.chat.attachments.clone(),
            tab,
            tags: self.filters.tags.iter().cloned().collect(),
        };
        if self.shared.press_first(&self.key, target, Arc::new(pressed))
            && let Some(screen) = &mut self.chat.lazy
        {
            screen.edited = false;
        }
    }

    /// A first send this window or a closed one pressed failed out of sight; its start screen holds it to try again.
    pub(in crate::state) fn first_send_failed(&mut self, target: &LazyTarget, error: &str) {
        let (_, place) = target.says(&self.data.projects);
        let says = format!("Couldn’t create the workspace in {place}. Your prompt is kept under + New there.\n{error}");
        self.report(target.key(), true, says);
    }

    /// The session the shown lazy screen waits for exists: what was pressed goes to it and it opens here, with what the
    /// user changed in this box since as its draft.
    pub(in crate::state) fn follow_lazy(&mut self) {
        let Some(key) = self.chat.lazy.as_ref().map(|l| l.target.key()) else { return };
        let Some(started) = self.shared.take_first(&self.key, &key) else { return };
        self.store_draft();
        let edited = self.chat.lazy.take().is_some_and(|screen| screen.edited);
        let images = std::mem::take(&mut self.chat.attachments);
        let text = self.chat.draft.text.clone();
        let left = (edited && !started.send.pressed.is(&text, &images)).then_some((text, images));
        self.chat.key = None;
        self.shared.showing_start(&self.key, None);
        let session = started.session.clone();
        self.shared.deliver_first(&key, &self.key, started);
        if left.is_some() {
            self.shared.compose(ComposerCommand::SetDraft { key, text: String::new() });
        }
        // The session opens as one whose first prompt went.
        if let Some(data) = self.shared.data_since(self.seen) {
            self.data = data;
        }
        self.select(&session);
        if let Some((text, images)) = left {
            self.set_box(text);
            self.store_draft();
            for image in images {
                self.attach_image(image.name, image.bytes, image.image);
            }
        }
        self.chat.draft.focused = true;
    }

    /// What the shown lazy start screen says.
    pub fn lazy_start_facts(&self) -> Option<LazyStart> {
        let target = self.lazy_making()?;
        let doc = &self.data.projects;
        let space = doc.space(&target.space);
        let repo = target.repo.as_ref().and_then(|id| doc.repo(id)).map(|r| r.name.clone());
        let under = match &target.repo {
            Some(id) => ProjectPick::Project(id.clone()),
            None => ProjectPick::Space(target.space.clone()),
        };
        let now = self.shared.now_ms();
        let mut rows: Vec<_> = self
            .data
            .rows
            .iter()
            .filter(|r| self.workers.is_apart(&r.id) == target.automation && under.admits(r, self.place_of(r), doc))
            .collect();
        rows.sort_by_key(|r| std::cmp::Reverse(last_turn_ms(r)));
        let recent = rows.into_iter().take(RECENT_SESSIONS).map(|r| {
            let name = display_name(r, self.data.meta.sessions.get(r.id.as_str())).0;
            let workspace = match self.place_of(r) {
                Place::Workspace(w) => workspace_label(doc, w, Some(&under)).name,
                _ => String::new(),
            };
            (r.id.clone(), name, workspace, ago(now, last_turn_ms(r)))
        });
        let home = self.data.home_of(&MachineId::Local);
        let step = self.lazy_step();
        let folder = match step {
            Some(LazyStep::Starting { workspace, .. }) => abbreviate(&workspace.path, home),
            _ => format!("{}/w/<uuid>", abbreviate(space.map_or("", |s| s.root.as_str()), home)),
        };
        let (name, place) = target.says(doc);
        Some(LazyStart {
            name,
            place,
            kind: target.makes(doc).map(|k| kind_name(&k.key)),
            switches: !self.lazy_kinds().is_empty(),
            folder,
            unsent: !self.lazy_busy(),
            repo,
            recent: recent.collect(),
        })
    }
}
