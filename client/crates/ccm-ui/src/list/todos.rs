//! A Todos window's list: the todos a filter admits, grouped under claims, spaces, repos or the days they were
//! finished, sub-todos nested under their parents. An order keeps its rows where they are while todos change under it,
//! until the window sorts afresh.

use std::collections::{BTreeMap, BTreeSet};

use ccm_domain::backend::projects::{ProjectsDoc, WorkspaceRecord};
use ccm_domain::backend::todos::{TodoItem, TodoScope};

use super::registry::capitalized;
use crate::search::calendar::Day;

mod tree;
mod when;
mod who;
pub(crate) use tree::Nest;
pub use tree::{Leaf, Listed, Progress, Tree};
pub use when::{clock, dated, day_head, day_of, midnight};
pub use who::{Actor, ClaimSays, actor, claim_says};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Claimed,
    /// A space's todos in no repo.
    Loose(String),
    /// A repo of a space, by id.
    Repo(String, String),
    /// Every unclaimed todo, where the scope is one repo or workspace.
    Open,
    Day(Day),
    /// A month before this one.
    Month(i32, u8),
}

impl Group {
    pub(crate) fn space(&self) -> Option<&str> {
        match self {
            Group::Loose(space) | Group::Repo(space, _) => Some(space),
            _ => None,
        }
    }
}

/// Which todos have a row at the top level, group by group.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Order(pub Vec<(Group, Vec<String>)>);

/// What an order groups by.
pub struct Grouping<'a> {
    pub projects: &'a ProjectsDoc,
    pub scope: &'a TodoScope,
    /// The Done tab's: by the day finished.
    pub dated: bool,
    pub today: Option<Day>,
    /// The wall clock's minutes ahead of UTC at a moment.
    pub offset: &'a dyn Fn(i64) -> i32,
}

/// The repo `item` counts under: its own, or the one its workspace is listed under.
pub fn repo_of<'a>(item: &'a TodoItem, projects: &'a ProjectsDoc) -> Option<&'a str> {
    let workspace = || projects.workspace(item.workspace.as_deref()?)?.linked_repo.as_deref();
    item.repo.as_deref().or_else(workspace)
}

/// Whether `scope` can cover several repos.
fn spans_repos(scope: &TodoScope) -> bool {
    matches!(scope, TodoScope::All | TodoScope::Space(_))
}

impl Grouping<'_> {
    fn group(&self, item: &TodoItem) -> Group {
        if let Some(at) = item.done_at_ms.filter(|_| self.dated) {
            let Some(day) = day_of(at, self.offset) else { return Group::Open };
            let this_month = self.today.is_none_or(|t| (t.year, t.month) <= (day.year, day.month));
            let yesterday = self.today.and_then(Day::before) == Some(day);
            return if this_month || yesterday { Group::Day(day) } else { Group::Month(day.year, day.month) };
        }
        if item.claimed_by.is_some() {
            return Group::Claimed;
        }
        if !spans_repos(self.scope) {
            return Group::Open;
        }
        match repo_of(item, self.projects) {
            Some(repo) => Group::Repo(item.space.clone(), repo.to_owned()),
            None => Group::Loose(item.space.clone()),
        }
    }
}

impl Order {
    /// `items`, each group's already in order, under their groups: claims, then by space its own todos and its repos, the
    /// fullest by `count` first, or the days finished, newest first.
    pub fn of(items: &[&TodoItem], by: &Grouping<'_>, count: impl Fn(&str) -> usize) -> Order {
        let mut groups: BTreeMap<Group, Vec<String>> = BTreeMap::new();
        for item in items {
            groups.entry(by.group(item)).or_default().push(item.id.clone());
        }
        let mut groups: Vec<_> = groups.into_iter().collect();
        let space_at = |space: &str| by.projects.spaces.iter().position(|s| s.name == space).unwrap_or(usize::MAX);
        let name = |repo: &str| by.projects.repo(repo).map(|r| r.name.to_lowercase()).unwrap_or_default();
        groups.sort_by_cached_key(|(group, ids)| match group {
            Group::Claimed => (0, 0, String::new(), 0, 0, String::new()),
            Group::Loose(space) => (1, space_at(space), space.clone(), 0, 0, String::new()),
            Group::Repo(space, repo) => {
                (1, space_at(space), space.clone(), 1, -(ids.iter().map(|id| count(id)).sum::<usize>() as i64), name(repo))
            }
            Group::Open => (2, 0, String::new(), 0, 0, String::new()),
            Group::Day(d) => (3, 0, String::new(), 0, -d.index(), String::new()),
            Group::Month(year, month) => (4, 0, String::new(), 0, -(i64::from(*year) * 12 + i64::from(*month)), String::new()),
        });
        Order(groups)
    }

