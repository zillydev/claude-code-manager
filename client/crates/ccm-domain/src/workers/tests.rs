use super::*;
use crate::MachineId;
use crate::appearance::testkit::{row, sid};
use SessionState::*;
use proptest::prelude::*;

fn worker(id: &str, parent: &str, mtime_ms: i64) -> SessionRow {
    SessionRow { spawned_by: Some(sid(parent)), mtime_ms, ..row(id, Default::default()) }
}

#[test]
fn promotion_cuts_navigation_counts_and_deletes_at_the_same_edge() {
    let rows = [row("a", Default::default()), worker("b", "a", 1), worker("c", "b", 2), worker("d", "c", 3), worker("e", "b", 4)];
    let mut meta = MetaDoc::default();
    for id in ["a", "c"] {
        meta.sessions.entry(id.into()).or_default().promoted = true;
    }
    let g = WorkerGraph::new(&rows, &meta);
    assert!(!g.is_promoted_worker(&sid("a")));
    assert!(g.is_promoted_worker(&sid("c")));
    assert_eq!(g.owner_of(&sid("d")), Some(Owner::Session(sid("c"))));
    assert_eq!(g.breadcrumb(&sid("d")), ["c", "d"].map(sid));
    assert_eq!(g.breadcrumb(&sid("e")), ["a", "b", "e"].map(sid));
    assert_eq!(g.direct_children(&sid("b")), [sid("e")]);
    assert_eq!(g.worker_count(&Owner::Session(sid("a"))), 2);
    assert_eq!(g.total_attached(), 3);
    assert_eq!(g.delete_set(&["a", "e", "a"].map(sid)), ["a", "b", "e"].map(sid));
    assert_eq!(g.delete_set(&[sid("b")]), ["b", "e"].map(sid));
    assert_eq!(g.delete_set(&[sid("c")]), ["c", "d"].map(sid));
    let returned = WorkerGraph::new(&rows, &MetaDoc::default());
    assert_eq!(returned.breadcrumb(&sid("d")), ["a", "b", "c", "d"].map(sid));
    assert_eq!(returned.direct_children(&sid("b")), ["e", "c"].map(sid));
    assert_eq!(returned.delete_set(&[sid("a")]).len(), 5);
}

#[test]
fn a_parent_id_speaks_only_for_its_own_machines_workers() {
    let on = |machine: &str, row: SessionRow| SessionRow { machine: MachineId::Remote(machine.into()), ..row };
    let rows = [
        row("p", Default::default()),
        worker("here", "p", 1),
        on("m", worker("there", "p", 2)),
        on("m", worker("below", "there", 3)),
        worker("orphan", "gone", 4),
        on("m", worker("their-orphan", "gone", 5)),
        on("m", worker("kept", "p", 6)),
    ];
    let mut meta = MetaDoc::default();
    meta.sessions.entry("kept".into()).or_default().promoted = true;
    let g = WorkerGraph::new(&rows, &meta);
    assert_eq!(g.delete_set(&[sid("p")]), ["p", "here"].map(sid), "a delete stays on the parent's machine");
    assert_eq!(g.owner_of(&sid("there")), Some(Owner::Session(sid("there"))));
    assert_eq!(g.delete_set(&[sid("there")]), ["there", "below"].map(sid), "its own machine's workers stay under it");
    assert!(!g.is_promoted_worker(&sid("kept")), "nothing here to return it to");
    assert_eq!(g.descendants(&Owner::DeletedParent(sid("gone"))), [sid("orphan")], "a deleted parent is one machine's too");
    assert_eq!(g.owner_of(&sid("their-orphan")), Some(Owner::Session(sid("their-orphan"))));
}

#[test]
fn stubs_sort_by_the_newest_attached_descendant_at_any_depth() {
    let mut meta = MetaDoc::default();
    meta.sessions.entry("kept".into()).or_default().promoted = true;
    let g = WorkerGraph::new(&[worker("b", "x", 2), worker("a", "y", 1), worker("c", "a", 3), worker("kept", "z", 5)], &meta);
    assert_eq!(g.deleted_stubs(), ["y", "x"].map(sid));
    let owner = Owner::DeletedParent(sid("y"));
    assert_eq!(g.owner_of(&sid("c")), Some(owner.clone()));
    assert_eq!(g.owner_of(&sid("y")), None);
    assert!(g.breadcrumb(&sid("y")).is_empty());
    assert_eq!(g.direct_children_of_owner(&owner), [sid("a")]);
    assert_eq!(g.descendants(&owner), ["c", "a"].map(sid));
    assert_eq!(g.breadcrumb(&sid("c")), ["y", "a", "c"].map(sid));
    assert!(g.direct_children_of_owner(&Owner::Session(sid("y"))).is_empty());
    assert_eq!(tally(&g, &owner, |id| (id.as_str() == "a").then_some(AwaitingInput), |_| None, 0).escalated_id, Some(sid("a")));
}

