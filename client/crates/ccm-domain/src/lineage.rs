//! The family tree of forks and copies around a session.

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::session::{SessionId, SessionRow};

/// One session in a family tree, parent first (depth-first, children in the order the rows list them).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineageNode {
    pub session: SessionId,
    pub parent: Option<SessionId>,
    pub depth: u32,
    pub edge: LineageEdge,
    /// The parent's message the branch starts after.
    pub branch_message: Option<String>,
    pub title: String,
}

/// How a node hangs off its parent: the tree's root, an explicit fork, or a copy inferred from shared messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineageEdge {
    Root,
    Forked,
    Copied,
}

/// A session's parent in the tree: the session it was forked from, else the one it was copied from.
pub fn parent_of(row: &SessionRow) -> Option<&SessionId> {
    row.lineage.forked_from.as_ref().or(row.lineage.copied_from.as_ref())
}

/// Whether `focus` has a family to show: it was forked or copied from a session, or a listed session was forked or
/// copied from it (the header's Tree button shows only then).
pub fn has_lineage(rows: &[SessionRow], focus: &SessionId) -> bool {
    rows.iter().any(|r| {
        if &r.id == focus {
            parent_of(r).is_some()
        } else {
            r.lineage.forked_from.as_ref() == Some(focus) || r.lineage.copied_from.as_ref() == Some(focus)
        }
    })
}

/// The whole fork/copy family of `focus`, rooted at its oldest ancestor among `rows`, flattened depth-first. Empty
/// when `focus` is not among `rows`. A parent cycle stops the walk up at the last session not yet seen, and every
/// session appears at most once.
pub fn build_tree(rows: &[SessionRow], focus: &SessionId) -> Vec<LineageNode> {
    let by_id: HashMap<&SessionId, &SessionRow> = rows.iter().map(|r| (&r.id, r)).collect();
    let Some(&start) = by_id.get(focus) else { return Vec::new() };

    let mut root = start;
    let mut seen_up: HashSet<&SessionId> = HashSet::from([&start.id]);
    while let Some(parent) = parent_of(root).and_then(|p| by_id.get(p)).filter(|p| seen_up.insert(&p.id)) {
        root = parent;
    }

    let mut children: HashMap<&SessionId, Vec<&SessionRow>> = HashMap::new();
    for row in rows {
        if let Some(p) = parent_of(row) {
            children.entry(p).or_default().push(row);
        }
    }

    let mut out = Vec::new();
    let mut visited: HashSet<&SessionId> = HashSet::new();
    // An explicit stack (children pushed in reverse) keeps a deep chain of forks from overflowing the call stack.
    let mut stack = vec![(root, None::<&SessionRow>, 0u32)];
    while let Some((row, parent, depth)) = stack.pop() {
        if !visited.insert(&row.id) {
            continue;
        }
        let edge = match parent {
            None => LineageEdge::Root,
            Some(p) if row.lineage.forked_from.as_ref() == Some(&p.id) => LineageEdge::Forked,
            Some(_) => LineageEdge::Copied,
        };
        let branch_message = match edge {
            LineageEdge::Root => None,
            LineageEdge::Forked => row.lineage.forked_from_message.clone(),
            LineageEdge::Copied => row.lineage.copied_from_message.clone(),
        };
        out.push(LineageNode {
            session: row.id.clone(),
            parent: parent.map(|p| p.id.clone()),
            depth,
            edge,
            branch_message,
            title: row.title.clone(),
        });
        for &child in children.get(&row.id).into_iter().flatten().rev() {
            if !visited.contains(&child.id) {
                stack.push((child, Some(row), depth + 1));
            }
        }
    }
    out
}
