//! The repo a workspace is listed under, as its ⋯ sets it: which edits it offers, the repos to pick from, and the keys of
//! the list that offers them.

use ccm_domain::backend::projects::{ProjectAction, RepoRecord, WorkspaceRecord};
use rune::{Key, KeyEvent, Tx};

use super::{Asked, Inline, ProjectEdit};
use crate::state::State;

/// A repo a workspace can be linked to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RepoChoice<'a> {
    pub repo: &'a RepoRecord,
    /// It has a worktree in the workspace.
    pub open: bool,
    /// The alias the query matched, when the name did not.
    pub alias: Option<&'a str>,
}

/// The key of `repo`'s item.
pub fn repo_key(repo: &str) -> String {
    format!("repo:{repo}")
}

impl State {
    /// The ⋯'s edits of the repo the active workspace `w` is listed under.
    pub(super) fn link_edits(&self, w: &WorkspaceRecord) -> Vec<ProjectEdit> {
        let doc = &self.data.projects;
        if !doc.takes_repo(w) {
            return Vec::new();
        }
        let linked = doc.repo_of(w).is_some();
        let pick = if linked { ProjectEdit::Relink } else { ProjectEdit::Link };
        let pick = (!self.linkable(w).is_empty()).then_some(pick);
        pick.into_iter().chain(linked.then_some(ProjectEdit::Unlink)).collect()
    }

    /// The active repos of its space `w` is not linked to: those open in it, those landed from it, then the rest, each part
    /// by name.
    pub(in crate::state) fn linkable<'a>(&'a self, w: &'a WorkspaceRecord) -> Vec<RepoChoice<'a>> {
        let doc = &self.data.projects;
        let now = doc.repo_of(w).map(|r| &r.id);
        let offered = |r: &&RepoRecord| r.space == w.space && r.archived_at_ms.is_none() && !doc.is_kb(r) && Some(&r.id) != now;
        let choice = |repo: &'a RepoRecord| RepoChoice { repo, open: w.repos.iter().any(|link| link.repo == repo.id), alias: None };
        let mut choices: Vec<RepoChoice<'_>> = doc.repos.iter().filter(offered).map(choice).collect();
        choices.sort_by_cached_key(|c| (!c.open, !doc.repos_of(w).any(|r| r.id == c.repo.id), c.repo.name.to_lowercase()));
        choices
    }

    /// The repos offered for `workspace` whose name or an alias holds what the field does.
    pub fn repo_choices(&self, workspace: &str) -> Vec<RepoChoice<'_>> {
        let query = self.menu.picker.field.text.trim().to_lowercase();
        let holds = |text: &str| text.to_lowercase().contains(&query);
        let choices = self.data.projects.workspace(workspace).map(|w| self.linkable(w)).unwrap_or_default();
        let found = choices.into_iter().filter_map(|c| {
            if holds(&c.repo.name) {
                return Some(c);
            }
            let alias = c.repo.aliases.iter().find(|a| holds(a))?;
            Some(RepoChoice { alias: Some(alias), ..c })
        });
        found.collect()
    }

    /// Scrolls the repos to the one highlighted, the first after typing.
    pub fn follow_repo(&self, tx: &mut Tx) {
        let Some((workspace, Inline::Repos { cursor })) = &self.menu.picker.inline else { return };
        if let Some(choice) = self.repo_choices(workspace).get(*cursor) {
            tx.scroll_into_view(repo_key(&choice.repo.id));
        }
    }

    /// Lists `workspace` under `repo`, or on its own with none; its row moves there.
    pub fn set_linked_repo(&mut self, workspace: &str, repo: Option<&str>) {
        self.leave_inline();
        let (workspace, repo) = (workspace.to_owned(), repo.map(str::to_owned));
        self.ask_project(ProjectAction::SetLinkedRepo { workspace: workspace.clone(), repo }, Asked::Link { workspace });
    }
}

/// The repo list's keys, all but those its field takes.
pub(super) fn on_repos_key(s: &mut State, project: &str, cursor: usize, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let repos: Vec<String> = s.repo_choices(project).into_iter().map(|c| c.repo.id.clone()).collect();
    let last = repos.len().saturating_sub(1);
    let plain = !(ev.mods.cmd || ev.mods.alt || ev.mods.ctrl);
    let to = match &ev.key {
        Key::Down if plain => (cursor + 1).min(last),
        Key::Up if plain => cursor.min(last).saturating_sub(1),
        Key::Enter if plain => {
            if let Some(repo) = repos.get(cursor.min(last)) {
                s.set_linked_repo(project, Some(repo));
            }
            return true;
        }
        Key::Command(c) if c.eq_ignore_ascii_case(&'k') => {
            s.leave_inline();
            return true;
        }
        _ => return false,
    };
    s.menu.picker.inline = Some((project.to_owned(), Inline::Repos { cursor: to }));
    s.follow_repo(tx);
    true
}
