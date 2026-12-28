//! "+ New", a start screen's types and Settings' default project over a registry: a new workspace per space and type (and
//! in a repo the query names), the workspaces used last, and every space, repo and workspace a window can start filtered
//! by.

use ccm_domain::MachineId;
use ccm_domain::backend::projects::{Place, RepoRecord};

use super::folders::start_in;
use super::{MenuItem, Pick};
use crate::list::ProjectPick;
use crate::list::paths::absolute;
use crate::list::projects::Folder;
use crate::list::registry::{Label, Project, capitalized, kind_name};
use crate::list::time::ago;
use crate::state::State;
use crate::state::chat::lazy::LazyTarget;

const NEW: &str = "New";
const RECENT_WORKSPACES: &str = "Recent workspaces";
/// The most recent workspaces the menu offers.
const RECENT: usize = 8;

impl State {
    /// "+ New"'s items for `query`: a typed path, a new workspace per space and type and in each repo the query names, the
    /// active workspaces newest first, then the ways to any other folder.
    pub(super) fn new_items(&self, query: &str) -> Vec<MenuItem> {
        let doc = &self.data.work;
        let places = self.data.places();
        let home = places.home(&MachineId::Local);
        let typed = self.menu.query.text.trim();
        let path = (typed.starts_with('/') || typed.starts_with('~')).then(|| absolute(typed, home)).flatten();
        // A folder whose sessions no list shows is not offered; a repo's own offers a new workspace in it.
        let hidden = path.as_ref().filter(|p| self.data.projects.place(p) == Place::Hidden).and_then(|p| doc.repo_at(p));
        // A session started in an automation's workspace is the automation's, which this tab never lists.
        let automated = path.as_ref().and_then(|p| self.data.projects.owner(p)).is_some_and(|w| w.automation);
        let mut items: Vec<MenuItem> = path.iter().filter(|_| hidden.is_none() && !automated).map(|p| start_in(p, home)).collect();

        let fresh = |target: LazyTarget, kind: &str, place: String| {
            let says = format!("{} in {place}", capitalized(&kind_name(kind)));
            MenuItem { section: Some(NEW.to_owned()), ..MenuItem::new(Pick::Lazy(target.of_kind(kind)), says, false) }
        };
        let kinds = doc.spaces.iter().flat_map(|s| s.work_kinds().map(move |k| (s, &k.key)));
        let offered = kinds.map(|(s, kind)| fresh(LazyTarget::space(&s.name), kind, capitalized(&s.name)));
        items.extend(offered.filter(|item| item.label.to_lowercase().contains(query)));
        let typed_in = |r: &RepoRecord| hidden.is_some_and(|h| h.id == r.id);
        let named = |r: &&RepoRecord| {
            let p = Project::Repo(r);
            !doc.is_kb(r) && !p.tucked(doc) && !query.is_empty() && (typed_in(r) || p.matches(&p.name(), query))
        };
        let mut repos: Vec<&RepoRecord> = doc.repos.iter().filter(named).collect();
        repos.sort_by_key(|r| !typed_in(r));
        items.extend(repos.into_iter().filter_map(|r| {
            let target = LazyTarget::repo(r);
            let kind = &target.makes(doc)?.key;
            Some(fresh(target, kind, r.name.clone()))
        }));

        let tallies = self.tallies();
        let tally = |p: Project<'_>| tallies.workspaces.get(p.id()).copied().unwrap_or_default();
        let active = doc.workspaces.iter().filter(|w| !doc.tucked(w));
        let mut recent: Vec<(&str, Project<'_>, Label)> = active
            .map(|w| (w.path.as_str(), Project::Workspace(w), Project::Workspace(w).label(doc, None)))
            .filter(|(_, p, label)| query.is_empty() || p.matches(label, query))
            .collect();
        recent.sort_by_key(|(_, p, _)| std::cmp::Reverse((tally(*p).last_ms, p.created_at_ms())));
        items.extend(recent.into_iter().take(RECENT).map(|(path, p, label)| {
            let item = MenuItem::new(Pick::Folder(Folder::local(path)), label.name, false);
            MenuItem {
                prefix: label.prefix,
                untitled: label.untitled,
                status: tally(p).status,
                section: Some(RECENT_WORKSPACES.to_owned()),
                ..item.detail(tally(p).last_ms.map(|at| ago(self.shared.now_ms(), at)))
            }
        }));
        items.extend(self.elsewhere());
        items
    }

    /// The types of the shown start screen's space, the one it makes checked.
    pub(super) fn kind_items(&self) -> Vec<MenuItem> {
        if self.lazy_kinds().is_empty() {
            return Vec::new();
        }
        let doc = &self.data.projects;
        let Some(target) = self.chat.lazy.as_ref().map(|l| &l.target) else { return Vec::new() };
        let now = target.makes(doc).map(|k| &k.key);
        let kinds = doc.space(&target.space).into_iter().flat_map(|s| s.work_kinds());
        kinds.map(|k| MenuItem::new(Pick::Kind(k.key.clone()), capitalized(&kind_name(&k.key)), Some(&k.key) == now)).collect()
    }

    /// Settings' default project: none, then each space with its repos and workspaces under it.
    pub(in crate::state) fn default_project_items(&self, selected: Option<&ProjectPick>, query: &str) -> Vec<MenuItem> {
        let doc = &self.data.work;
        let item = |pick: ProjectPick, label: Label| {
            let checked = selected == Some(&pick);
            let item = MenuItem::new(Pick::DefaultProject(Some(pick)), label.name, checked);
            MenuItem { prefix: label.prefix, untitled: label.untitled, ..item }
        };
        let mut items = Vec::new();
        if query.is_empty() {
            items.push(MenuItem::new(Pick::DefaultProject(None), "None", selected.is_none()));
        }
        for space in &doc.spaces {
            let all = format!("All of {}", capitalized(&space.name));
            let mut listed = Vec::new();
            let filter = ProjectPick::Space(space.name.clone());
            if all.to_lowercase().contains(query) {
                listed.push(item(filter.clone(), Label::plain(all)));
            }
            let mut projects: Vec<(Project<'_>, Label)> = Project::listed(doc)
                .filter(|p| p.space() == space.name && !p.tucked(doc))
                .map(|p| (p, p.label(doc, Some(&filter))))
                .filter(|(p, label)| p.matches(label, query))
                .collect();
            projects.sort_by_key(|(_, label)| label.text().to_lowercase());
            listed.extend(projects.into_iter().map(|(p, label)| item(ProjectPick::Project(p.id().to_owned()), label)));
            items.extend(listed.into_iter().map(|i| MenuItem { section: Some(capitalized(&space.name)), ..i }));
        }
        items
    }
}
