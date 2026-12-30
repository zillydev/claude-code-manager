use super::*;
use proptest::prelude::*;

fn holder(id: Uuid, session: Option<&str>) -> Actor {
    Actor {
        workspace: Some(id),
        session: session.map(str::to_owned),
    }
}

#[test]
fn linked_repo_alone_rolls_up_and_archived_history_remains() {
    let (dir, registry, store) = setup();
    let (id, _) = registry.create("dev", "work", &[]).unwrap();
    let mut reg = registry.load().unwrap();
    let repo = reg.spaces["dev"].harness;
    reg.workspaces.get_mut(&id).unwrap().landed_repos.push(repo);
    let save = |reg: &Registry| json_file::save(&paths::registry_json(dir.path()), reg).unwrap();
    save(&reg);
    let a = store
        .add(NewTodo {
            target: Some(Target::Workspace(id)),
            ..new("a")
        })
        .unwrap();
    let b = store
        .add(NewTodo {
            target: Some(Target::Workspace(id)),
            ..new("b")
        })
        .unwrap();
    let rows = |done, ready| {
        store
            .list(Query {
                done,
                ready,
                ..Query::new(Scope::Repo(repo))
            })
            .unwrap()
            .len()
    };
    assert_eq!(rows(false, false), 0);
    reg.workspaces.get_mut(&id).unwrap().linked_repo = Some(repo);
    save(&reg);
    assert_eq!(rows(false, false), 2);
    assert_eq!(rows(false, true), 0);
    let receipt = store
        .done(&a.id, Actor::default())
        .unwrap()
        .receipt
        .unwrap();
    assert_eq!(store.archive_blockers(id).unwrap().len(), 1);
    registry.archive(id, true).unwrap();
    assert!(
        store.archive_blockers(id).unwrap().is_empty(),
        "an archived workspace refuses nothing, whatever a stale picker asks"
    );
    assert_eq!(rows(false, false), 0);
    assert_eq!(rows(true, false), 1);
    assert!(store.undo(&receipt, Actor::default()).is_err());
    assert!(store
        .change(&a.id, Actor::default(), Change::Reopen)
        .is_err());
    assert_eq!(
        store.list(Query::new(Scope::Workspace(id))).unwrap()[0].id,
        b.id
    );
}

#[test]
fn inverses_guard_fields_and_completions_without_losing_notes_or_files() {
    let (_dir, registry, store) = setup();
    let (w, _) = registry.create("dev", "work", &[]).unwrap();
    let actor = holder(w, Some("a"));
    let t = store
        .add(NewTodo {
            claim: true,
            actor: actor.clone(),
            ..new("a")
        })
        .unwrap();
    let change = |action| store.change(&t.id, actor.clone(), action).unwrap();
    let edit = |value| Change::Edit {
        title: Some(value),
        body: None,
        add: &[],
        remove: &[],
    };
    change(Change::Note("interleaved"));
    let guard = || Expected {
        title: Some("a"),
        ..Expected::default()
    };
    store
        .conditional(&t.id, actor.clone(), edit("b"), guard())
        .unwrap();
    let err = store
        .conditional(&t.id, actor.clone(), edit("c"), guard())
        .unwrap_err();
    let current = &err.downcast_ref::<Conflict>().unwrap().0;
    assert_eq!(current.title, "b");
    assert_eq!(current.updated_by, Some(actor.clone()));
    let release = change(Change::Unclaim).receipt.unwrap();
    assert!(store
        .conditional(
            &t.id,
            holder(w, Some("b")),
            Change::Claim { force: true },
            Expected {
                claim: Some(t.claimed_by.as_ref()),
                ..Expected::default()
            }
        )
        .is_err());
    let undo = |receipt| store.undo(receipt, Actor::default());
    assert_eq!(undo(&release).unwrap().item.claimed_by, t.claimed_by);
    let one = ["one".into()];
    let two = ["two".into()];
    let tags = change(Change::SetTags(&one)).receipt.unwrap();
    change(Change::SetTags(&two));
    assert!(undo(&tags).unwrap_err().is::<StaleUndo>());
    let first = change(Change::Done);
    assert_eq!(first.item.done_by, Some(actor.clone()));
    assert_eq!(change(Change::Done).item.revision, first.item.revision);
    assert!(change(Change::Done).receipt.is_none());
    let receipt = first.receipt.unwrap();
    change(Change::Note("finished"));
    change(Change::AttachBytes {
        name: "shot.png",
        bytes: b"image",
    });
    assert!(store.gc().unwrap().deleted_attachments.is_empty());
    let restored = undo(&receipt).unwrap().item;
    assert_eq!(restored.claimed_by, t.claimed_by);
    assert_eq!(restored.notes.len(), 2);
    assert_eq!(fs::read(&restored.attachments[0].path).unwrap(), b"image");
    let second = change(Change::Done).receipt.unwrap();
    assert!(undo(&receipt).unwrap_err().is::<StaleUndo>());
    registry.archive(w, false).unwrap();
    assert!(undo(&second).unwrap().skipped_claim);
}

