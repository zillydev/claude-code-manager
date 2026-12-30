use std::collections::{BTreeMap, BTreeSet, HashSet};

use ccm_domain::backend::projects::{ProjectsDoc, RepoRecord, SpaceView};
use ccm_domain::backend::todos::{TodoClaim, TodoDoneBy, TodoItem, TodoScope};
use proptest::prelude::*;

use super::*;
use crate::state::Named;

fn repo(id: &str, space: &str, name: &str) -> RepoRecord {
    RepoRecord {
        id: id.into(),
        space: space.into(),
        path: format!("/{id}"),
        name: name.into(),
        aliases: Vec::new(),
        archived_at_ms: None,
        created_at_ms: 0,
        github_id: None,
        url: String::new(),
    }
}

fn projects() -> ProjectsDoc {
    let space = |name: &str| SpaceView {
        kinds: Vec::new(),
        name: name.into(),
        root: String::new(),
        harness: String::new(),
        kb: None,
        automation_kind: None,
    };
    let mut repos: Vec<_> = (0..8).map(|n| repo(&format!("r{n}"), "personal", &format!("repo-{n}"))).collect();
    repos.push(repo("w0", "work", "repo-0"));
    ProjectsDoc { spaces: vec![space("personal"), space("work")], repos, ..Default::default() }
}

fn item(id: usize, repo: Option<usize>, claimed: bool) -> TodoItem {
    let claim = TodoClaim { workspace: "w".into(), session: None, at_ns: 0 };
    TodoItem {
        id: format!("{id:06x}"),
        space: "personal".into(),
        repo: repo.map(|n| format!("r{n}")),
        claimed_by: claimed.then_some(claim),
        ..TodoItem::default()
    }
}

fn ids(order: &Order) -> Vec<String> {
    order.0.iter().flat_map(|(_, ids)| ids.clone()).collect()
}

/// Every open todo of `items` and the finished parents above them, as the Open tab has them.
fn listed(items: &[TodoItem], tree: &Tree, narrowed: bool) -> Listed {
    let open = items.iter().filter(|i| i.done_at_ms.is_none());
    let members: HashSet<String> =
        open.flat_map(|i| std::iter::once(i.id.as_str()).chain(tree.ancestors(&i.id))).map(str::to_owned).collect();
    Listed { found: members.clone(), shown: members.clone(), members, narrowed, flat: false }
}

