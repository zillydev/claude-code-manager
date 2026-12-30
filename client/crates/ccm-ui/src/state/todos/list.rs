//! The list's rows and the keyboard's place in them. The order is frozen until the scope, tab or a filter changes, so a
//! row never moves under the cursor; what an agent changed meanwhile is marked instead. Sub-todos are `nest`'s.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use ccm_domain::backend::todos::{TodoItem, TodoScope};
use rune::Tx;

use super::TodosState;
use crate::list::todos::{Fold, Folds, Group, Leaf, Listed, Nest, Order, Row, repo_of, rows, todo_key};

/// Where the arrows stop: a todo, or a row that folds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    Todo(String),
    Fold(Fold),
}

impl Row {
    fn stop(&self) -> Option<Stop> {
        match self {
            Row::NoRepo { .. } | Row::Head { .. } => None,
            Row::Fold { of, .. } => Some(Stop::Fold(of.clone())),
            Row::Todo(leaf) => Some(Stop::Todo(leaf.id.clone())),
        }
    }

    fn again(&self) -> bool {
        matches!(self, Row::Todo(leaf) if leaf.again)
    }
}

#[derive(Default)]
pub struct List {
    order: Order,
    pub(super) folds: Folds,
    listed: Listed,
    rows: Vec<Row>,
    /// Counts the rows' changes for the virtual list.
    version: u64,
    cursor: Option<Stop>,
    /// It is on a claimed todo's second row, under its parent.
    again: bool,
    /// Where the cursor's row stood last, for when it leaves.
    at: usize,
    /// Todos this window finished, reopened or moved away, gone from the list before the store says so.
    gone: BTreeSet<String>,
    /// Each listed todo's revision as last sorted or seen, and the ones something else changed since.
    seen: BTreeMap<String, String>,
    marked: BTreeSet<String>,
}

impl List {
    pub(super) fn at(selected: Option<String>, unfolded: Vec<String>) -> List {
        let folds = Folds { todos: unfolded.into_iter().collect(), ..Folds::default() };
        List { cursor: selected.map(Stop::Todo), folds, ..List::default() }
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn cursor(&self) -> Option<&Stop> {
        self.cursor.as_ref()
    }

    pub fn listed(&self) -> &Listed {
        &self.listed
    }

    pub(super) fn point_at(&mut self, stop: Stop, again: bool) {
        (self.cursor, self.again) = (Some(stop), again);
    }

    /// Whether `id`'s row is unfolded; none when nothing is under it.
    pub fn unfolds(&self, id: &str) -> Option<bool> {
        self.leaves().find(|leaf| leaf.id == id)?.open
    }

    /// Something else changed the todo since the list was sorted.
    pub fn is_marked(&self, id: &str) -> bool {
        self.marked.contains(id)
    }

    pub(super) fn is_gone(&self, id: &str) -> bool {
        self.gone.contains(id)
    }

    pub fn row_key(&self, at: usize) -> Cow<'_, str> {
        self.rows.get(at).map_or(Cow::Borrowed(""), |r| Cow::Owned(r.key()))
    }

    pub(super) fn leave(&mut self) {
        self.cursor = None;
        self.at = 0;
    }

    /// The row the cursor is on, or its todo's other one once that is gone.
    pub fn index(&self) -> Option<usize> {
        let cursor = self.cursor.as_ref()?;
        let on = |r: &Row| r.stop().as_ref() == Some(cursor);
        self.rows.iter().position(|r| on(r) && r.again() == self.again).or_else(|| self.rows.iter().position(on))
    }

    /// The row the cursor was put on is there.
    pub(super) fn stands(&self) -> bool {
        self.index().is_some_and(|at| self.rows[at].again() == self.again)
    }

    /// Each todo's own row.
    pub fn leaves(&self) -> impl Iterator<Item = &Leaf> {
        self.rows.iter().filter_map(|r| match r {
            Row::Todo(leaf) if !leaf.again => Some(leaf),
            _ => None,
        })
    }

