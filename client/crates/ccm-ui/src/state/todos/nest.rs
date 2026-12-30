//! Sub-todos: what of them the list has, folding a parent, the way between a parent and its children, and moving a todo
//! under another. A finished parent stays on the Open tab while anything under it is open.

use std::collections::HashSet;

use ccm_domain::backend::todos::{TodoCommand, TodoFilter, TodoItem, TodoScope};

use super::acts::Asked;
use super::menu::{Choice, Pick};
use super::{Stop, TodosState};
use crate::list::todos::{Listed, Row, home_of, scope_name};

/// What the list has, and its todos as they sort.
pub(super) struct Listing<'a> {
    pub listed: Listed,
    pub items: Vec<&'a TodoItem>,
}

impl Listing<'_> {
    /// The todos with a row at the top level: every claimed one, and any whose parent has no row here.
    pub fn tops(&self, tree: &crate::list::todos::Tree) -> Vec<&TodoItem> {
        let nested = |i: &TodoItem| !self.listed.flat && tree.parent(&i.id).is_some_and(|p| self.listed.shown.contains(p));
        self.items.iter().copied().filter(|i| i.claimed_by.is_some() || !nested(i)).collect()
    }
}

impl TodosState {
    /// What the list has now, without the todos `gone` from it before the store says so when `hiding`.
    pub(super) fn listing(&self, hiding: bool) -> Listing<'_> {
        let offset = |at| self.offset(at);
        let (since_ms, until_ms) = if self.done { self.when.span(self.now_ms(), &offset) } else { (None, None) };
        let here = |done: bool, filtered: bool| {
            let mut filter = TodoFilter { scope: self.scope.clone(), done, since_ms, until_ms, ..TodoFilter::default() };
            if filtered {
                filter.tags = self.tags.iter().cloned().collect();
                filter.search = self.search.text.clone();
            }
            let mut items = self.catalog.doc.filtered(&filter, self.projects(), offset);
            items.retain(|i| !hiding || !self.list.is_gone(&i.id));
            items
        };
        let ids = |items: &[&TodoItem]| items.iter().map(|i| i.id.clone()).collect::<HashSet<String>>();
        let narrowed = self.narrowed();
        if self.done {
            let items = here(true, true);
            let found = ids(&items);
            return Listing { listed: Listed { members: found.clone(), shown: found.clone(), found, narrowed, flat: true }, items };
        }
        let mut items = here(false, false);
        let up: HashSet<&str> = items.iter().flat_map(|i| self.tree.ancestors(&i.id)).collect();
        let kept = |i: &&TodoItem| up.contains(i.id.as_str());
        items.extend(here(true, false).into_iter().filter(kept));
        let members = ids(&items);
        if !narrowed {
            return Listing { listed: Listed { found: members.clone(), shown: members.clone(), members, narrowed, flat: false }, items };
        }
        let matching: Vec<&TodoItem> = here(false, true).into_iter().chain(here(true, true).into_iter().filter(kept)).collect();
        // A claimed todo is found under Claimed, so nothing has to lead to it.
        let led = matching.iter().filter(|i| i.claimed_by.is_none());
        let leads = led.flat_map(|i| self.tree.ancestors(&i.id).take_while(|up| members.contains(*up))).map(str::to_owned);
        let found = ids(&matching);
        let shown: HashSet<String> = leads.chain(found.iter().cloned()).collect();
        items.retain(|i| shown.contains(&i.id));
        Listing { listed: Listed { members, found, shown, narrowed, flat: false }, items }
    }

    /// A press on a parent's count, or → and ← on its row. The cursor goes to it from a row that closes with it.
    pub fn toggle_todo(&mut self, id: &str) {
        let Some(open) = self.list.unfolds(id) else { return };
        let stood = self.list.stands();
        if self.list.listed().narrowed {
            self.list.folds.peeked.insert(id.to_owned(), !open);
        } else if open {
            self.list.folds.todos.remove(id);
        } else {
            self.list.folds.todos.insert(id.to_owned());
        }
        self.lay_rows();
        if stood && !self.list.stands() {
            self.list.point_at(Stop::Todo(id.to_owned()), false);
        }
        self.settle_cursor();
    }

    /// The unfolded parents, for the next window like this one; one that is gone or has no children left is not kept.
    pub(super) fn unfolded(&self) -> Vec<String> {
        let kept = |id: &&String| !self.loaded() || !self.tree.children(id).is_empty();
        self.list.folds.todos.iter().filter(kept).cloned().collect()
    }

    pub fn parent_of(&self, item: &TodoItem) -> Option<&TodoItem> {
        self.item(item.parent.as_deref()?)
    }

    /// `item`'s children, the open ones first.
    pub fn sub_todos(&self, item: &TodoItem) -> Vec<&TodoItem> {
        let mut children: Vec<&TodoItem> = self.tree.children(&item.id).iter().filter_map(|id| self.item(id)).collect();
        children.sort_by_key(|c| c.done_at_ms.is_some());
        children
    }

    /// A press on a sub-todo on its parent's page: it is shown, with its row where the list has one.
    pub fn go_to(&mut self, id: &str) {
        self.leave_fields();
        if self.list.listed().shown.contains(id) {
            self.select_listed(id);
        } else {
            self.select(id);
        }
        self.drilled = true;
    }

    /// The link over a sub-todo's title. A parent the other tab has is shown there.
    pub fn go_to_parent(&mut self) {
        let Some(parent) = self.selected().and_then(|i| self.parent_of(i)) else { return };
        let (id, done) = (parent.id.clone(), parent.done_at_ms.is_some());
        if done != self.done && !self.list.listed().shown.contains(&id) {
            self.show_tab(done);
        }
        self.go_to(&id);
    }

    /// ← on a sub-todo: up to its parent's row.
    pub(super) fn step_out(&mut self, id: &str) -> bool {
        let Some(parent) = self.tree.parent(id).map(str::to_owned) else { return false };
        let row = |r: &Row| matches!(r, Row::Todo(leaf) if leaf.id == parent && !leaf.again);
        if !self.list.rows().iter().any(row) {
            return false;
        }
        self.leave_fields();
        self.select_listed(&parent);
        true
    }

    /// The todos the selected one can go under: open ones and the finished parents the Open tab keeps, never itself, what
    /// is under it or its parent, those beside it first.
    pub(super) fn parent_choices(&self) -> Vec<Choice> {
        let Some(item) = self.selected() else { return Vec::new() };
        let below = self.tree.below(&item.id);
        let projects = self.projects();
        let takes = |i: &&TodoItem| {
            let active = i.workspace.as_deref().is_none_or(|w| projects.workspace(w).is_some_and(|w| w.archived_at_ms.is_none()));
            let known = i.repo.as_deref().is_none_or(|r| projects.repo(r).is_some_and(|r| r.archived_at_ms.is_none()));
            let own = i.id == item.id || item.parent.as_ref() == Some(&i.id) || below.contains(i.id.as_str());
            !own && active && known && (i.done_at_ms.is_none() || self.tree.open_below(&i.id) > 0)
        };
        let mut open: Vec<&TodoItem> = self.catalog.doc.items.iter().filter(takes).collect();
        let home = home_of(item);
        open.sort_by_key(|i| (home_of(i) != home, i.space != item.space, std::cmp::Reverse(i.updated_at_ms)));
        let choice = |i: &TodoItem| {
            let lives = home_of(i);
            let detail = if lives == home { i.id.clone() } else { format!("{} · {}", scope_name(&lives, projects), i.id) };
            Choice { detail: Some(detail), ..Choice::new(i.title.clone(), Pick::Under(i.id.clone())) }
        };
        open.into_iter().map(choice).collect()
    }

    /// Moves the selected todo and what is under it under `parent`, whose scope it takes, or to the top level.
    pub(super) fn reparent(&mut self, parent: Option<&str>) {
        let Some(id) = self.selected_id().map(str::to_owned) else { return };
        let title = |id: &str| self.item(id).map_or_else(|| id.to_owned(), |i| i.title.clone());
        let did = match parent {
            Some(parent) => format!("Moved under: {}", title(parent)),
            None => format!("Made top-level: {}", title(&id)),
        };
        let command = TodoCommand::Reparent { id: id.clone(), parent: parent.map(str::to_owned) };
        self.ask(command, Asked::Act { id, did, undo: true, hid: false, reopens: false, branch: true });
    }

    /// The Add command for a sub-todo of `parent`, which gives it its scope.
    pub(super) fn sub_todo(parent: &str, title: String, tags: Vec<String>) -> TodoCommand {
        let parent = Some(parent.to_owned());
        TodoCommand::Add { scope: TodoScope::All, parent, title, body: None, tags, after: Vec::new(), claim: false }
    }
}