fn grouped<R>(scope: &TodoScope, read: impl FnOnce(&Grouping<'_>) -> R) -> R {
    let projects = projects();
    read(&Grouping { projects: &projects, scope, dated: false, today: Day::parse("2026-12-28"), offset: &|_| 0 })
}

proptest! {
    /// However the backlog changes, an order lists exactly what a fresh one does, moves nothing it already listed and
    /// leaves no group empty.
    #[test]
    fn following_changes_moves_no_row(
        before in prop::collection::btree_map(0usize..24, (prop::option::of(0usize..5), any::<bool>()), 0..20),
        after in prop::collection::btree_map(0usize..24, (prop::option::of(0usize..5), any::<bool>()), 0..20),
    ) {
        let items = |of: &BTreeMap<usize, (Option<usize>, bool)>| of.iter().map(|(id, (repo, claimed))| item(*id, *repo, *claimed)).collect::<Vec<_>>();
        let (before, after) = (items(&before), items(&after));
        grouped(&TodoScope::All, |by| {
            let mut order = Order::of(&before.iter().collect::<Vec<_>>(), by, |_| 1);
            let was = ids(&order);
            let fresh = Order::of(&after.iter().collect::<Vec<_>>(), by, |_| 1);
            order.follow(&fresh);
            let (now, wanted) = (ids(&order), ids(&fresh));
            prop_assert_eq!(now.iter().collect::<BTreeSet<_>>(), wanted.iter().collect::<BTreeSet<_>>());
            prop_assert_eq!(now.len(), wanted.len());
            let kept = |of: &[String], other: &[String]| of.iter().filter(|id| other.contains(id)).cloned().collect::<Vec<_>>();
            prop_assert_eq!(kept(&was, &now), kept(&now, &was));
            prop_assert!(order.0.iter().all(|(_, ids)| !ids.is_empty()));
            Ok(())
        })?;
    }
}

proptest! {
    /// Whatever hangs under what, folded or not: the headings count every open todo once, each has one row it unfolds
    /// from, a claimed one is never hidden by a fold, and only it has a second row.
    #[test]
    fn a_forest_counts_each_open_todo_once(
        nodes in prop::collection::vec((any::<prop::sample::Index>(), any::<bool>(), any::<bool>(), any::<bool>(), any::<bool>()), 1..24),
    ) {
        let mut items: Vec<TodoItem> = Vec::new();
        for (n, (parent, nested, claimed, done, _)) in nodes.iter().enumerate() {
            let parent = (*nested && n > 0).then(|| items[parent.index(n)].id.clone());
            let row = item(n, Some(0), *claimed && !done);
            items.push(TodoItem { parent, done_at_ms: done.then_some(1), created_at_ms: n as i64, ..row });
        }
        let tree = Tree::of(&items);
        let listed = listed(&items, &tree, false);
        let folds = Folds { todos: items.iter().zip(&nodes).filter(|(_, n)| n.4).map(|(i, _)| i.id.clone()).collect(), ..Folds::default() };
        let whole = Folds { todos: items.iter().map(|i| i.id.clone()).collect(), ..Folds::default() };
        let tops: Vec<&TodoItem> = items.iter().filter(|i| listed.members.contains(&i.id) && (i.claimed_by.is_some() || tree.parent(&i.id).is_none())).collect();
        let open = items.iter().filter(|i| i.done_at_ms.is_none()).count();
        grouped(&TodoScope::Repo("r0".into()), |by| {
            let order = Order::of(&tops, by, |_| 1);
            for folds in [&folds, &whole] {
                let laid = rows(&order, folds, &tree, &listed, by);
                let counted: usize = laid.iter().map(|r| if let Row::Head { count, .. } = r { *count } else { 0 }).sum();
                prop_assert_eq!(counted, open);
                let keys: Vec<String> = laid.iter().map(Row::key).collect();
                prop_assert_eq!(keys.iter().collect::<HashSet<_>>().len(), keys.len());
                for item in items.iter().filter(|i| i.claimed_by.is_some()) {
                    prop_assert!(keys.contains(&todo_key(&item.id)));
                }
                let again = laid.iter().filter_map(|r| if let Row::Todo(leaf) = r { leaf.again.then_some(&leaf.id) } else { None });
                for id in again {
                    prop_assert!(items.iter().any(|i| i.id == *id && i.claimed_by.is_some()));
                }
                if folds == &whole {
                    prop_assert!(listed.members.iter().all(|id| keys.contains(&todo_key(id))));
                }
            }
            Ok(())
        })?;
    }
}

#[test]
fn space_totals_include_loose_todos_and_folded_repos_but_leave_claims_separate() {
    let items = [
        item(0, None, true),
        item(1, None, false),
        item(2, Some(0), false),
        TodoItem { parent: Some("000002".into()), ..item(3, Some(0), false) },
        TodoItem { space: "work".into(), ..item(4, None, false) },
    ];
    let tree = Tree::of(&items);
    let folds = Folds { groups: BTreeMap::from([(Fold::Repo("r0".to_owned()), false)]), ..Folds::default() };
    grouped(&TodoScope::All, |by| {
        let order = Order::of(&[&items[0], &items[1], &items[2], &items[4]], by, |_| 1);
        let laid = rows(&order, &folds, &tree, &listed(&items, &tree, false), by);
        let headings: Vec<_> = laid
            .iter()
            .filter_map(|r| match r {
                Row::NoRepo { count, .. } | Row::Head { count, .. } | Row::Fold { count, .. } => Some((r.key(), *count)),
                Row::Todo(_) => None,
            })
            .collect();
        assert_eq!(
            headings,
            [
                ("todos-head:Claimed".into(), 1),
                ("todos-space:personal".into(), 3),
                ("todos-loose:personal".into(), 1),
                ("todos-repo:r0".into(), 2),
                ("todos-space:work".into(), 1),
                ("todos-loose:work".into(), 1),
            ]
        );
    });
}

#[test]
fn every_repo_has_its_heading_and_a_search_opens_everything() {
    let items: Vec<TodoItem> = (0..8).flat_map(|n| (0..8 - n).map(move |k| item(n * 16 + k, Some(n), false))).collect();
    let scope = TodoScope::Space("personal".into());
    grouped(&scope, |by| {
        let order = Order::of(&items.iter().collect::<Vec<_>>(), by, |_| 1);
        let tree = Tree::of(&items);
        let laid = rows(&order, &Folds::default(), &tree, &listed(&items, &tree, false), by);
        let folds: Vec<(String, usize, bool)> = laid
            .iter()
            .filter_map(|r| match r {
                Row::Fold { says, count, open, .. } => Some((says.clone(), *count, *open)),
                _ => None,
            })
            .collect();
        let want: Vec<_> = (0..8).map(|n| (format!("repo-{n}"), 8 - n, n == 0)).collect();
        assert_eq!(folds, want);
        let all = rows(&order, &Folds::default(), &tree, &listed(&items, &tree, true), by);
        assert_eq!(all.iter().filter(|r| matches!(r, Row::Todo(_))).count(), items.len());
    });
}

#[test]
fn heads_say_the_day_then_the_month() {
    let today = Day::parse("2026-01-01");
    let head = |day: &str| day_head(Day::parse(day).unwrap(), today);
    assert_eq!([head("2026-01-01"), head("2025-12-31"), head("2025-12-30")], ["Today", "Yesterday", "Dec 30"]);
    assert_eq!(when::month_head(2025, 12, today), "December 2025");
    let at = 1_767_225_599_000; // 2025-12-31T23:59:59Z
    assert_eq!(dated(at, at + 2000, &|_| 0), "Dec 31 2025, 23:59");
    assert_eq!(dated(at, at + 2000, &|_| 60), "Jan 1, 00:59", "read on the wall clock");
    let noon = Day::parse("2026-03-29").unwrap();
    assert_eq!(clock(midnight(noon, &|_| 60), &|_| 60), "00:00");
}

#[test]
fn an_author_nobody_recorded_is_not_the_user() {
    let projects = projects();
    let says = |by: Option<TodoDoneBy>| actor(by.as_ref(), &projects, |_| None::<&Named>).text();
    assert_eq!((says(None), says(Some(TodoDoneBy::default()))), ("unknown".into(), "you".into()));
    let gone = TodoDoneBy { workspace: Some("nowhere".into()), session: Some("s".into()) };
    assert_eq!(says(Some(gone)), "a removed workspace", "a session the list lost is left out");
}

#[test]
fn a_claim_says_whether_anyone_is_still_under_it() {
    let projects = projects();
    let claimed = |stale| TodoItem {
        claimed_by: Some(TodoClaim { workspace: "w".into(), session: Some("s".into()), at_ns: 0 }),
        claimed_by_name: Some("audit-ws".into()),
        stale,
        ..TodoItem::default()
    };
    let busy = Named { name: "fix-pass".into(), state: Some(ccm_domain::SessionState::Running) };
    let says = |item: &TodoItem, named: Option<&Named>, listed| claim_says(item, &projects, |_| named, listed).unwrap();
    let live = says(&claimed(false), Some(&busy), true);
    assert_eq!((live.session.as_deref(), live.status.is_some(), live.ended), (Some("fix-pass"), true, None));
    assert_eq!(says(&claimed(false), None, true).ended, Some("session ended"));
    assert_eq!(says(&claimed(false), None, false).ended, None, "the session list is not in yet");
    assert_eq!(says(&claimed(true), Some(&busy), true).ended, Some("workspace archived"));
}

#[test]
fn a_shared_name_takes_its_space() {
    let projects = projects();
    let name = |id: &str| scope_name(&TodoScope::Repo(id.into()), &projects);
    assert_eq!((name("r0"), name("w0"), name("r1")), ("repo-0 (Personal)".into(), "repo-0 (Work)".into(), "repo-1".into()));
}