    /// `1` and `39` for the first of 39.
    pub fn place(&self) -> Option<(usize, usize)> {
        let Some(Stop::Todo(id)) = &self.cursor else { return None };
        Some((self.leaves().position(|leaf| leaf.id == *id)? + 1, self.leaves().count()))
    }

    /// The todo of the nearest row at `at` or after it, else the last before it.
    fn todo_near(&self, at: usize) -> Option<String> {
        let todo = |r: &Row| matches!(r, Row::Todo(_)).then(|| r.stop()).flatten();
        let after = self.rows.iter().skip(at).find_map(todo);
        match after.or_else(|| self.rows.iter().take(at).rev().find_map(todo))? {
            Stop::Todo(id) => Some(id),
            Stop::Fold(_) => None,
        }
    }
}

impl TodosState {
    pub fn selected_id(&self) -> Option<&str> {
        match self.list.cursor.as_ref()? {
            Stop::Todo(id) => Some(id),
            Stop::Fold(_) => None,
        }
    }

    pub fn selected(&self) -> Option<&TodoItem> {
        self.item(self.selected_id()?)
    }

    /// A search or a tag narrows the list, so it unfolds whatever it finds.
    pub(super) fn narrowed(&self) -> bool {
        !self.search.text.trim().is_empty() || !self.tags.is_empty()
    }

    fn fresh_order(&self) -> Order {
        let listing = self.listing(false);
        let tops = listing.tops(&self.tree);
        let nest = Nest::new(tops.iter().map(|i| i.id.as_str()), &self.tree, &listing.listed, &self.list.folds);
        self.grouped(|by| Order::of(&tops, by, |id| nest.count(id)))
    }

    /// Sorts afresh: every mark goes, and the cursor keeps its todo or starts on the first.
    pub(super) fn resort(&mut self) {
        self.list.order = self.fresh_order();
        self.list.marked.clear();
        self.list.folds.peeked.clear();
        self.list.folds.filtered_groups.clear();
        self.list.listed = self.listing(true).listed;
        self.list.seen = self.revisions();
        if let Some(id) = self.selected_id().map(str::to_owned)
            && self.list.listed.shown.contains(&id)
        {
            self.unfold_to(&id);
        }
        self.lay_rows();
        if self.list.index().is_none() && !self.held_open() {
            self.select_near(0);
        }
        self.settle_cursor();
    }

    fn revisions(&self) -> BTreeMap<String, String> {
        self.listing(false).items.iter().map(|i| (i.id.clone(), i.revision.clone())).collect()
    }

    /// Takes the backlog's changes without moving a row.
    pub(super) fn follow_list(&mut self) {
        let fresh = self.fresh_order();
        let revisions = self.revisions();
        self.list.order.follow(&fresh);
        for (id, revision) in revisions {
            if self.list.seen.insert(id.clone(), revision.clone()).is_none_or(|was| was != revision) {
                self.list.marked.insert(id);
            }
        }
        // A todo that left the store's view of this list needs no hiding any more.
        let listed = self.listing(false).listed.shown;
        self.list.gone.retain(|id| listed.contains(id));
        self.list.marked.retain(|id| listed.contains(id));
        self.lay_rows();
        self.settle_cursor();
    }

    /// `id` changed by this window's own hand, so it carries no mark.
    pub(super) fn own_change(&mut self, id: &str) {
        self.list.marked.remove(id);
        if let Some(revision) = self.item(id).map(|i| i.revision.clone()) {
            self.list.seen.insert(id.to_owned(), revision);
        }
    }

    /// The same for `id` and all that is nested under it.
    pub(super) fn own_branch(&mut self, id: &str) {
        let below: Vec<String> = self.tree.below(id).into_iter().map(str::to_owned).collect();
        self.own_change(id);
        below.iter().for_each(|id| self.own_change(id));
    }