#[test]
fn archive_move_releases_and_restore_respects_ownership() {
    let (_dir, registry, store) = setup();
    let (w, _) = registry.create("dev", "work", &[]).unwrap();
    let t = store
        .add(NewTodo {
            claim: true,
            actor: holder(w, Some("one")),
            target: Some(Target::Workspace(w)),
            ..new("a")
        })
        .unwrap();
    let moved = store
        .change(&t.id, Actor::default(), Change::ArchiveMove(w))
        .unwrap();
    assert!(moved.item.claimed_by.is_none());
    let receipt = moved.receipt.unwrap();
    assert_eq!(
        store
            .undo(&receipt, Actor::default())
            .unwrap()
            .item
            .claimed_by,
        t.claimed_by
    );
    let moved = store
        .change(&t.id, Actor::default(), Change::ArchiveMove(w))
        .unwrap();
    store
        .change(
            &t.id,
            holder(w, Some("two")),
            Change::Claim { force: false },
        )
        .unwrap();
    assert!(store
        .undo(&moved.receipt.unwrap(), Actor::default())
        .is_err());
}

#[test]
fn interrupted_archive_reconciles_only_after_registry_commit() {
    for committed in [false, true] {
        let (dir, registry, store) = setup();
        let (w, _) = registry.create("dev", "work", &[]).unwrap();
        let t = store
            .add(NewTodo {
                actor: holder(w, None),
                claim: true,
                ..new("one")
            })
            .unwrap();
        let reg = registry.load().unwrap();
        let path = paths::registry_json(dir.path());
        let at = Utc::now();
        let result = json_file::locked(&path, || {
            store.archive(&reg, w, at, true, || {
                if committed {
                    let mut next = reg.clone();
                    next.workspaces.get_mut(&w).unwrap().archived_at = Some(at);
                    json_file::save(&path, &next)?;
                }
                anyhow::bail!("interruption")
            })
        });
        assert!(result.is_err() && store.intent().exists());
        let mut projected = store.load().unwrap();
        let original = projected.items[0].ownership;
        store
            .project_releases(&registry.load().unwrap(), &mut projected)
            .unwrap();
        assert_eq!(projected.items[0].ownership != original, committed);
        assert_eq!(store.show(&t.id).unwrap().claimed_by.is_none(), committed);
        store
            .change(&t.id, Actor::default(), Change::Note("safe"))
            .unwrap();
        assert!(!store.intent().exists());
        let recovered = store.load().unwrap();
        assert_eq!(recovered.items[0].claimed_by.is_none(), committed);
        assert_eq!(recovered.items[0].ownership, projected.items[0].ownership);
    }
}

