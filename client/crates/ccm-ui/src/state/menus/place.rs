//! The menu under a start screen's title: every repo, workspace, space and folder its session can go to instead, the one it
//! is in checked. The sidebar's filter neither narrows it nor moves with it.

use std::cmp::Reverse;
use std::collections::HashMap;

use ccm_domain::backend::projects::RepoRecord;

use super::{MenuItem, Pick};
use crate::list::registry::capitalized;
use crate::list::time::ago;
use crate::state::State;
use crate::state::chat::StartPlace;
use crate::state::chat::lazy::LazyTarget;

const REPOS: &str = "Repos · a new workspace";
const NO_REPO: &str = "No repo";
/// The most repos and workspaces it lists before anything is typed; typing finds every other.
const LISTED: usize = 5;
const FOUND: usize = 8;

impl State {
    pub(super) fn place_items(&self, query: &str) -> Vec<MenuItem> {
        let mut items = if self.has_registry() { self.registry_places(query) } else { self.folder_items(query, None) };
        let now = self.start_place();
        for item in &mut items {
            item.checked = match (&now, &item.pick) {
                (Some(StartPlace::Folder(now)), Pick::Folder(folder)) => now == folder,
                (Some(StartPlace::Lazy(now)), Pick::Lazy(target)) => {
                    let kind = |t: &LazyTarget| t.makes(&self.data.work).map(|k| k.key.clone());
                    (&now.space, &now.repo) == (&target.space, &target.repo) && kind(now) == kind(target)
                }
                _ => false,
            };
        }
        items
    }

    fn registry_places(&self, query: &str) -> Vec<MenuItem> {
        let (path, typed_in) = self.typed_path();
        let mut items: Vec<MenuItem> = path.into_iter().collect();
        items.extend(self.repo_places(query, typed_in.map(|r| r.id.as_str())));
        items.extend(self.recent_workspaces(query, if query.is_empty() { LISTED } else { FOUND }));
        items.extend(self.fresh_items(query, NO_REPO));
        items.extend(self.elsewhere());
        items
    }

    /// The repos a new workspace can start under: the one the screen is on, then by their newest session.
    fn repo_places(&self, query: &str, typed_in: Option<&str>) -> Vec<MenuItem> {
        let doc = &self.data.work;
        let typed = typed_in.and_then(|id| doc.repo(id));
        let mut repos = self.repos_to_start_in(query, typed);
        let tallies = self.work_tallies();
        let mut moved: HashMap<&str, i64> = HashMap::new();
        for w in &doc.workspaces {
            let last = tallies.workspaces.get(&w.id).and_then(|t| t.last_ms);
            if let (Some(repo), Some(last)) = (doc.repo_of(w), last) {
                let newest = moved.entry(&repo.id).or_insert(last);
                *newest = last.max(*newest);
            }
        }
        let now = match self.start_place() {
            Some(StartPlace::Lazy(target)) => target.repo.clone(),
            _ => None,
        };
        repos.sort_by_cached_key(|(r, _)| (now.as_ref() != Some(&r.id), Reverse(moved.get(r.id.as_str()).copied()), r.name.to_lowercase()));
        if query.is_empty() {
            repos.truncate(LISTED);
        }
        let twin = |name: &str| doc.repos.iter().filter(|r| r.name == name).count() > 1;
        let row = |(r, target): (&RepoRecord, LazyTarget)| {
            let item = MenuItem::new(Pick::Lazy(target), r.name.clone(), false);
            let last = moved.get(r.id.as_str()).map(|at| ago(self.shared.now_ms(), *at));
            MenuItem { prefix: twin(&r.name).then(|| capitalized(&r.space)), section: Some(REPOS.to_owned()), ..item.detail(last) }
        };
        repos.into_iter().map(row).collect()
    }
}
