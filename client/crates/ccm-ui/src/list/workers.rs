//! The Workers popover's tree: what waits for the user pinned on top, then what still runs under the workers that
//! spawned it, then what finished, folded while anything is live.

use std::collections::{BTreeMap, BTreeSet};

use ccm_domain::workers::{Owner, WorkerGraph};
use ccm_domain::{SessionId, SessionState};

/// A line of the tree, by what it stands for, so the keyboard's place and the folds survive a reorder.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Key {
    Worker(SessionId),
    /// The finished workers this one spawned; `None`, the owner's own.
    Finished(Option<SessionId>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub key: Key,
    pub depth: usize,
    /// Whether what it folds shows; `None` folds nothing.
    pub open: Option<bool>,
    /// The finished workers a fold line counts, and those spawned below them.
    pub finished: Option<(usize, usize)>,
}

/// The lines the user folded or opened by hand.
pub type Folds = BTreeMap<Key, bool>;

pub struct Tree<'a> {
    graph: &'a WorkerGraph,
    owner: &'a Owner,
    all: Vec<SessionId>,
    waiting: BTreeSet<SessionId>,
    /// At work, or over a worker that is.
    live: BTreeSet<SessionId>,
}

impl<'a> Tree<'a> {
    pub fn new(graph: &'a WorkerGraph, owner: &'a Owner, state: impl Fn(&SessionId) -> SessionState) -> Tree<'a> {
        let all = graph.descendants(owner);
        let waiting = all.iter().filter(|id| state(id) == SessionState::AwaitingInput).cloned().collect();
        let working = all.iter().filter(|id| matches!(state(id), SessionState::Running | SessionState::Background));
        let live = working.flat_map(|id| graph.breadcrumb(id)).collect();
        Tree { graph, owner, all, waiting, live }
    }

    /// The tree's lines as `folds` leave them.
    pub fn entries(&self, folds: &Folds) -> Vec<Entry> {
        let mut out = Vec::new();
        for id in self.all.iter().filter(|id| self.waiting.contains(*id)) {
            self.worker(id, 0, folds, &mut out);
        }
        let (live, finished) = self.split(self.graph.direct_children_of_owner(self.owner));
        for id in &live {
            self.worker(id, 0, folds, &mut out);
        }
        if out.is_empty() {
            finished.iter().for_each(|id| self.worker(id, 0, folds, &mut out));
        } else {
            self.fold(None, &finished, 0, folds, &mut out);
        }
        out
    }

    /// The workers with nothing left to do, in themselves or below them.
    pub fn finished(&self) -> Vec<SessionId> {
        let asked: BTreeSet<SessionId> = self.waiting.iter().flat_map(|id| self.graph.breadcrumb(id)).collect();
        self.all.iter().filter(|id| !self.live.contains(*id) && !asked.contains(*id)).cloned().collect()
    }

    /// The folds that bring `id`'s line into view.
    pub fn revealing(&self, id: &SessionId) -> Folds {
        let mut folds = Folds::new();
        let path = self.graph.breadcrumb(id);
        for (at, step) in path.iter().enumerate().skip(1) {
            if at + 1 < path.len() {
                folds.insert(Key::Worker(step.clone()), true);
            }
            if !self.live.contains(step) && !self.waiting.contains(step) {
                folds.insert(Key::Finished((at > 1).then(|| path[at - 1].clone())), true);
            }
        }
        folds
    }

    /// Those at work, then those finished; a waiting one is pinned on top instead.
    fn split(&self, ids: &'a [SessionId]) -> (Vec<&'a SessionId>, Vec<&'a SessionId>) {
        ids.iter().filter(|id| !self.waiting.contains(*id)).partition(|id| self.live.contains(*id))
    }

    fn worker(&self, id: &SessionId, depth: usize, folds: &Folds, out: &mut Vec<Entry>) {
        let key = Key::Worker(id.clone());
        let (live, finished) = self.split(self.graph.direct_children(id));
        let busy = self.live.contains(id);
        let open = (!live.is_empty() || !finished.is_empty()).then(|| folds.get(&key).copied().unwrap_or(busy));
        out.push(Entry { key, depth, open, finished: None });
        if open != Some(true) {
            return;
        }
        live.iter().for_each(|child| self.worker(child, depth + 1, folds, out));
        if busy {
            self.fold(Some(id), &finished, depth + 1, folds, out);
        } else {
            finished.iter().for_each(|child| self.worker(child, depth + 1, folds, out));
        }
    }

    /// `finished` behind one line, closed until opened.
    fn fold(&self, under: Option<&SessionId>, finished: &[&SessionId], depth: usize, folds: &Folds, out: &mut Vec<Entry>) {
        if finished.is_empty() {
            return;
        }
        let key = Key::Finished(under.cloned());
        let open = folds.get(&key).copied().unwrap_or_default();
        let below = finished.iter().map(|id| self.below(id)).sum();
        out.push(Entry { key, depth, open: Some(open), finished: Some((finished.len(), below)) });
        if open {
            finished.iter().for_each(|id| self.worker(id, depth + 1, folds, out));
        }
    }

    fn below(&self, id: &SessionId) -> usize {
        self.split(self.graph.direct_children(id)).1.iter().map(|child| 1 + self.below(child)).sum()
    }
}

#[cfg(test)]
mod tests;