#[test]
fn archive_and_claim_serialize() {
    let (_dir, registry, store) = setup();
    let (w, _) = registry.create("dev", "work", &[]).unwrap();
    let t = store.add(new("todo")).unwrap();
    for _ in 0..12 {
        let gate = Barrier::new(2);
        std::thread::scope(|s| {
            let claim = s.spawn(|| {
                gate.wait();
                store.change(&t.id, holder(w, None), Change::Claim { force: true })
            });
            gate.wait();
            let archived = registry.archive(w, false).unwrap();
            assert_ne!(
                matches!(archived, ArchiveResult::Archived(..)),
                claim.join().unwrap().is_ok()
            );
        });
        registry.archive(w, true).unwrap();
        assert!(store.show(&t.id).unwrap().claimed_by.is_none());
        registry.unarchive(w).unwrap();
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]
    #[test]
    fn claim_and_completion_machine(steps in prop::collection::vec(0u8..15, 1..42)) {
        exercise(steps)?;
    }
}

fn exercise(steps: Vec<u8>) -> Result<(), TestCaseError> {
    let (_dir, registry, store) = setup();
    let (w, _) = registry.create("dev", "work", &[]).unwrap();
    let (other, _) = registry.create("dev", "other", &[]).unwrap();
    let t = store.add(new("item")).unwrap();
    let dep = store
        .add(NewTodo {
            after: std::slice::from_ref(&t.id),
            ..new("dependent")
        })
        .unwrap();
    let mut archived = false;
    let mut done = false;
    let mut scoped = false;
    let mut claim: Option<Actor> = None;
    for op in steps {
        let actor = holder(
            if op == 4 { other } else { w },
            match op {
                0 => None,
                1 => Some("a"),
                _ => Some("b"),
            },
        );
        let change = |action| store.change(&t.id, actor.clone(), action);
        match op {
            0..=4 => {
                let valid = !done && (!archived || op == 4) && (!scoped || (op != 4 && op != 0));
                let allowed = claim.as_ref().is_none_or(|a| {
                    a == &actor || (a.workspace == actor.workspace && a.session.is_none())
                }) || op >= 3;
                let ok = change(Change::Claim { force: op >= 3 }).is_ok();
                prop_assert_eq!(ok, valid && allowed);
                if ok {
                    claim = Some(actor);
                }
            }
            5 => {
                prop_assert_eq!(change(Change::Unclaim).is_ok(), !done);
                claim = None;
            }
            6 | 7 => {
                let ok = op == 6 || !archived;
                let target = if op == 6 {
                    Target::Space("dev".into())
                } else {
                    Target::Workspace(w)
                };
                prop_assert_eq!(change(Change::Move(target)).is_ok(), ok);
                if ok {
                    scoped = op == 7;
                    if scoped
                        && claim
                            .as_ref()
                            .is_some_and(|c| c.workspace != Some(w) || c.session.is_none())
                    {
                        claim = None;
                    }
                }
            }
            8 => {
                change(Change::Done).unwrap();
                done = true;
                claim = None;
            }
            9 => {
                let ok = done && !(scoped && archived);
                prop_assert_eq!(change(Change::Reopen).is_ok(), ok);
                if ok {
                    done = false;
                }
            }
            10 | 11 => {
                let held = claim.as_ref().is_some_and(|c| c.workspace == Some(w));
                let ok = archived || op == 11 || (!held && (!scoped || done));
                let outcome = registry.archive(w, op == 11).unwrap();
                prop_assert_eq!(matches!(outcome, ArchiveResult::Archived(..)), ok);
                if ok {
                    archived = true;
                    if held {
                        claim = None;
                    }
                }
            }
            12 => {
                registry.unarchive(w).unwrap();
                archived = false;
            }
            13 => {
                store.done(&dep.id, actor).unwrap();
            }
            _ => {
                prop_assert!(change(Change::Block(std::slice::from_ref(&dep.id))).is_err());
            }
        }
        let view = store.show(&t.id).unwrap();
        prop_assert_eq!(view.done_at.is_some(), done);
        prop_assert_eq!(view.workspace.is_some(), scoped);
        prop_assert_eq!(view.claimed_by.as_ref().map(Claim::actor), claim.clone());
        prop_assert_eq!(store.show(&dep.id).unwrap().unmet_blockers.is_empty(), done);
        store.load().unwrap().validate().unwrap();
    }
    Ok(())
}