#[test]
fn only_a_running_direct_supervisor_can_defer_a_wait() {
    let mut done = worker("done", "root", 5);
    done.awaiting_input = true;
    let rows = [
        row("root", Default::default()),
        worker("manager", "root", 1),
        worker("leaf", "manager", 2),
        worker("other", "root", 3),
        worker("busy", "root", 4),
        done,
    ];
    let g = WorkerGraph::new(&rows, &MetaDoc::default());
    let owner = Owner::Session(sid("root"));
    let state = |id: &SessionId| {
        Some(match id.as_str() {
            "root" | "busy" => Running,
            "manager" => Background,
            "leaf" | "other" => AwaitingInput,
            _ => Idle,
        })
    };
    let since = |id: &SessionId| Some(if id.as_str() == "leaf" { 10 } else { 20 });
    assert_eq!(
        tally(&g, &owner, state, since, 30),
        WorkerTally { total: 5, running: 1, background: 1, waiting: 2, escalated: 1, escalated_id: Some(sid("leaf")) }
    );
    assert_eq!(next_escalation_ms(&g, state, since, 30), Some(120_020));
    let both = |id: &SessionId| if id.as_str() == "manager" { Some(Running) } else { state(id) };
    assert_eq!(next_escalation_ms(&g, both, since, 120_009), Some(120_010));
    assert_eq!(next_escalation_ms(&g, both, since, 120_010), Some(120_020));
    assert_eq!(next_escalation_ms(&g, both, since, 120_020), None);
    assert_eq!(tally(&g, &owner, both, since, 120_020).escalated, 2);
    assert_eq!(next_escalation_ms(&g, both, |_| None, 30), None);
    assert_eq!(next_escalation_ms(&g, both, |_| Some(i64::MAX), 30), None);
    assert!(!is_escalated(Some(Running), None, i64::MAX));
    assert!(is_escalated(Some(Running), Some(i64::MIN), i64::MAX));
    for state in [None, Some(Idle), Some(Background), Some(AwaitingInput)] {
        assert!(is_escalated(state, None, 0));
    }
}

#[test]
fn the_cycle_root_is_independent_of_its_incoming_branches() {
    let rows = [worker("a", "c", 1), worker("b", "c", 2), worker("c", "b", 3), worker("d", "d", 4)];
    let graph = WorkerGraph::new(&rows, &MetaDoc::default());
    assert_eq!(graph.breadcrumb(&sid("a")), ["b", "c", "a"].map(sid));
    assert_eq!(graph.delete_set(&[sid("b")]), ["b", "c", "a"].map(sid));
    assert!(!graph.is_attached(&sid("d")));
}

proptest! {
    #[test]
    fn arbitrary_cycles_partition_into_disjoint_owners_and_deletion_stops_at_promotions(
        links in prop::collection::vec((0usize..40, any::<bool>()), 1..40)
    ) {
        let mut meta = MetaDoc::default();
        let rows: Vec<_> = links.iter().enumerate().map(|(i, (parent, promoted))| {
            let id = i.to_string();
            meta.sessions.entry(id.clone()).or_default().promoted = *promoted;
            worker(&id, &parent.to_string(), 0)
        }).collect();
        let graph = WorkerGraph::new(&rows, &meta);
        let mut covered = BTreeSet::new();
        let mut owners: Vec<_> = graph.deleted_stubs().into_iter().map(Owner::DeletedParent).collect();
        let mut top = 0;
        for row in &rows {
            let id = &row.id;
            let path = graph.breadcrumb(id);
            prop_assert!(path.len() <= rows.len() + 1);
            prop_assert_eq!(path.last(), Some(id));
            prop_assert_eq!(path.iter().collect::<BTreeSet<_>>().len(), path.len());
            for edge in path.windows(2) {
                let child = rows.iter().find(|r| r.id == edge[1]).unwrap_or_else(|| panic!("unlisted child"));
                prop_assert_eq!(child.spawned_by.as_ref(), Some(&edge[0]));
            }
            if meta.sessions[id.as_str()].promoted {
                prop_assert!(!graph.is_attached(id));
            }
            if !graph.is_attached(id) {
                top += 1;
                prop_assert!(covered.insert(id.clone()));
                owners.push(Owner::Session(id.clone()));
            }
        }
        prop_assert_eq!(top + graph.total_attached(), rows.len());
        for owner in owners {
            let mut subtree = BTreeSet::from([owner.id().clone()]);
            for id in graph.descendants(&owner) {
                prop_assert!(graph.is_attached(&id));
                prop_assert_eq!(graph.owner_of(&id), Some(owner.clone()));
                prop_assert!(covered.insert(id.clone()));
                prop_assert!(!meta.sessions[id.as_str()].promoted);
                subtree.insert(id);
            }
            let deleted = graph.delete_set(std::slice::from_ref(owner.id()));
            prop_assert_eq!(deleted.len(), subtree.len());
            prop_assert_eq!(deleted.into_iter().collect::<BTreeSet<_>>(), subtree);
        }
        prop_assert_eq!(covered.len(), rows.len());
    }

    #[test]
    fn escalation_is_monotone(start in any::<i64>(), first in any::<i64>(), later in 0i64..=i64::MAX) {
        let escalated = |now| is_escalated(Some(Running), Some(start), now);
        prop_assert!(!escalated(first) || escalated(first.saturating_add(later)));
        if let Some(deadline) = start.checked_add(ESCALATION_MS) {
            prop_assert!(!escalated(deadline - 1));
            prop_assert!(escalated(deadline));
        }
    }
}

#[test]
fn an_edge_out_of_a_set_kept_apart_is_cut_on_both_sides() {
    let rows = [row("user", Default::default()), worker("job", "user", 3), worker("step", "job", 2), worker("own", "user", 1)];
    let apart = [sid("job"), sid("step")].into();
    let g = WorkerGraph::parted(&rows, &MetaDoc::default(), &apart);
    assert_eq!(g.descendants(&Owner::Session(sid("user"))), [sid("own")]);
    assert_eq!(g.descendants(&Owner::Session(sid("job"))), [sid("step")]);
    assert!(!g.is_attached(&sid("job")) && g.deleted_stubs().is_empty());
}