    /// Takes what `fresh` lists without moving what this one already does: what left goes, and what came stands where
    /// `fresh` has it among its neighbours.
    pub fn follow(&mut self, fresh: &Order) {
        let listed: BTreeSet<&String> = fresh.0.iter().flat_map(|(_, ids)| ids).collect();
        self.0.iter_mut().for_each(|(_, ids)| ids.retain(|id| listed.contains(id)));
        let held: BTreeSet<String> = self.0.iter().flat_map(|(_, ids)| ids).cloned().collect();
        for (at, (group, ids)) in fresh.0.iter().enumerate() {
            if ids.iter().all(|id| held.contains(id)) {
                continue;
            }
            let here = self.0.iter().position(|(g, _)| g == group).unwrap_or_else(|| {
                let above = fresh.0[..at].iter().rev().find_map(|(g, _)| self.0.iter().position(|(own, _)| own == g));
                let to = above.map_or(0, |i| i + 1);
                self.0.insert(to, (group.clone(), Vec::new()));
                to
            });
            let own = &mut self.0[here].1;
            for (n, id) in ids.iter().enumerate().filter(|(_, id)| !held.contains(*id)) {
                let above = ids[..n].iter().rev().find_map(|a| own.iter().position(|o| o == a));
                own.insert(above.map_or(0, |i| i + 1), id.clone());
            }
        }
        self.0.retain(|(_, ids)| !ids.is_empty());
    }

    pub fn group_of(&self, id: &str) -> Option<&Group> {
        self.0.iter().find(|(_, ids)| ids.iter().any(|i| i == id)).map(|(g, _)| g)
    }
}

/// What was folded or unfolded by hand.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Folds {
    /// All spaces and the first repo start open.
    pub groups: BTreeMap<Fold, bool>,
    /// A search or tag opens matching groups until the user folds them.
    pub filtered_groups: BTreeMap<Fold, bool>,
    /// The todos whose sub-todos show.
    pub todos: BTreeSet<String>,
    /// The same under a search or a tag, until the filters change.
    pub peeked: BTreeMap<String, bool>,
}

impl Folds {
    fn group_open(&self, of: &Fold, narrowed: bool, default: bool) -> bool {
        if narrowed { self.filtered_groups.get(of).copied().unwrap_or(true) } else { self.groups.get(of).copied().unwrap_or(default) }
    }

    pub(crate) fn set_group(&mut self, of: Fold, narrowed: bool, open: bool) {
        let groups = if narrowed { &mut self.filtered_groups } else { &mut self.groups };
        groups.insert(of, open);
    }
}

/// What a row that folds stands for.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fold {
    Space(String),
    Repo(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    NoRepo { space: String, count: usize },
    Head { says: String, count: usize },
    Fold { of: Fold, says: String, count: usize, open: bool },
    Todo(Leaf),
}

impl Row {
    pub fn key(&self) -> String {
        match self {
            Row::Fold { of: Fold::Space(space), .. } => format!("todos-space:{space}"),
            Row::NoRepo { space, .. } => format!("todos-loose:{space}"),
            Row::Head { says, .. } => format!("todos-head:{says}"),
            Row::Fold { of: Fold::Repo(id), .. } => format!("todos-repo:{id}"),
            Row::Todo(leaf) if leaf.again => format!("todo-again:{}", leaf.id),
            Row::Todo(leaf) => todo_key(&leaf.id),
        }
    }
}

/// The row a todo unfolds from.
pub fn todo_key(id: &str) -> String {
    format!("todo:{id}")
}

