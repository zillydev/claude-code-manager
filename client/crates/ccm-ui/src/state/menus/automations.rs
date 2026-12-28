//! The Automations tab's menus: where "+ New" can start one, and what an open automation's ⋯ does.

use super::{MenuItem, Pick};
use crate::list::registry::{Project, capitalized};
use crate::state::State;
use crate::state::chat::lazy::LazyTarget;

impl State {
    /// "+ New"'s places for `query`: each space, then each repo by its name or an alias.
    pub(super) fn new_automation_items(&self, query: &str) -> Vec<MenuItem> {
        let doc = &self.data.projects;
        let item = |target: LazyTarget, label: String, section: &str| {
            let item = MenuItem::new(Pick::Lazy(target.automating()), label, false);
            MenuItem { section: Some(section.to_owned()), ..item }
        };
        let spaces = doc.spaces.iter().map(|s| item(LazyTarget::space(&s.name), capitalized(&s.name), "Spaces"));
        let mut items: Vec<MenuItem> = spaces.filter(|i| i.label.to_lowercase().contains(query)).collect();
        let named = |p: &Project<'_>| p.matches(&p.name(), query);
        let mut repos: Vec<_> =
            doc.repos.iter().filter(|r| !doc.is_kb(r) && r.archived_at_ms.is_none() && named(&Project::Repo(r))).collect();
        repos.sort_by_cached_key(|r| r.name.to_lowercase());
        items.extend(repos.into_iter().map(|r| {
            let space = (doc.spaces.len() > 1).then(|| capitalized(&r.space));
            item(LazyTarget::repo(r), r.name.clone(), "Repos").detail(space)
        }));
        items
    }

    /// The shown automation's ⋯.
    pub(super) fn automation_items(&self) -> Vec<MenuItem> {
        let zed = MenuItem::new(Pick::AutomationZed, "Open in Zed", false);
        let mut items: Vec<MenuItem> = vec![zed];
        items.extend(self.automation_edits().into_iter().map(|edit| MenuItem::new(Pick::Automation(edit), edit.label(), false)));
        if let Some(away) = items.last_mut().filter(|i| matches!(&i.pick, Pick::Automation(edit) if edit.key() == "project-archive")) {
            away.divider = true;
        }
        items
    }

    /// The repos it can be listed under, those open in it first.
    pub(super) fn automation_repo_items(&self, query: &str) -> Vec<MenuItem> {
        let shown = self.automation_page().and_then(|p| self.data.projects.workspace(p.automation()));
        let choices = shown.map(|w| self.linkable(w)).unwrap_or_default();
        let holds = |text: &str| text.to_lowercase().contains(query);
        let found = choices.into_iter().filter(|c| holds(&c.repo.name) || c.repo.aliases.iter().any(|a| holds(a)));
        found
            .map(|c| {
                let item = MenuItem::new(Pick::LinkRepo(c.repo.id.clone()), c.repo.name.clone(), false);
                item.detail(c.open.then(|| "open".to_owned()))
            })
            .collect()
    }
}
