//! Where a start screen's session goes, changed from its title: the prompt, its images and the model chosen for it move to
//! the new place, and what waits unsent there stays under its own draft.

use ccm_domain::backend::composer::{ComposerCommand, Pick, session_key};
use ccm_domain::{MachineId, Provider, SessionId};

use super::Attached;
use super::lazy::LazyTarget;
use crate::list::ProjectPick;
use crate::list::projects::{Folder, groups};
use crate::list::registry::Project;
use crate::state::State;

/// What a start screen's box and model chip held, on the way to another place.
struct Carried {
    text: String,
    images: Vec<Attached>,
    /// Dropped files still being read.
    files: Vec<String>,
    /// The tab and its pick, when the user chose either there.
    model: Option<(Provider, Option<Pick>)>,
}

impl Carried {
    fn holds_prompt(&self) -> bool {
        !self.text.trim().is_empty() || !self.images.is_empty() || !self.files.is_empty()
    }
}

impl State {
    /// The folder of the new session on the shown start screen, once it has one.
    fn start_folder(&self) -> Option<Folder> {
        let path = self.fresh_session().filter(|_| self.chat.start_screen())?.to_owned();
        Some(Folder { machine: self.active_machine(), path })
    }

    /// Where the shown start screen's session goes, as the selector picks it.
    pub(in crate::state) fn start_pick(&self) -> Option<ProjectPick> {
        if let Some(LazyTarget { space, repo, .. }) = self.chat.lazy.as_ref().map(|l| &l.target) {
            return Some(repo.clone().map_or_else(|| ProjectPick::Space(space.clone()), ProjectPick::Project));
        }
        let folder = self.start_folder()?;
        if folder.machine == MachineId::Local
            && let Some(w) = self.data.projects.owner(&folder.path)
        {
            return Some(ProjectPick::Project(w.id.clone()));
        }
        // Without a registry the selector lists a project by name until one machine holds two of it.
        let named = || groups(&self.data.rows).into_iter().find(|g| g.cwds.contains(&folder) && !g.split());
        let named = if self.has_registry() { None } else { named() };
        Some(named.map_or_else(|| ProjectPick::Dir(folder.clone()), |g| ProjectPick::Name(g.name)))
    }

    /// The start screen's title can change its place: until its send is under way, and never away from an automation.
    pub fn start_moves(&self) -> bool {
        if let Some(lazy) = &self.chat.lazy {
            return !lazy.target.automation && !self.lazy_busy();
        }
        self.start_folder()
            .is_some_and(|f| f.machine != MachineId::Local || !self.data.projects.owner(&f.path).is_some_and(|w| w.automation))
    }

    /// The shown start screen goes to `place`: a new workspace in a space or under a repo, or a workspace's or project's
    /// folder. One put away says so and nothing moves.
    pub(in crate::state) fn move_start_to(&mut self, place: &ProjectPick) {
        let doc = &self.data.projects;
        let repo = match place {
            ProjectPick::Space(space) => return self.move_start(LazyTarget::space(space)),
            ProjectPick::Project(id) => doc.repo(id),
            _ => None,
        };
        if let Some(repo) = repo {
            if let Some(blocker) = self.start_blocker(Project::Repo(repo)).map(|p| p.id().to_owned()) {
                return self.refuse_start(&blocker);
            }
            let target = LazyTarget::repo(repo);
            if target.makes(doc).is_some() {
                self.move_start(target);
            }
            return;
        }
        let newest = || self.data.rows.iter().filter(|r| place.admits(r, self.place_of(r), doc)).find_map(Folder::of);
        if let Some(folder) = place.folder(&self.data.rows, doc).or_else(newest) {
            self.move_start_in(&folder);
        }
    }

    /// The place picked is still opening, and takes the prompt once it has.
    pub(super) fn start_moving(&self) -> bool {
        self.pending_new.is_some_and(|asked| asked.carries)
    }

    /// The shown start screen makes `target` instead.
    pub(in crate::state) fn move_start(&mut self, target: LazyTarget) {
        if !self.start_moves() {
            return;
        }
        // The last place picked wins over one still opening.
        self.pending_new = None;
        self.chat.draft.focused = true;
        if self.chat.lazy.as_ref().is_some_and(|l| target.seat_of(&l.target.key()).is_some()) {
            if let Some(kind) = &target.kind {
                self.set_lazy_kind(kind);
            }
            return;
        }
        let Some(carried) = self.take_start() else { return };
        self.leave_for_lazy();
        let seat =
            if carried.holds_prompt() { self.shared.empty_seat(&self.key, &target) } else { self.shared.seat(&self.key, &target, None) };
        let target = LazyTarget { seat, ..target };
        self.leave_text(target.key(), &carried);
        self.show_lazy(target);
        self.land(carried);
    }

    /// The shown start screen's session starts in `folder` instead, once it exists (`carry_to`).
    fn move_start_in(&mut self, folder: &Folder) {
        if !self.start_moves() {
            return;
        }
        self.chat.draft.focused = true;
        if self.start_folder().as_ref() == Some(folder) {
            self.pending_new = None;
            return;
        }
        self.start_in(&folder.machine, &folder.path, true);
    }

    /// `session`, made for the shown start screen, opens with what that held.
    pub(in crate::state) fn carry_to(&mut self, session: &SessionId) {
        let carried = self.take_start();
        if let Some(carried) = &carried {
            // Stored first, so the folder's own draft finds the box taken and stays the folder's.
            self.leave_text(session_key(session), carried);
        }
        self.select(session);
        if let Some(carried) = carried {
            self.land(carried);
        }
    }

    /// Takes what the shown start screen holds, which leaves nothing waiting there.
    fn take_start(&mut self) -> Option<Carried> {
        let (tab, key) = (self.start_tab()?, self.pick_key()?);
        let pick = self.shared.composer_doc().picks.get(&key).cloned();
        if pick.is_some() {
            self.shared.compose(ComposerCommand::SetPick { key, pick: None });
        }
        let chose = pick.is_some() || tab != self.config().ui.default_new_provider;
        let carried = Carried {
            text: self.chat.draft.text.clone(),
            images: std::mem::take(&mut self.chat.attachments),
            files: std::mem::take(&mut self.chat.files),
            model: chose.then_some((tab, pick)),
        };
        self.set_box(String::new());
        self.store_draft();
        Some(carried)
    }

    /// The carried text becomes the draft under `key`, which the screen about to open there shows.
    fn leave_text(&self, key: String, carried: &Carried) {
        if !carried.text.trim().is_empty() {
            self.shared.compose(ComposerCommand::SetDraft { key, text: carried.text.clone() });
        }
    }

    /// The rest of what was carried, onto the start screen now shown.
    fn land(&mut self, carried: Carried) {
        if let Some((tab, pick)) = carried.model {
            self.show_start_tab(tab);
            // The place may not offer that tab, and the one shown instead runs none of its models.
            let pick = pick.filter(|_| self.start_tab() == Some(tab));
            if let (Some(key), Some(pick)) = (self.pick_key(), pick) {
                self.shared.compose(ComposerCommand::SetPick { key, pick: Some(pick) });
            }
        }
        for image in carried.images {
            self.attach_image(image.name, image.bytes, image.image);
        }
        self.chat.files.extend(carried.files);
        self.chat_files();
        self.chat.draft.focused = true;
    }
}