/// `order`'s rows as `folds` leaves them, with what `listed` has of `tree` nested under each. Search results start expanded.
pub fn rows(order: &Order, folds: &Folds, tree: &Tree, listed: &Listed, by: &Grouping<'_>) -> Vec<Row> {
    let nest = Nest::new(order.0.iter().flat_map(|(_, ids)| ids).map(String::as_str), tree, listed, folds);
    let mut out = Vec::new();
    let shown: Vec<_> = order
        .0
        .iter()
        .filter_map(|(group, ids)| {
            let ids: Vec<_> = ids.iter().filter(|id| nest.is_top(id)).collect();
            let count = ids.iter().map(|id| nest.count(id)).sum::<usize>();
            (!ids.is_empty()).then_some((group, ids, count))
        })
        .collect();
    // Hiding the first space must not expand a repo in another space.
    let first = shown.iter().find_map(|(group, _, _)| match group {
        Group::Repo(_, id) => Some(id),
        _ => None,
    });
    for run in shown.chunk_by(|a, b| a.0.space() == b.0.space()) {
        if *by.scope == TodoScope::All
            && let Some(space) = run[0].0.space()
        {
            let of = Fold::Space(space.to_owned());
            let open = folds.group_open(&of, listed.narrowed, true);
            let count = run.iter().map(|(_, _, count)| count).sum();
            out.push(Row::Fold { of, says: capitalized(space), count, open });
            if !open {
                continue;
            }
        }
        for &(group, ref ids, count) in run {
            match group {
                Group::Repo(_, id) => {
                    let of = Fold::Repo(id.clone());
                    let open = folds.group_open(&of, listed.narrowed, first == Some(id));
                    let says = by.projects.repo(id).map_or_else(|| "a removed repo".to_owned(), |r| r.name.clone());
                    out.push(Row::Fold { of, says, count, open });
                    if !open {
                        continue;
                    }
                }
                Group::Loose(space) => out.push(Row::NoRepo { space: space.clone(), count }),
                Group::Claimed => out.push(Row::Head { says: "Claimed".to_owned(), count }),
                Group::Open => out.push(Row::Head { says: "Open".to_owned(), count }),
                Group::Day(day) => out.push(Row::Head { says: day_head(*day, by.today), count }),
                Group::Month(year, month) => out.push(Row::Head { says: when::month_head(*year, *month, by.today), count }),
            }
            ids.iter().for_each(|id| nest.put(&mut out, id, 0));
        }
    }
    out
}

/// What a window's titlebar and its scope button call `scope`: a name two spaces share takes its space after it.
pub fn scope_name(scope: &TodoScope, projects: &ProjectsDoc) -> String {
    let placed = |name: String, space: &str, twin: bool| if twin { format!("{name} ({})", capitalized(space)) } else { name };
    match scope {
        TodoScope::All => "All".to_owned(),
        TodoScope::Space(space) => capitalized(space),
        TodoScope::Repo(id) => projects.repo(id).map_or_else(
            || "Removed repo".to_owned(),
            |r| placed(r.name.clone(), &r.space, projects.repos.iter().any(|o| o.id != r.id && o.space != r.space && o.name == r.name)),
        ),
        TodoScope::Workspace(id) => projects.workspace(id).map_or_else(
            || "Removed workspace".to_owned(),
            |w| {
                let twin = |o: &WorkspaceRecord| o.id != w.id && o.space != w.space && o.shown_name() == w.shown_name();
                placed(w.shown_name(), &w.space, projects.workspaces.iter().any(twin))
            },
        ),
    }
}

/// Where `item` lives, as a scope.
pub fn home_of(item: &TodoItem) -> TodoScope {
    let own = item.workspace.clone().map(TodoScope::Workspace).or_else(|| item.repo.clone().map(TodoScope::Repo));
    own.unwrap_or_else(|| TodoScope::Space(item.space.clone()))
}

/// Where a todo lives, in full: `Personal › claude-code-manager › tray-flicker`.
pub fn place(space: &str, repo: Option<&str>, workspace: Option<&str>, projects: &ProjectsDoc) -> String {
    let owner = workspace.and_then(|id| projects.workspace(id));
    let repo = repo.or_else(|| owner?.linked_repo.as_deref()).and_then(|id| projects.repo(id)).map(|r| r.name.clone());
    let workspace = workspace.map(|_| owner.map_or_else(|| "removed workspace".to_owned(), WorkspaceRecord::shown_name));
    std::iter::once(capitalized(space)).chain(repo).chain(workspace).collect::<Vec<_>>().join(" › ")
}

#[cfg(test)]
mod tests;
