use std::collections::{HashMap, HashSet};

use proptest::prelude::*;

use super::*;
use crate::appearance::testkit::{copied, forked, row, sid};
use crate::session::LineageRefs;

fn shape(nodes: &[LineageNode]) -> Vec<(&str, u32, LineageEdge, Option<&str>)> {
    nodes.iter().map(|n| (n.session.as_str(), n.depth, n.edge, n.branch_message.as_deref())).collect()
}

#[test]
fn a_deep_child_roots_at_its_oldest_ancestor() {
    let copy = row("copy", LineageRefs { copied_overlap: Some(5), ..copied("root", "m2") });
    let rows = [row("grand", forked("fork", "m3")), copy, row("fork", forked("root", "m1")), row("root", LineageRefs::default())];
    let tree = build_tree(&rows, &sid("grand"));
    assert_eq!(
        shape(&tree),
        [
            ("root", 0, LineageEdge::Root, None),
            ("copy", 1, LineageEdge::Copied, Some("m2")),
            ("fork", 1, LineageEdge::Forked, Some("m1")),
            ("grand", 2, LineageEdge::Forked, Some("m3"))
        ]
    );
    assert_eq!(tree[3].parent, Some(sid("fork")));
    assert_eq!((tree[0].parent.as_ref(), tree[0].title.as_str()), (None, "root"));
}

#[test]
fn a_session_has_lineage_when_it_came_from_one_or_one_came_from_it() {
    let rows = [
        row("root", LineageRefs::default()),
        row("fork", forked("root", "m1")),
        row("copy", copied("fork", "m2")),
        row("alone", LineageRefs::default()),
    ];
    for id in ["root", "fork", "copy"] {
        assert!(has_lineage(&rows, &sid(id)), "{id}");
    }
    assert!(!has_lineage(&rows, &sid("alone")));
    assert!(!has_lineage(&rows, &sid("unlisted")));
    let orphan = [row("o", forked("gone", "m"))];
    assert!(has_lineage(&orphan, &sid("o")), "a fork of an unlisted parent still came from one");
}

#[test]
fn a_fork_wins_over_a_copy_and_a_missing_parent_makes_a_root() {
    let both = LineageRefs { copied_from: Some(sid("b")), copied_from_message: Some("cm".into()), ..forked("a", "fm") };
    let rows = [row("a", LineageRefs::default()), row("b", LineageRefs::default()), row("child", both)];
    assert_eq!(shape(&build_tree(&rows, &sid("child")))[1], ("child", 1, LineageEdge::Forked, Some("fm")));
    let orphan = [row("o", forked("gone", "m"))];
    assert_eq!(shape(&build_tree(&orphan, &sid("o"))), [("o", 0, LineageEdge::Root, None)]);
}

#[test]
fn siblings_keep_the_order_the_rows_list_them() {
    // `Event::Sessions` lists the newest first, so the newest sibling leads even against creation order.
    let at = |id: &str, mtime_ms: i64, lineage: LineageRefs| SessionRow { mtime_ms, ..row(id, lineage) };
    let rows = [at("new", 30, forked("root", "m2")), at("root", 10, LineageRefs::default()), at("old", 20, forked("root", "m1"))];
    let tree = build_tree(&rows, &sid("old"));
    let ids: Vec<&str> = tree.iter().map(|n| n.session.as_str()).collect();
    assert_eq!(ids, ["root", "new", "old"]);
}

#[test]
fn an_unknown_focus_has_no_tree() {
    assert!(build_tree(&[row("a", LineageRefs::default())], &sid("nope")).is_empty());
}

#[test]
fn a_cycle_ends() {
    let rows = [row("a", forked("b", "x")), row("b", forked("a", "y"))];
    assert_eq!(shape(&build_tree(&rows, &sid("a"))), [("b", 0, LineageEdge::Root, None), ("a", 1, LineageEdge::Forked, Some("x"))]);
    let own = [row("s", forked("s", "m"))];
    assert_eq!(build_tree(&own, &sid("s")).len(), 1);
}

#[test]
fn a_session_listed_twice_appears_once() {
    let rows = [row("r", LineageRefs::default()), row("c", forked("r", "m")), row("c", forked("r", "m"))];
    assert_eq!(shape(&build_tree(&rows, &sid("r"))), [("r", 0, LineageEdge::Root, None), ("c", 1, LineageEdge::Forked, Some("m"))]);
}

/// Up to 10 sessions; each may name a forked-from and a copied-from parent by index, where 10..14 name no session.
fn graph() -> impl Strategy<Value = Vec<(Option<usize>, Option<usize>)>> {
    prop::collection::vec((prop::option::of(0usize..14), prop::option::of(0usize..14)), 1..10)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn trees_list_each_session_once_with_parents_first(edges in graph(), focus in 0usize..10) {
        let name = |i: usize| format!("s{i}");
        let rows: Vec<SessionRow> = edges
            .iter()
            .enumerate()
            .map(|(i, (f, c))| {
                let lineage = LineageRefs {
                    forked_from: f.map(|p| sid(&name(p))),
                    forked_from_message: f.map(|p| format!("m{p}")),
                    copied_from: c.map(|p| sid(&name(p))),
                    copied_from_message: c.map(|p| format!("c{p}")),
                    ..LineageRefs::default()
                };
                row(&name(i), lineage)
            })
            .collect();
        let focus = sid(&name(focus % rows.len()));
        let tree = build_tree(&rows, &focus);

        prop_assert!(tree.iter().any(|n| n.session == focus), "the focus is in its own tree");
        prop_assert_eq!(tree.iter().map(|n| &n.session).collect::<HashSet<_>>().len(), tree.len());
        prop_assert_eq!((tree[0].depth, tree[0].edge, tree[0].parent.as_ref()), (0, LineageEdge::Root, None));
        let by_id: HashMap<&SessionId, &SessionRow> = rows.iter().map(|r| (&r.id, r)).collect();
        let mut depth_of: HashMap<&SessionId, u32> = HashMap::new();
        for (i, node) in tree.iter().enumerate() {
            if let Some(parent) = &node.parent {
                let Some(&parent_depth) = depth_of.get(parent) else { panic!("{} is listed before its parent {parent}", node.session) };
                prop_assert_eq!(node.depth, parent_depth + 1);
                let Some(&row) = by_id.get(&node.session) else { panic!("{} is no row", node.session) };
                prop_assert_eq!(parent_of(row), Some(parent));
                let forked = row.lineage.forked_from.as_ref() == Some(parent);
                let (edge, message) = if forked {
                    (LineageEdge::Forked, &row.lineage.forked_from_message)
                } else {
                    (LineageEdge::Copied, &row.lineage.copied_from_message)
                };
                prop_assert_eq!((node.edge, &node.branch_message), (edge, message));
                // Depth-first: the parent is the nearest earlier node one level up.
                prop_assert_eq!(tree[..i].iter().rev().find(|n| n.depth + 1 == node.depth).map(|n| &n.session), Some(parent));
            }
            depth_of.insert(&node.session, node.depth);
        }
        // Complete: every session whose parent is listed is listed too.
        for r in &rows {
            if parent_of(r).is_some_and(|p| depth_of.contains_key(p)) {
                prop_assert!(depth_of.contains_key(&r.id), "{} is missing under its parent", r.id);
            }
        }
    }
}
