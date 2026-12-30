//! Spawn ownership is independent of fork lineage. Only attached edges participate in counts, navigation and deletion.

use std::collections::{BTreeMap, BTreeSet};

use crate::{MachineId, SessionId, SessionRow, SessionState, backend::MetaDoc};

pub const ESCALATION_MS: i64 = 120_000;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Owner {
    Session(SessionId),
    DeletedParent(SessionId),
}

impl Owner {
    pub fn id(&self) -> &SessionId {
        match self {
            Self::Session(id) | Self::DeletedParent(id) => id,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct WorkerGraph {
    owners: BTreeMap<SessionId, Owner>,
    promoted: BTreeSet<SessionId>,
    parents: BTreeMap<SessionId, SessionId>,
    children: BTreeMap<SessionId, Vec<SessionId>>,
    groups: BTreeMap<Owner, Vec<SessionId>>,
    stubs: Vec<SessionId>,
}

impl WorkerGraph {
    /// Build from the full catalog before applying sidebar filters.
    pub fn new(rows: &[SessionRow], meta: &MetaDoc) -> Self {
        Self::parted(rows, meta, &BTreeSet::new())
    }

    /// `new`, with no edge between a session in `apart` and a listed one outside it, so each side counts only its own.
    /// Nor is there one between machines: an id names a session only on its own, and a delete follows these edges.
    pub fn parted(rows: &[SessionRow], meta: &MetaDoc, apart: &BTreeSet<SessionId>) -> Self {
        let mut graph = Self::default();
        let listed: BTreeMap<_, _> = rows.iter().map(|r| (&r.id, r)).collect();
        let promoted = |row: &SessionRow| meta.sessions.get(row.id.as_str()).is_some_and(|m| m.promoted);
        // A deleted parent groups one machine's workers, the first's.
        let mut stubs: BTreeMap<&SessionId, &MachineId> = BTreeMap::new();
        for row in listed.values().filter(|row| !promoted(row)) {
            if let Some(parent) = row.spawned_by.as_ref().filter(|parent| !listed.contains_key(parent)) {
                stubs.entry(parent).and_modify(|first| *first = (*first).min(&row.machine)).or_insert(&row.machine);
            }
        }
        let crosses = |row: &SessionRow, parent: &SessionId| match listed.get(parent) {
            Some(above) => above.machine != row.machine || apart.contains(&row.id) != apart.contains(parent),
            None => stubs.get(parent).is_some_and(|first| **first != row.machine),
        };
        for row in listed.values() {
            if let Some(parent) = row.spawned_by.as_ref().filter(|parent| !crosses(row, parent)) {
                if promoted(row) {
                    graph.promoted.insert(row.id.clone());
                } else {
                    graph.parents.insert(row.id.clone(), parent.clone());
                }
            }
        }
        for &start in listed.keys() {
            if graph.owners.contains_key(start) {
                continue;
            }
            let mut path = Vec::new();
            let mut seen = BTreeMap::new();
            let mut id = start;
            let owner = loop {
                if let Some(owner) = graph.owners.get(id) {
                    break owner.clone();
                }
                if !listed.contains_key(id) {
                    break Owner::DeletedParent(id.clone());
                }
                if let Some(at) = seen.insert(id.clone(), path.len()) {
                    // Cut one edge deterministically so even corrupt data is a forest for every traversal.
                    let root = path[at..].iter().min().unwrap_or(id).clone();
                    graph.parents.remove(&root);
                    break Owner::Session(root);
                }
                path.push(id.clone());
                let Some(parent) = graph.parents.get(id) else { break Owner::Session(id.clone()) };
                id = parent;
            };
            for id in path {
                graph.owners.insert(id, owner.clone());
            }
        }
        let mut attached: Vec<_> = graph.parents.keys().collect();
        attached.sort_by_key(|id| {
            let row = listed[id];
            std::cmp::Reverse(row.last_event_ms.unwrap_or(row.mtime_ms))
        });
        for id in attached {
            let owner = &graph.owners[id];
            let group = graph.groups.entry(owner.clone()).or_default();
            if group.is_empty()
                && let Owner::DeletedParent(stub) = owner
            {
                graph.stubs.push(stub.clone());
            }
            group.push(id.clone());
            graph.children.entry(graph.parents[id].clone()).or_default().push(id.clone());
        }
        graph
    }

    pub fn is_attached(&self, id: &SessionId) -> bool {
        self.parents.contains_key(id)
    }

    pub fn is_promoted_worker(&self, id: &SessionId) -> bool {
        self.promoted.contains(id)
    }

    /// The session an attached worker reports to, listed or not.
    pub fn supervisor(&self, id: &SessionId) -> Option<&SessionId> {
        self.parents.get(id)
    }

    /// Top-level rows own themselves. An unlisted id has no owner.
    pub fn owner_of(&self, id: &SessionId) -> Option<Owner> {
        self.owners.get(id).cloned()
    }

    /// From the attention owner (including a deleted parent) through the selected session, inclusive.
    pub fn breadcrumb(&self, id: &SessionId) -> Vec<SessionId> {
        if !self.owners.contains_key(id) {
            return Vec::new();
        }
        let mut path: Vec<_> = std::iter::successors(Some(id), |id| self.parents.get(*id)).cloned().collect();
        path.reverse();
        path
    }

    pub fn direct_children(&self, id: &SessionId) -> &[SessionId] {
        self.children.get(id).map_or(&[], Vec::as_slice)
    }

    pub fn direct_children_of_owner(&self, owner: &Owner) -> &[SessionId] {
        if self.groups.contains_key(owner) { self.direct_children(owner.id()) } else { &[] }
    }

    /// Attached descendants, newest turn first, with id breaking ties.
    pub fn descendants(&self, owner: &Owner) -> Vec<SessionId> {
        self.groups.get(owner).cloned().unwrap_or_default()
    }

    pub fn deleted_stubs(&self) -> Vec<SessionId> {
        self.stubs.clone()
    }

    pub fn worker_count(&self, owner: &Owner) -> usize {
        self.groups.get(owner).map_or(0, Vec::len)
    }

    pub fn total_attached(&self) -> usize {
        self.parents.len()
    }

    /// Explicit targets may include promoted sessions. Traversal only follows attached edges.
    pub fn delete_set(&self, targets: &[SessionId]) -> Vec<SessionId> {
        let mut seen = BTreeSet::new();
        let mut pending: Vec<_> = targets.iter().rev().collect();
        let mut out = Vec::new();
        while let Some(id) = pending.pop() {
            if seen.insert(id) {
                out.push(id.clone());
                pending.extend(self.direct_children(id).iter().rev());
            }
        }
        out
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkerTally {
    pub total: usize,
    pub running: usize,
    pub background: usize,
    /// All waiting workers, including escalations.
    pub waiting: usize,
    pub escalated: usize,
    /// Newest escalated worker for the badge's jump target.
    pub escalated_id: Option<SessionId>,
}

pub fn is_escalated(direct_supervisor_state: Option<SessionState>, waiting_since_ms: Option<i64>, now_ms: i64) -> bool {
    direct_supervisor_state != Some(SessionState::Running) || waiting_since_ms.is_some_and(|s| now_ms.saturating_sub(s) >= ESCALATION_MS)
}

/// Earliest future wake across all groups. The caller can supply an observed start for hosts without a timestamp.
pub fn next_escalation_ms(
    graph: &WorkerGraph,
    state: impl Fn(&SessionId) -> Option<SessionState>,
    waiting_since_ms: impl Fn(&SessionId) -> Option<i64>,
    now_ms: i64,
) -> Option<i64> {
    graph
        .parents
        .iter()
        .filter_map(|(id, parent)| {
            if state(id) != Some(SessionState::AwaitingInput) || state(parent) != Some(SessionState::Running) {
                return None;
            }
            waiting_since_ms(id)?.checked_add(ESCALATION_MS).filter(|&deadline| deadline > now_ms)
        })
        .min()
}

/// A worker's completed reply contributes only to the total. Unread belongs to the owner's own conversation.
pub fn tally(
    graph: &WorkerGraph,
    owner: &Owner,
    state: impl Fn(&SessionId) -> Option<SessionState>,
    waiting_since_ms: impl Fn(&SessionId) -> Option<i64>,
    now_ms: i64,
) -> WorkerTally {
    let mut result = WorkerTally::default();
    for id in graph.groups.get(owner).into_iter().flatten() {
        result.total += 1;
        match state(id).unwrap_or_default() {
            SessionState::Running => result.running += 1,
            SessionState::Background => result.background += 1,
            SessionState::AwaitingInput => {
                result.waiting += 1;
                if is_escalated(state(&graph.parents[id]), waiting_since_ms(id), now_ms) {
                    result.escalated += 1;
                    result.escalated_id.get_or_insert_with(|| id.clone());
                }
            }
            SessionState::Idle => {}
        }
    }
    result
}

#[cfg(test)]
mod tests;