    pub(super) fn lay_rows(&mut self) {
        self.list.listed = self.listing(true).listed;
        let laid = self.grouped(|by| rows(&self.list.order, &self.list.folds, &self.tree, &self.list.listed, by));
        if laid != self.list.rows {
            self.list.rows = laid;
        }
        // A row's own text changes with the backlog even where the rows stand still.
        self.list.version += 1;
    }

    /// The todo shown stays shown while it exists or holds unsaved text, whatever list it is in now. Until the backlog
    /// was read once, none can be said not to exist.
    fn held_open(&self) -> bool {
        let awaited = |id: &str| self.awaited.as_deref() == Some(id);
        self.selected_id().is_some_and(|id| !self.loaded() || self.item(id).is_some() || self.drafts.holds(id) || awaited(id))
    }

    pub(super) fn settle_cursor(&mut self) {
        match self.list.index() {
            Some(at) => self.list.at = at,
            None if !self.held_open() => self.select_near(self.list.at),
            None => {}
        }
        self.selection_moved();
    }

    /// The cursor goes to the todo nearest row `at`; the drill-in ends when there is none.
    pub(super) fn select_near(&mut self, at: usize) {
        (self.list.cursor, self.list.again) = (self.list.todo_near(at).map(Stop::Todo), false);
        self.list.at = self.list.index().unwrap_or_default();
        if self.list.cursor.is_none() {
            self.drilled = false;
        }
        self.selection_moved();
    }

    pub fn select(&mut self, id: &str) {
        self.move_to(Stop::Todo(id.to_owned()), false);
    }

    /// Selects `id` once it is listed, its group and parents opened round it.
    pub(super) fn select_listed(&mut self, id: &str) {
        self.unfold_to(id);
        self.lay_rows();
        self.select(id);
        self.reveal = Some(todo_key(id));
        self.poll_soon();
    }

    fn move_to(&mut self, stop: Stop, again: bool) {
        if let Stop::Todo(id) = &stop {
            self.list.marked.remove(id);
        } else {
            self.drilled = false;
        }
        self.list.point_at(stop, again);
        self.list.at = self.list.index().unwrap_or(self.list.at);
        self.selection_moved();
    }

    /// A todo opens, taking the window where one pane fits.
    pub fn open(&mut self, id: &str) {
        self.open_row(id, false);
    }

    /// A press on a row, a claimed todo's second one when `again`.
    pub fn open_row(&mut self, id: &str, again: bool) {
        self.move_to(Stop::Todo(id.to_owned()), again);
        self.drilled = true;
    }

    /// Back to the list, the same row selected.
    pub fn undrill(&mut self) {
        self.leave_fields();
        self.drilled = false;
        self.reveal = self.list.index().and_then(|at| self.list.rows.get(at)).map(Row::key);
        self.poll_soon();
    }

    /// The list alone fits, and the todo has it: what the back bar stands for.
    pub fn alone(&self) -> bool {
        !self.split.both() && self.drilled
    }

    /// ↑ and ↓: over every stop in the list, only over todos while one has the window.
    pub fn step(&mut self, down: bool, tx: &mut Tx) {
        let stops = |r: &&Row| if self.alone() { matches!(r, Row::Todo(leaf) if !leaf.again) } else { r.stop().is_some() };
        let here = self.list.index();
        let from = here.unwrap_or(self.list.at);
        let next = if down {
            // With its row gone, the one that took its place is the next.
            self.list.rows.iter().skip(from + usize::from(here.is_some())).find(stops)
        } else {
            self.list.rows.iter().take(from).rev().find(stops)
        };
        if let Some(row) = next.cloned()
            && let Some(stop) = row.stop()
        {
            self.move_to(stop, row.again());
            tx.scroll_into_view(row.key());
        }
    }

    pub fn toggle_fold(&mut self, of: &Fold) {
        let Some(open) = self.list.rows.iter().find_map(|r| match r {
            Row::Fold { of: f, open, .. } if f == of => Some(*open),
            _ => None,
        }) else {
            return;
        };
        self.list.folds.set_group(of.clone(), self.list.listed.narrowed, !open);
        self.lay_rows();
        self.move_to(Stop::Fold(of.clone()), false);
        self.reveal = self.list.index().map(|at| self.list.rows[at].key());
    }

