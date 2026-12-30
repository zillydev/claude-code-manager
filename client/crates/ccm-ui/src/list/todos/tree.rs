//! The backlog's parent links and what a tab lists of them. A todo has one row it unfolds from; a claimed one stands
//! under Claimed and, once its parent is unfolded, a second time in its place there with nothing under it.

use std::collections::{HashMap, HashSet};

use ccm_domain::backend::todos::TodoItem;

use super::{Folds, Row};

/// Who is whose parent, over the whole backlog.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tree {
    parents: HashMap<String, String>,
    /// Oldest first, so steps read in the order they were written.
    children: HashMap<String, Vec<String>>,
    done: HashSet<String>,
}

impl Tree {
    pub fn of(items: &[TodoItem]) -> Tree {
        let known: HashSet<&str> = items.iter().map(|i| i.id.as_str()).collect();
        let mut sorted: Vec<&TodoItem> = items.iter().collect();
        sorted.sort_by_key(|i| (i.created_at_ms, &i.id));
        let mut tree = Tree::default();
        for item in sorted {
            if item.done_at_ms.is_some() {
                tree.done.insert(item.id.clone());
            }
            if let Some(parent) = item.parent.as_ref().filter(|p| known.contains(p.as_str())) {
                tree.parents.insert(item.id.clone(), parent.clone());
                tree.children.entry(parent.clone()).or_default().push(item.id.clone());
            }
        }
        tree
    }

    pub fn is_done(&self, id: &str) -> bool {
        self.done.contains(id)
    }

    pub fn parent(&self, id: &str) -> Option<&str> {
        self.parents.get(id).map(String::as_str)
    }

    pub fn children(&self, id: &str) -> &[String] {
        self.children.get(id).map_or(&[], Vec::as_slice)
    }

    /// The parent, then its parent, up to the root.
    pub fn ancestors<'a>(&'a self, id: &str) -> impl Iterator<Item = &'a str> + use<'a> {
        std::iter::successors(self.parent(id), |up| self.parent(up)).take(self.parents.len())
    }

    /// Everything nested under `id`, at any depth.
    pub fn below(&self, id: &str) -> HashSet<&str> {
        let mut found = HashSet::new();
        let mut next: Vec<&String> = self.children(id).iter().collect();
        while let Some(id) = next.pop() {
            if found.insert(id.as_str()) {
                next.extend(self.children(id));
            }
        }
        found
    }

    pub fn open_below(&self, id: &str) -> usize {
        self.below(id).into_iter().filter(|id| !self.is_done(id)).count()
    }

    /// How many children `id` has, and how many of them are done.
    pub fn progress(&self, id: &str) -> Option<Progress> {
        let children = self.children(id);
        let done = children.iter().filter(|c| self.is_done(c)).count();
        (!children.is_empty()).then_some(Progress { done, of: children.len() })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub done: usize,
    pub of: usize,
}

impl Progress {
    /// `3` while every child is open, else `2/5`.
    pub fn text(self) -> String {
        if self.done == 0 { self.of.to_string() } else { format!("{}/{}", self.done, self.of) }
    }
}

/// What a tab has of the backlog and what its filters leave of that.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listed {
    /// All the scope has in this tab: on Open, the finished parents of open todos too.
    pub members: HashSet<String>,
    /// The members the filters find.
    pub found: HashSet<String>,
    /// Those and the parents that lead to them.
    pub shown: HashSet<String>,
    /// A search or a tag is on, so what it finds is unfolded.
    pub narrowed: bool,
    /// The Done tab's: a dated record that nests nothing.
    pub flat: bool,
}

/// A todo's row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leaf {
    pub id: String,
    pub depth: usize,
    /// Whether what is nested under it shows; none when nothing is.
    pub open: Option<bool>,
    /// The second row of a claimed todo, in its place under its parent.
    pub again: bool,
    /// The filters did not find it: it leads to what they did.
    pub lead: bool,
}

/// An order's todos with what is nested under each.
pub(crate) struct Nest<'a> {
    tree: &'a Tree,
    listed: &'a Listed,
    folds: &'a Folds,
    /// The todos with a row at the top level.
    tops: HashSet<&'a str>,
}

impl<'a> Nest<'a> {
    pub fn new(tops: impl Iterator<Item = &'a str>, tree: &'a Tree, listed: &'a Listed, folds: &'a Folds) -> Nest<'a> {
        Nest { tree, listed, folds, tops: tops.filter(|id| listed.shown.contains(*id)).collect() }
    }

    pub fn is_top(&self, id: &str) -> bool {
        self.tops.contains(id)
    }

    /// The children `id` unfolds to: what the filters leave, or every one once it was unfolded by hand under them.
    fn under(&self, id: &str) -> Vec<&'a String> {
        let all = !self.listed.narrowed || self.folds.peeked.get(id) == Some(&true);
        let of = if all { &self.listed.members } else { &self.listed.shown };
        self.tree.children(id).iter().filter(|c| of.contains(*c)).collect()
    }

    fn is_open(&self, id: &str) -> Option<bool> {
        let children = self.tree.children(id);
        if self.listed.flat || !children.iter().any(|c| self.listed.members.contains(c)) {
            return None;
        }
        Some(if self.listed.narrowed {
            self.folds.peeked.get(id).copied().unwrap_or_else(|| children.iter().any(|c| self.listed.shown.contains(c)))
        } else {
            self.folds.todos.contains(id)
        })
    }

    /// Puts `id` in `out`, and under it what it unfolds to.
    pub fn put(&self, out: &mut Vec<Row>, id: &str, depth: usize) {
        let again = depth > 0 && self.is_top(id);
        let open = if again { None } else { self.is_open(id) };
        out.push(Row::Todo(Leaf { id: id.to_owned(), depth, open, again, lead: !self.listed.found.contains(id) }));
        if open == Some(true) {
            self.under(id).into_iter().for_each(|child| self.put(out, child, depth + 1));
        }
    }

    /// How many todos `id`'s row stands for, folded or not: itself and what is nested under it, each counted in one group.
    pub fn count(&self, id: &str) -> usize {
        if self.listed.flat {
            return 1;
        }
        let counts = self.listed.found.contains(id) && (self.listed.narrowed || !self.tree.is_done(id));
        let nested = self.tree.children(id).iter().filter(|c| self.listed.shown.contains(*c) && !self.is_top(c));
        usize::from(counts) + nested.map(|c| self.count(c)).sum::<usize>()
    }
}
