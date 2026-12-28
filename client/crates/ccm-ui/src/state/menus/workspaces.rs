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

/// A new workspace of type `kind` for `target`, which goes in `place`.
fn fresh(target: LazyTarget, kind: &str, place: &str, section: &str) -> MenuItem {
    let says = format!("{} in {place}", capitalized(&kind_name(kind)));
    MenuItem { section: Some(section.to_owned()), ..MenuItem::new(Pick::Lazy(target.of_kind(kind)), says, false) }
}

impl State {
    /// "+ New"'s items for `query`: a typed path, a new workspace per space and type and in each repo the query names, the
    /// active workspaces newest first, then the ways to any other folder.
    pub(super) fn new_items(&self, query: &str) -> Vec<MenuItem> {
        let doc = &self.data.work;
        let (path, typed_in) = self.typed_path();
        let mut items: Vec<MenuItem> = path.into_iter().collect();
        items.extend(self.fresh_items(query, NEW));
        let mut repos = if query.is_empty() { Vec::new() } else { self.repos_to_start_in(query, typed_in) };
        repos.sort_by_key(|(r, _)| typed_in.is_none_or(|t| t.id != r.id));
        items.extend(repos.into_iter().filter_map(|(r, target)| {
            let kind = target.makes(doc)?.key.clone();
            Some(fresh(target, &kind, &r.name, NEW))
        }));
        items.extend(self.recent_workspaces(query, RECENT));
        items.extend(self.elsewhere());
        items
    }

    /// The typed path's row, and the repo whose main copy it names, which offers a new workspace in place of that row.
    pub(super) fn typed_path(&self) -> (Option<MenuItem>, Option<&RepoRecord>) {
        let places = self.data.places();
        let home = places.home(&MachineId::Local);
        let typed = self.menu.query.text.trim();
        let Some(path) = (typed.starts_with('/') || typed.starts_with('~')).then(|| absolute(typed, home)).flatten() else {
            return (None, None);
        };
        // A folder whose sessions no list shows is not offered.
        if self.data.projects.place(&path) == Place::Hidden
            && let Some(repo) = self.data.work.repo_at(&path)
        {
            return (None, Some(repo));
        }
        // A session started in an automation's workspace is the automation's, which this tab never lists.
        let automated = self.data.projects.owner(&path).is_some_and(|w| w.automation);
        ((!automated).then(|| start_in(&path, home)), None)
    }

    /// A new workspace per space and type, under `section`.
    pub(super) fn fresh_items(&self, query: &str, section: &str) -> Vec<MenuItem> {
        let kinds = self.data.work.spaces.iter().flat_map(|s| s.work_kinds().map(move |k| (s, &k.key)));
        let offered = kinds.map(|(s, kind)| fresh(LazyTarget::space(&s.name), kind, &capitalized(&s.name), section));
        offered.filter(|item| item.label.to_lowercase().contains(query)).collect()
    }

    /// The active repos `query` names, or whose main copy was `typed_in`, that a workspace can start under.
    pub(super) fn repos_to_start_in(&self, query: &str, typed_in: Option<&RepoRecord>) -> Vec<(&RepoRecord, LazyTarget)> {
        let doc = &self.data.work;
        let named = |r: &&RepoRecord| {
            let p = Project::Repo(r);
            !doc.is_kb(r) && !p.tucked(doc) && (typed_in.is_some_and(|t| t.id == r.id) || p.matches(&p.name(), query))
        };
        let targets = doc.repos.iter().filter(named).map(|r| (r, LazyTarget::repo(r)));
        targets.filter(|(_, target)| target.makes(doc).is_some()).collect()
    }

    /// The `most` active workspaces used last that `query` names.
    pub(super) fn recent_workspaces(&self, query: &str, most: usize) -> Vec<MenuItem> {
        let doc = &self.data.work;
        let tallies = self.work_tallies();
        let tally = |p: Project<'_>| tallies.workspaces.get(p.id()).copied().unwrap_or_default();
        let active = doc.workspaces.iter().filter(|w| !doc.tucked(w));
        let mut recent: Vec<(&str, Project<'_>, Label)> = active
            .map(|w| (w.path.as_str(), Project::Workspace(w), Project::Workspace(w).label(doc, None)))
            .filter(|(_, p, label)| query.is_empty() || p.matches(label, query))
            .collect();
        recent.sort_by_key(|(_, p, _)| std::cmp::Reverse((tally(*p).last_ms, p.created_at_ms())));
        let row = |(path, p, label): (&str, Project<'_>, Label)| {
            let item = MenuItem::new(Pick::Folder(Folder::local(path)), label.name, false);
            MenuItem {
                prefix: label.prefix,
                untitled: label.untitled,
                status: tally(p).status,
                section: Some(RECENT_WORKSPACES.to_owned()),
                ..item.detail(tally(p).last_ms.map(|at| ago(self.shared.now_ms(), at)))
            }
        };
        recent.into_iter().take(most).map(row).collect()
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