    /// → opens the row the cursor is on; ← closes it, else goes up to its parent or closes the group its todo is in.
    pub fn fold_key(&mut self, open: bool) -> bool {
        let Some(at) = self.list.index() else { return false };
        if let Some(Row::Todo(leaf)) = self.list.rows.get(at).cloned() {
            if leaf.open == Some(!open) {
                self.toggle_todo(&leaf.id);
                return true;
            }
            if !open && self.step_out(&leaf.id) {
                return true;
            }
        }
        let of = match self.list.rows.get(at) {
            Some(Row::Fold { of, open: is, .. }) if *is != open => Some(of.clone()),
            Some(Row::Fold { of: Fold::Repo(_), .. }) if !open => self.list.rows[..at].iter().rev().find_map(|r| match r {
                Row::Fold { of: of @ Fold::Space(_), .. } => Some(of.clone()),
                _ => None,
            }),
            Some(Row::Todo(leaf)) if !open => match self.list.order.group_of(&leaf.id) {
                Some(Group::Repo(_, repo)) => Some(Fold::Repo(repo.clone())),
                Some(Group::Loose(space)) if self.scope == TodoScope::All => Some(Fold::Space(space.clone())),
                _ => None,
            },
            _ => None,
        };
        let Some(of) = of else { return false };
        self.toggle_fold(&of);
        true
    }

    fn unfold_to(&mut self, id: &str) {
        let narrowed = self.list.listed.narrowed;
        let folds = &mut self.list.folds;
        let mut top = id;
        let mut ancestors = self.tree.ancestors(id);
        let group = loop {
            if let Some(group) = self.list.order.group_of(top) {
                break group;
            }
            let Some(parent) = ancestors.next() else { return };
            top = parent;
            if !narrowed {
                folds.todos.insert(parent.to_owned());
            } else if folds.peeked.get(parent) == Some(&false) {
                // The search already opens the path. An explicit unfold would also show unrelated siblings.
                folds.peeked.remove(parent);
            }
        };
        if self.scope == TodoScope::All
            && let Some(space) = group.space()
        {
            folds.set_group(Fold::Space(space.to_owned()), narrowed, true);
        }
        if let Group::Repo(_, repo) = group {
            folds.set_group(Fold::Repo(repo.clone()), narrowed, true);
        }
    }

    /// Takes `id` off the list before the store answers, the cursor going to the row that takes its place.
    pub(super) fn hide(&mut self, id: &str) {
        let selected = self.selected_id() == Some(id);
        let at = self.list.at;
        self.list.gone.insert(id.to_owned());
        self.lay_rows();
        if selected {
            self.select_near(at);
        }
    }

    /// Puts `id` back: the store refused what took it away.
    pub(super) fn unhide(&mut self, id: &str) {
        if self.list.gone.remove(id) {
            self.lay_rows();
        }
    }

    /// The scope a new todo starts in: this window's, or from All the last one filed to.
    pub(super) fn filing_scope(&self) -> TodoScope {
        let known = |scope: &TodoScope| *scope != TodoScope::All;
        let first = || self.projects().spaces.first().map(|s| TodoScope::Space(s.name.clone()));
        let here = Some(self.scope.clone()).filter(known);
        here.or_else(|| self.filed.clone()).or_else(first).unwrap_or_default()
    }

    /// The folder a file named in `item`'s text is read from: its workspace's, else its repo's.
    pub(super) fn folder_of(&self, item: &TodoItem) -> Option<String> {
        let projects = self.projects();
        let workspace = item.workspace.as_deref().or(item.claimed_by.as_ref().map(|c| c.workspace.as_str()));
        let repo = || repo_of(item, projects).and_then(|id| projects.repo(id)).map(|r| r.path.clone());
        workspace.and_then(|id| projects.workspace(id)).map(|w| w.path.clone()).or_else(repo)
    }
}
