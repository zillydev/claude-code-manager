//! The popover's tree over small hand-made families, each drawn as its lines.

use ccm_domain::backend::MetaDoc;
use ccm_domain::workers::{Owner, WorkerGraph};
use ccm_domain::{Provider, SessionId, SessionRow, SessionState};

use super::{Folds, Key, Tree};
use crate::list::tests::row;

fn id(n: u32) -> SessionId {
    SessionId::new(format!("s{n}")).unwrap()
}

/// A family of `(worker, supervisor)` under session 0, the lower number newer.
fn family(edges: &[(u32, u32)]) -> WorkerGraph {
    let rows: Vec<SessionRow> = std::iter::once((0, None))
        .chain(edges.iter().map(|&(child, parent)| (child, Some(id(parent)))))
        .map(|(n, spawned_by)| SessionRow { spawned_by, ..row(n, "web", None, Provider::Claude, i64::from(n)) })
        .collect();
    WorkerGraph::new(&rows, &MetaDoc::default())
}

/// The states of the workers that do anything.
fn state(busy: &'static [(u32, SessionState)]) -> impl Fn(&SessionId) -> SessionState {
    move |s| busy.iter().find(|(n, _)| id(*n) == *s).map_or(SessionState::Idle, |(_, state)| *state)
}

fn drawn(tree: &Tree<'_>, folds: &Folds) -> Vec<String> {
    let line = |e: &super::Entry| {
        let mark = e.open.map_or("", |open| if open { "v " } else { "> " });
        let says = match (&e.key, e.finished) {
            (Key::Worker(id), _) => id.to_string(),
            (Key::Finished(under), counts) => {
                let (n, below) = counts.unwrap();
                format!("{n}+{below} finished{}", under.as_ref().map(|id| format!(" in {id}")).unwrap_or_default())
            }
        };
        format!("{}{mark}{says}", "  ".repeat(e.depth))
    };
    tree.entries(folds).iter().map(line).collect()
}

const FAMILY: &[(u32, u32)] = &[(1, 0), (2, 0), (3, 0), (4, 0), (11, 1), (12, 1), (13, 1), (21, 2), (22, 2), (221, 22)];
const OWNER: fn() -> Owner = || Owner::Session(id(0));

#[test]
fn waiting_pins_on_top_live_orchestrators_open_and_the_finished_fold() {
    let (graph, owner) = (family(FAMILY), OWNER());
    let tree =
        Tree::new(&graph, &owner, state(&[(1, SessionState::Running), (11, SessionState::Running), (13, SessionState::AwaitingInput)]));
    assert_eq!(drawn(&tree, &Folds::new()), ["s13", "v s1", "  s11", "  > 1+0 finished in s1", "> 3+3 finished"]);
    let opened = Folds::from([(Key::Finished(None), true), (Key::Worker(id(1)), false)]);
    assert_eq!(drawn(&tree, &opened), ["s13", "> s1", "v 3+3 finished", "  > s2", "  s3", "  s4"]);
}

#[test]
fn a_worker_waiting_deep_down_shows_alone_over_a_finished_orchestrator() {
    let (graph, owner) = (family(FAMILY), OWNER());
    let tree = Tree::new(&graph, &owner, state(&[(221, SessionState::AwaitingInput)]));
    assert_eq!(drawn(&tree, &Folds::new()), ["s221", "> 4+5 finished"]);
    let gone: Vec<String> = tree.finished().iter().map(ToString::to_string).collect();
    assert_eq!(gone, ["s1", "s3", "s4", "s11", "s12", "s13", "s21"], "what leads to a waiting worker is not finished");
}

#[test]
fn with_nothing_live_the_direct_workers_show_and_their_own_stay_folded() {
    let (graph, owner) = (family(FAMILY), OWNER());
    let tree = Tree::new(&graph, &owner, state(&[]));
    assert_eq!(drawn(&tree, &Folds::new()), ["> s1", "> s2", "s3", "s4"]);
    assert_eq!(drawn(&tree, &tree.revealing(&id(221))), ["> s1", "v s2", "  s21", "  v s22", "    s221", "s3", "s4"]);
    assert_eq!(tree.finished().len(), 10);
}

#[test]
fn the_viewed_workers_folds_open_down_to_it() {
    let (graph, owner) = (family(FAMILY), OWNER());
    let tree = Tree::new(&graph, &owner, state(&[(1, SessionState::Running)]));
    let shows = |n: u32| tree.entries(&tree.revealing(&id(n))).iter().any(|e| e.key == Key::Worker(id(n)));
    for (n, _) in FAMILY {
        assert!(shows(*n), "s{n} shows");
    }
}