#[test]
fn retry_recovers_failed_todo_save_before_unarchive() {
    let (dir, registry, store) = setup();
    let (w, _) = registry.create("dev", "work", &[]).unwrap();
    let t = store
        .add(NewTodo {
            actor: holder(w, None),
            claim: true,
            ..new("one")
        })
        .unwrap();
    let reg = registry.load().unwrap();
    let path = paths::registry_json(dir.path());
    let todos = paths::todos_json(dir.path());
    let old = dir.path().join("unpublished");
    let at = Utc::now();
    let result = json_file::locked(&path, || {
        store.archive(&reg, w, at, true, || {
            let mut next = reg.clone();
            next.workspaces.get_mut(&w).unwrap().archived_at = Some(at);
            json_file::save(&path, &next)?;
            fs::rename(&todos, &old)?;
            fs::create_dir(&todos)?;
            Ok(())
        })
    });
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("workspace archived"));
    assert!(registry.unarchive(w).is_err());
    fs::remove_dir(&todos).unwrap();
    fs::rename(old, &todos).unwrap();
    registry.unarchive(w).unwrap();
    assert!(store.show(&t.id).unwrap().claimed_by.is_none());
    assert!(!store.intent().exists());
}

#[test]
fn a_replaced_completion_and_a_removed_item_both_report_the_stale_receipt_id() {
    let (_dir, _registry, store) = setup();
    let id = store.add(new("work")).unwrap().id;
    let receipt = store.done(&id, Actor::default()).unwrap().receipt.unwrap();
    let stale_id = || {
        store
            .undo(&receipt, Actor::default())
            .unwrap_err()
            .downcast::<StaleUndo>()
            .unwrap()
            .id
    };
    store.reopen(&id, Actor::default()).unwrap();
    let second = store.done(&id, Actor::default()).unwrap().item;
    assert_eq!(stale_id(), id);
    assert_eq!(store.show(&id).unwrap().completion, second.completion);
    store.rm(&id).unwrap();
    assert_eq!(stale_id(), id);
    assert!(store.snapshot().unwrap().is_empty());
}

#[test]
fn stale_done_receipt_cannot_overwrite_a_reopened_and_reclaimed_todo() {
    let (_dir, registry, store) = setup();
    let (w, _) = registry.create("dev", "work", &[]).unwrap();
    let original = store.add(new("review")).unwrap();
    let done = store.done(&original.id, holder(w, None)).unwrap();
    let receipt = done.receipt.unwrap();
    let reopened = store.reopen(&original.id, Actor::default()).unwrap();
    let actor = holder(w, Some("review"));
    let current = store
        .change(&original.id, actor.clone(), Change::Claim { force: false })
        .unwrap();
    assert!(store.undo(&receipt, Actor::default()).is_err());
    let stale = Expected {
        updated_at: Some(reopened.item.updated_at),
        ..Expected::default()
    };
    let error = store
        .conditional(&original.id, Actor::default(), Change::Unclaim, stale)
        .unwrap_err();
    assert_eq!(
        error.downcast_ref::<Conflict>().unwrap().0.updated_by,
        Some(actor)
    );
    assert_eq!(store.snapshot().unwrap()[0].revision, current.item.revision);
}

