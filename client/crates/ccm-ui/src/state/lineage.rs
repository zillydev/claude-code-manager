//! The lineage tree over the window, opened from the header's Tree button for the open session: the backend's family
//! tree once it answers (the list's own reading of it until then), each node named as the list names it, a fork by its
//! fork label, and each branch point's preview asked for. A node's press opens that session in this window; a branch
//! point's opens the parent at it.

use std::collections::BTreeMap;

use ccm_core::Command;
use ccm_domain::lineage::{self, LineageEdge, LineageNode};
use ccm_domain::{SessionId, SessionRow};

use super::catalog::Preview;
use super::{State, Surface, display_name};

/// One node as the tree draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct Node<'a> {
    pub node: LineageNode,
    pub row: Option<&'a SessionRow>,
    pub title: String,
    /// The branch point's one-line preview, once the parent's file gave one.
    pub snippet: Option<&'a str>,
}

impl State {
    /// The open session has a family: the header's Tree button shows.
    pub fn has_lineage(&self) -> bool {
        self.active.as_ref().is_some_and(|id| lineage::has_lineage(&self.data.rows, id))
    }

    /// The Tree button: `focus`'s family over the window, asked of the backend with its branch points' previews.
    pub fn open_lineage(&mut self, focus: SessionId) {
        self.close_menu();
        self.overlays.open(Surface::Lineage(focus.clone()));
        self.shared.send(Command::Lineage { session: focus });
        self.want_branch_points();
    }

    /// The open tree's branch points with no preview yet: asked for on opening, and again once a machine is back.
    pub(super) fn want_branch_points(&self) {
        let open = self.overlays.layers().iter().find_map(|l| if let Surface::Lineage(focus) = &l.surface { Some(focus) } else { None });
        if let Some(focus) = open {
            self.shared.want_previews(Some(branch_points(&lineage::build_tree(&self.data.rows, focus))), false);
        }
    }

    pub fn close_lineage(&mut self) {
        self.overlays.close_where(|s| matches!(s, Surface::Lineage(_)));
    }

    /// A node's press: its session in this window, the tree closed.
    pub fn open_node(&mut self, id: &SessionId) {
        self.close_lineage();
        self.select(id);
    }

    /// A branch point's press: the parent, scrolled to the message the branch starts after.
    pub fn open_branch(&mut self, parent: &SessionId, message: String) {
        self.close_lineage();
        self.open_at(parent, message);
    }

    /// `focus`'s family as the tree draws it: the backend's answer, or the list's reading of it until one lands.
    pub fn lineage_nodes(&self, focus: &SessionId) -> Vec<Node<'_>> {
        let nodes = self.data.lineage.get(focus).cloned().unwrap_or_else(|| lineage::build_tree(&self.data.rows, focus));
        nodes
            .into_iter()
            .map(|node| {
                let row = self.data.row(&node.session);
                let meta = self.data.meta.sessions.get(node.session.as_str());
                let alias = meta.and_then(|m| m.alias.as_deref()).map(str::trim).filter(|a| !a.is_empty());
                let title = match (node.edge, alias, row) {
                    (_, Some(a), _) => a.to_owned(),
                    (LineageEdge::Forked, None, r) => r
                        .and_then(|r| r.lineage.fork_label.as_deref())
                        .map(str::trim)
                        .filter(|l| !l.is_empty())
                        .unwrap_or(NO_PROMPT)
                        .to_owned(),
                    (_, None, Some(r)) => display_name(r, meta).0,
                    (_, None, None) => node.title.clone(),
                };
                let snippet = match (&node.parent, &node.branch_message) {
                    (Some(p), Some(m)) => match self.data.preview(p, m) {
                        Some(Preview::Ready(pv)) => Some(pv.text.as_str()),
                        _ => None,
                    },
                    _ => None,
                };
                Node { node, row, title, snippet }
            })
            .collect()
    }
}

/// A fork that has not been written to yet.
const NO_PROMPT: &str = "(no prompt yet)";

/// Each parent's branch points among `nodes`.
fn branch_points(nodes: &[LineageNode]) -> Vec<(SessionId, Vec<String>)> {
    let mut by: BTreeMap<SessionId, Vec<String>> = BTreeMap::new();
    for n in nodes {
        if let (Some(p), Some(m)) = (&n.parent, &n.branch_message) {
            by.entry(p.clone()).or_default().push(m.clone());
        }
    }
    by.into_iter().collect()
}
