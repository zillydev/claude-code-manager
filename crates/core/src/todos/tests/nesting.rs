use super::*;
use proptest::prelude::*;

fn under(id: &str) -> NewTodo<'static> {
    NewTodo {
        parent: Some(id.to_owned()),
        target: None,
        ..new("child")
    }
}

#[test]
fn parent_edges_are_strict_even_for_finished_items() {
    let (dir, _, store) = setup();
    let parent = store.add(new("parent")).unwrap();
    let child = store.add(under(&parent.id)).unwrap();
    store.done(&parent.id, Actor::default()).unwrap();
    let path = paths::todos_json(dir.path());
    let valid: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for (i, field, value) in [
        (1, "parent", json!("BAD-ID")),
        (1, "parent", json!(&parent.id[..4])),
        (1, "parent", json!(store.load().unwrap().mint().unwrap())),
        (1, "parent", json!(child.id)),
        (0, "parent", json!(child.id)),
        (1, "space", json!("alt")),
        (1, "workspace", json!(Uuid::new_v4())),
        (1, "repo", json!(Uuid::new_v4())),
    ] {
        let mut bad = valid.clone();
        bad["items"][i][field] = value;
        let bytes = serde_json::to_vec(&bad).unwrap();
        fs::write(&path, &bytes).unwrap();
        assert!(store.snapshot().is_err(), "{bad}");
        assert!(store.gc().is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}

#[test]
fn archived_destinations_reject_inheritance_reparent_reopen_and_undo() {
    let (dir, registry, store) = setup();
    let (w, _) = registry.create("dev", "work", &[]).unwrap();
    let repo = registry.load().unwrap().spaces["dev"].harness;
    let other = store.add(new("other")).unwrap();
    for target in [Target::Workspace(w), Target::Repo(repo)] {
        let p = store
            .add(NewTodo {
                target: Some(target.clone()),
                ..new("parent")
            })
            .unwrap();
        let child = store.add(under(&p.id)).unwrap();
        let released = store
            .change(&child.id, Actor::default(), Change::Reparent(None))
            .unwrap()
            .receipt
            .unwrap();
        store.done(&p.id, Actor::default()).unwrap();
        if target == Target::Workspace(w) {
            registry.archive(w, true).unwrap();
        } else {
            let mut reg = registry.load().unwrap();
            reg.repos.get_mut(&repo).unwrap().archived_at = Some(Utc::now());
            json_file::save(&paths::registry_json(dir.path()), &reg).unwrap();
        }
        let before = fs::read(paths::todos_json(dir.path())).unwrap();
        assert!(store
            .add(under(&p.id))
            .unwrap_err()
            .to_string()
            .contains("archived"));
        assert!(store
            .change(
                &other.id,
                Actor::default(),
                Change::Reparent(Some(p.id.clone()))
            )
            .is_err());
        assert!(store.reopen(&p.id, Actor::default()).is_err());
        assert!(store
            .undo(&released, Actor::default())
            .unwrap_err()
            .is::<StaleUndo>());
        assert_eq!(fs::read(paths::todos_json(dir.path())).unwrap(), before);
    }
}

#[test]
fn moving_a_branch_restores_claims_and_preserves_done_and_unrelated_edits() {
    let (_dir, registry, store) = setup();
    let (w, _) = registry.create("dev", "work", &[]).unwrap();
    let (other, _) = registry.create("dev", "other", &[]).unwrap();
    let p = store.add(new("parent")).unwrap();
    let branch = store.add(under(&p.id)).unwrap();
    let leaf = store.add(under(&branch.id)).unwrap();
    let end = store.add(under(&leaf.id)).unwrap();
    let destination = store
        .add(NewTodo {
            target: Some(Target::Workspace(w)),
            ..new("target")
        })
        .unwrap();
    let actor = |workspace| Actor {
        workspace: Some(workspace),
        session: Some("agent".into()),
    };
    let claim = |id: &str, w| {
        store
            .change(id, actor(w), Change::Claim { force: false })
            .unwrap()
            .item
            .claimed_by
    };
    let kept = claim(&branch.id, w);
    let released = claim(&leaf.id, other);
    let finished = store.done(&end.id, actor(other)).unwrap().item;
    let change = |op| {
        store
            .change(&branch.id, Actor::default(), op)
            .unwrap()
            .receipt
            .unwrap()
    };
    let attach = change(Change::Reparent(Some(destination.id.clone())));
    assert_eq!(store.show(&branch.id).unwrap().claimed_by, kept);
    assert_eq!(store.show(&leaf.id).unwrap().claimed_by, None);
    assert_eq!(store.show(&end.id).unwrap().workspace, Some(w));
    let done = change(Change::Done);
    store.undo(&done, actor(w)).unwrap();
    let archive = change(Change::ArchiveMove(w));
    assert_eq!(store.show(&branch.id).unwrap().claimed_by, None);
    assert_eq!(store.show(&leaf.id).unwrap().workspace, None);
    store
        .change(&leaf.id, Actor::default(), Change::Note("keep"))
        .unwrap();
    store.undo(&archive, Actor::default()).unwrap();
    let restored = store.undo(&attach, Actor::default()).unwrap().item;
    assert_eq!(restored.parent.as_ref(), Some(&p.id));
    assert_eq!(restored.claimed_by, kept);
    let leaf = store.show(&leaf.id).unwrap();
    assert_eq!(leaf.claimed_by, released);
    assert_eq!(leaf.notes[0].text, "keep");
    assert_eq!(store.show(&end.id).unwrap().completion, finished.completion);
    let moved = change(Change::Move(Target::Workspace(w)));
    assert!(store.show(&branch.id).unwrap().parent.is_none());
    registry.archive(other, true).unwrap();
    assert!(store.undo(&moved, Actor::default()).unwrap().skipped_claim);
    assert!(store.show(&leaf.id).unwrap().claimed_by.is_none());
}

#[test]
fn new_children_and_invalid_former_parents_make_undo_stale() {
    let (_dir, registry, store) = setup();
    let (w, _) = registry.create("dev", "work", &[]).unwrap();
    let p = store.add(new("parent")).unwrap();
    let child = store.add(under(&p.id)).unwrap();
    let detach = store
        .change(&child.id, Actor::default(), Change::Reparent(None))
        .unwrap()
        .receipt
        .unwrap();
    store
        .change(
            &p.id,
            Actor::default(),
            Change::Reparent(Some(child.id.clone())),
        )
        .unwrap();
    assert!(store
        .undo(&detach, Actor::default())
        .unwrap_err()
        .is::<StaleUndo>());
    store.rm(&p.id).unwrap();
    assert!(store
        .undo(&detach, Actor::default())
        .unwrap_err()
        .is::<StaleUndo>());
    let moved = store
        .change(
            &child.id,
            Actor::default(),
            Change::Move(Target::Workspace(w)),
        )
        .unwrap()
        .receipt
        .unwrap();
    let added = store.add(under(&child.id)).unwrap();
    assert!(store
        .undo(&moved, Actor::default())
        .unwrap_err()
        .is::<StaleUndo>());
    assert_eq!(store.show(&added.id).unwrap().workspace, Some(w));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]
    #[test]
    fn forest_machine(steps in prop::collection::vec((0usize..7, 0usize..7, 0u8..8), 8..30)) {
        let (dir, registry, store) = setup();
        let (w, _) = registry.create("dev", "work", &[]).unwrap();
        let repo = registry.load().unwrap().spaces["dev"].harness;
        let mut ids = vec![store.add(new("root")).unwrap().id];
        let mut parents = [None; 7];
        let mut scoped = [false; 7];
        let mut done = [false; 7];
        for (i, parent) in parents.iter_mut().enumerate().skip(1) {
            ids.push(store.add(under(&ids[i-1])).unwrap().id);
            *parent = Some(i-1);
        }
        for (i, j, op) in steps {
            let change = |change| store.change(&ids[i], Actor::default(), change);
            let descendants: Vec<_> = (0..ids.len()).filter(|&n|
                std::iter::successors(Some(n), |&k| parents[k]).any(|k| k == i)
            ).collect();
            match op {
                0..=2 => {
                    let parent = (op != 0).then_some(j);
                    let result = change(Change::Reparent(parent.map(|n| ids[n].clone())));
                    if parent.is_some() && descendants.contains(&j) {
                        prop_assert!(result.is_err());
                    } else {
                        result.unwrap();
                        parents[i] = parent;
                        if parent.is_some() {
                            for &k in &descendants { scoped[k] = scoped[j]; }
                        }
                    }
                }
                3 | 4 => {
                    let target = if op == 3 { Target::Workspace(w) } else { Target::Space("dev".into()) };
                    change(Change::Move(target)).unwrap();
                    if scoped[i] != (op == 3) { parents[i] = None; }
                    for &k in &descendants { scoped[k] = op == 3; }
                }
                5 => {
                    change(if done[i] { Change::Reopen } else { Change::Done }).unwrap();
                    done[i] = !done[i];
                }
                6 if descendants.len() > 1 => {
                    let err = store.rm(&ids[i]).unwrap_err().to_string();
                    for (k, parent) in parents.iter().enumerate() {
                        if *parent == Some(i) { prop_assert!(err.contains(&ids[k])); }
                    }
                }
                _ => {
                    let action = if parents[i].is_some() && j % 2 == 0 {
                        Change::Reparent(None)
                    } else if scoped[i] {
                        Change::Move(Target::Space("dev".into()))
                    } else {
                        Change::Move(Target::Workspace(w))
                    };
                    let receipt = change(action).unwrap().receipt.unwrap();
                    let k = descendants[j % descendants.len()];
                    let offset = store.change(&ids[k], Actor::default(), Change::Move(Target::Repo(repo)))
                        .unwrap().receipt.unwrap();
                    let path = paths::todos_json(dir.path());
                    let bytes = fs::read(&path).unwrap();
                    prop_assert!(store.undo(&receipt, Actor::default()).unwrap_err().is::<StaleUndo>());
                    prop_assert_eq!(fs::read(path).unwrap(), bytes);
                    store.undo(&offset, Actor::default()).unwrap();
                    store.undo(&receipt, Actor::default()).unwrap();
                }
            }
            let items = store.snapshot().unwrap();
            for (k, item) in items.iter().enumerate() {
                prop_assert_eq!(item.parent.as_ref(), parents[k].map(|n| &ids[n]));
                prop_assert_eq!(item.workspace, scoped[k].then_some(w));
                prop_assert_eq!(item.repo, None);
                prop_assert_eq!(item.done_at.is_some(), done[k]);
            }
        }
    }
}

#[test]
fn opposing_reparents_serialize_and_descendant_claim_turnover_invalidates_undo() {
    let (dir, registry, store) = setup();
    let (w, _) = registry.create("dev", "work", &[]).unwrap();
    let a = store.add(new("a")).unwrap().id;
    let b = store.add(new("b")).unwrap().id;
    let barrier = Barrier::new(2);
    let attach = |child: &str, parent: &str| {
        barrier.wait();
        store.change(
            child,
            Actor::default(),
            Change::Reparent(Some(parent.to_owned())),
        )
    };
    let (root, child) = std::thread::scope(|scope| {
        let first = scope.spawn(|| attach(&a, &b));
        let second = attach(&b, &a);
        match (first.join().unwrap(), second) {
            (Ok(_), Err(_)) => (&b, &a),
            (Err(_), Ok(_)) => (&a, &b),
            other => panic!("exactly one attachment can commit: {other:?}"),
        }
    });
    assert_eq!(store.show(child).unwrap().parent.as_ref(), Some(root));
    let moved = store
        .change(root, Actor::default(), Change::Move(Target::Workspace(w)))
        .unwrap()
        .receipt
        .unwrap();
    let actor = Actor {
        workspace: Some(w),
        session: Some("worker".into()),
    };
    store
        .change(child, actor.clone(), Change::Claim { force: false })
        .unwrap();
    store.change(child, actor, Change::Unclaim).unwrap();
    let path = paths::todos_json(dir.path());
    let before = fs::read(&path).unwrap();
    assert!(store
        .undo(&moved, Actor::default())
        .unwrap_err()
        .is::<StaleUndo>());
    assert_eq!(fs::read(path).unwrap(), before);
}