#[test]
fn ownership_undo_rejects_release_after_another_claim_and_release() {
    let (dir, registry, store) = setup();
    let (w, _) = registry.create("dev", "work", &[]).unwrap();
    let a = holder(w, Some("a"));
    let b = holder(w, Some("b"));
    let t = store
        .add(NewTodo {
            actor: a.clone(),
            claim: true,
            ..new("task")
        })
        .unwrap();
    let release = store
        .change(&t.id, a.clone(), Change::Unclaim)
        .unwrap()
        .receipt
        .unwrap();
    store
        .change(&t.id, b.clone(), Change::Claim { force: false })
        .unwrap();
    store.change(&t.id, b, Change::Unclaim).unwrap();
    let path = paths::todos_json(dir.path());
    let before = fs::read(&path).unwrap();
    assert!(store.undo(&release, a).unwrap_err().is::<StaleUndo>());
    assert_eq!(fs::read(path).unwrap(), before);
}

#[test]
fn ownership_undo_rejects_a_move_after_a_round_trip() {
    let (_dir, registry, store) = setup();
    let (w, _) = registry.create("dev", "work", &[]).unwrap();
    let t = store.add(new("task")).unwrap();
    let move_to = |target| {
        store
            .change(&t.id, Actor::default(), Change::Move(target))
            .unwrap()
            .receipt
            .unwrap()
    };
    let first = move_to(Target::Workspace(w));
    move_to(Target::Space("dev".into()));
    move_to(Target::Workspace(w));
    let before = store.show(&t.id).unwrap();
    assert!(store
        .undo(&first, Actor::default())
        .unwrap_err()
        .is::<StaleUndo>());
    assert_eq!(store.show(&t.id).unwrap().revision, before.revision);
}

#[test]
fn ownership_undo_walks_back_in_order_across_unrelated_changes() {
    let (_dir, registry, store) = setup();
    let (w, _) = registry.create("dev", "work", &[]).unwrap();
    let actor = holder(w, Some("a"));
    let t = store
        .add(NewTodo {
            actor: actor.clone(),
            claim: true,
            ..new("task")
        })
        .unwrap();
    let change = |action| store.change(&t.id, actor.clone(), action).unwrap();
    let release = change(Change::Unclaim).receipt.unwrap();
    let moved = change(Change::Move(Target::Workspace(w))).receipt.unwrap();
    change(Change::Note("keep"));
    change(Change::AttachBytes {
        name: "file",
        bytes: b"data",
    });
    change(Change::SetTags(&["tag".into()]));
    store.undo(&moved, actor.clone()).unwrap();
    let restored = store.undo(&release, actor).unwrap().item;
    assert_eq!(restored.claimed_by, t.claimed_by);
    assert_eq!(restored.workspace, None);
    assert_eq!(restored.notes[0].text, "keep");
    assert_eq!(restored.attachments.len(), 1);
    assert_eq!(restored.tags, ["tag"]);
}

#[test]
fn undoing_a_reopen_restores_the_finish_and_yields_to_a_later_claim() {
    let (_dir, registry, store) = setup();
    let (w, _) = registry.create("dev", "work", &[]).unwrap();
    let id = store.add(new("ship")).unwrap().id;
    let done = store.done(&id, holder(w, Some("a"))).unwrap().item;
    let reopen = || {
        store
            .reopen(&id, Actor::default())
            .unwrap()
            .receipt
            .unwrap()
    };
    let receipt = reopen();
    let noted = store.change(&id, Actor::default(), Change::Note("kept"));
    assert_eq!(noted.unwrap().item.notes.len(), 2);
    let back = store.undo(&receipt, Actor::default()).unwrap().item;
    assert_eq!(
        (back.done_at, back.done_by, back.completion),
        (done.done_at, done.done_by, done.completion)
    );
    assert_eq!(back.notes.len(), 1);
    assert_eq!(back.notes[0].text, "kept");
    let receipt = reopen();
    store
        .change(&id, holder(w, Some("b")), Change::Claim { force: false })
        .unwrap();
    assert!(store
        .undo(&receipt, Actor::default())
        .unwrap_err()
        .is::<StaleUndo>());
}
