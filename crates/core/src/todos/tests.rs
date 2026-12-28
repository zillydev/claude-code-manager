use super::*;
use crate::registry::{testkit, ArchiveResult};
use serde_json::{json, Value};
use std::sync::Barrier;
use tempfile::{tempdir, TempDir};

fn setup() -> (TempDir, RegistryStore, TodoStore) {
    let dir = tempdir().unwrap();
    let registry = RegistryStore::new(dir.path());
    testkit::space(&registry, "dev", dir.path()).unwrap();
    let store = TodoStore::new(dir.path());
    (dir, registry, store)
}

fn new(title: &str) -> NewTodo<'_> {
    NewTodo {
        title,
        kind: Kind::Bug,
        body: None,
        tags: &[],
        after: &[],
        attachments: &[],
        claim: false,
        target: Target::Space("dev"),
    }
}

fn row(id: &str) -> Value {
    json!({"id":id,"title":format!("title {id}"),"space":"dev","kind":"bug","created_at":"2026-12-20T00:00:00Z"})
}

#[test]
fn missing_reads_empty_and_invalid_documents_never_get_replaced() {
    let (dir, _, store) = setup();
    let path = paths::todos_json(dir.path());
    assert!(store.list(dir.path(), Query::default()).unwrap().is_empty());
    assert!(!path.exists());
    let valid = row("aaaaaa");
    let mut missing = valid.clone();
    missing.as_object_mut().unwrap().remove("space");
    let mut both = valid.clone();
    both["repo"] = json!(Uuid::now_v7());
    both["workspace"] = json!(Uuid::now_v7());
    let mut bad = vec![
        json!({"version":1,"items":[both]}).to_string(),
        "{".to_owned(),
        "{}".into(),
        json!({"version":2,"items":[]}).to_string(),
        json!({"version":1,"items":[missing]}).to_string(),
        json!({"version":1,"items":[valid,valid]}).to_string(),
    ];
    for (field, value) in [
        ("title", json!(" ")),
        ("title", json!(" a")),
        ("title", json!("a\nb")),
        ("space", json!("")),
        ("created_at", json!("2026-12-20")),
        ("created_at", json!("2026-12-20T00:00:00+04:00")),
        (
            "notes",
            json!([{"at":"2026-12-20T00:00:00-07:00","text":"invalid offset"}]),
        ),
        ("id", json!("ABCDEF")),
        ("kind", json!("fix")),
        ("tags", json!(["A"])),
        ("tags", json!(["a", "a"])),
        ("body", json!("a\rb")),
        ("claimed_by", json!("main")),
        ("blocked_by", json!(["aaaaaa"])),
        ("blocked_by", json!(["bbbbbb", "bbbbbb"])),
        ("blocked_by", json!(["1234"])),
        ("attachments", json!(["../foo"])),
        ("attachments", json!(["b".repeat(63)])),
        ("attachments", json!([format!("{}.PNG", "b".repeat(64))])),
        ("attachments", json!(["b".repeat(64), "b".repeat(64)])),
        ("notes", json!([{"at":"2026-12-20T01:00:00Z","text":" "}])),
    ] {
        let mut task = valid.clone();
        task[field] = value;
        bad.push(json!({"version":1,"items":[task]}).to_string());
    }
    for raw in bad {
        fs::write(&path, &raw).unwrap();
        assert!(store.load().is_err(), "{raw}");
        assert!(store.gc().is_err(), "{raw}");
        assert!(store.add(dir.path(), new("x")).is_err(), "{raw}");
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);
    }
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(store.load().is_err());
    assert!(store.gc().is_err());
    assert!(path.is_dir());
}

#[test]
fn global_id_resolution_and_dangling_blockers() {
    let (dir, _, store) = setup();
    let mut first = row("abcd12");
    first["blocked_by"] = json!(["ccff11", "dddddd"]);
    let mut second = row("abcd22");
    let uuid = Uuid::new_v4();
    second["space"] = json!("elsewhere");
    second["workspace"] = json!(uuid);
    second["claimed_by"] = json!(uuid);
    let path = paths::todos_json(dir.path());
    fs::write(
        path,
        json!({"version":1,"items":[second,first,row("efffee")]}).to_string(),
    )
    .unwrap();
    for r in ["[ABCD12]", "abcd1", "[ABcd1]"] {
        assert_eq!(store.show(r).unwrap().id, "abcd12");
    }
    assert_eq!(store.show("EFFf").unwrap().id, "efffee");
    for r in ["title", "abc", "efffee0", "ffff", "[efff", "efff]"] {
        assert!(store.show(r).is_err());
    }
    let err = store.show("abcd").unwrap_err().to_string();
    for s in [
        "title abcd12",
        "title abcd22",
        "dev",
        "elsewhere",
        "null",
        &uuid.to_string(),
    ] {
        assert!(err.contains(s), "{err}");
    }
    let all = Query {
        scope: Scope {
            all: true,
            ..Scope::default()
        },
        ..Query::default()
    };
    let sorted = store.list(dir.path(), all).unwrap();
    assert_eq!(
        sorted.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        ["abcd12", "abcd22", "efffee"]
    );
    let shown = store.show("abcd1").unwrap();
    assert_eq!(shown.state, "ready");
    assert!(shown.unmet_blockers.is_empty());
    let change = |r| store.change(dir.path(), "abcd1", Change::Unblock(r));
    assert!(change("ccff").is_err());
    assert_eq!(change("[CCFF11]").unwrap().blocked_by, ["dddddd"]);
    assert!(change("ccff11").is_err());
    assert_eq!(store.show("abcd2").unwrap().state, "stale");
    let gc = store.gc().unwrap();
    assert_eq!(gc.dropped_blockers, ["dddddd"]);
    assert_eq!(gc.cleared_claims, ["abcd22"]);
    assert!(store.show("abcd1").unwrap().blocked_by.is_empty());
}

#[test]
fn validate_long_chains_iteratively_including_cycles() {
    let mut items = Vec::new();
    for i in 0..12000 {
        let mut item = row(&format!("{i:06x}"));
        if i > 0 {
            item["blocked_by"] = json!([format!("{:06x}", i - 1)]);
        }
        items.push(serde_json::from_value::<Todo>(item).unwrap());
    }
    let mut data = Data { version: 1, items };
    data.validate().unwrap();
    data.items[0].blocked_by.push(format!("{:06x}", 11999));
    assert!(data.validate().is_err());
}

#[test]
fn failed_publish_removes_new_files_and_preserves_existing_blobs() {
    let (dir, _, store) = setup();
    let file = dir.path().join("one.TXT");
    fs::write(&file, "one").unwrap();
    let t = store
        .add(
            dir.path(),
            NewTodo {
                attachments: std::slice::from_ref(&file),
                ..new("one")
            },
        )
        .unwrap();
    let keep = &t.attachments[0].path;
    let other = dir.path().join("two");
    fs::write(&other, "two").unwrap();
    let path = paths::todos_json(dir.path());
    let result = store.update(Locks::Todos, |_, data, blobs| {
        blobs.attach(&mut data.items[0].attachments, &[file, other])?;
        blobs.removed.push(t.attachments[0].name.clone());
        data.items[0].attachments.clear();
        fs::rename(&path, dir.path().join("backup"))?;
        fs::create_dir(&path)?;
        Ok(())
    });
    assert!(result.unwrap_err().to_string().contains("writing"));
    assert_eq!(fs::read_to_string(keep).unwrap(), "one");
    assert_eq!(
        fs::read_dir(paths::todo_attachments_dir(dir.path()))
            .unwrap()
            .count(),
        1
    );
    assert!(fs::read_dir(dir.path()).unwrap().all(|e| !e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .ends_with(".tmp")));
}

#[test]
fn fail_closed_on_lock_errors_and_take_the_registry_lock_first() {
    let (dir, _, store) = setup();
    let registry = dir.path().join("registry.json.lock");
    let todos = dir.path().join("todos.json.lock");
    fs::remove_file(&registry).unwrap();
    fs::create_dir(&registry).unwrap();
    assert!(store.add(dir.path(), new("first")).is_err());
    assert!(
        !todos.exists(),
        "acquire registry.json.lock before touching todos.json.lock"
    );
    fs::remove_dir(&registry).unwrap();
    let t = store.add(dir.path(), new("first")).unwrap();
    fs::remove_file(&registry).unwrap();
    fs::create_dir(&registry).unwrap();
    store
        .change(dir.path(), &t.id, Change::Note("single lock"))
        .unwrap();
    assert!(store.gc().is_err());
    fs::remove_file(&todos).unwrap();
    fs::create_dir(&todos).unwrap();
    assert!(store.done(&t.id).is_err());
    assert_eq!(store.show(&t.id).unwrap().notes.len(), 1);
}

#[test]
fn concurrent_snapshot_reads_and_writers_preserve_every_update() {
    let (dir, _, store) = setup();
    let root = dir.path();
    let t = store.add(root, new("shared")).unwrap();
    let gate = Barrier::new(8);
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                let other = TodoStore::new(root);
                gate.wait();
                for _ in 0..8 {
                    other.add(root, new("another")).unwrap();
                    other.change(root, &t.id, Change::Note("note")).unwrap();
                    other.gc().unwrap();
                    other.load().unwrap();
                }
            });
        }
    });
    let data = store.load().unwrap();
    assert_eq!(data.items.len(), 65);
    assert_eq!(data.items[0].notes.len(), 64);
    assert!(data.items.iter().all(|t| model::lower_hex(&t.id, 6)));
}

#[test]
fn archive_and_scope_assignment_are_mutually_exclusive() {
    let (dir, registry, store) = setup();
    let (id, _) = registry.create("dev", "work", &[]).unwrap();
    let reference = id.to_string();
    for i in 0..32 {
        let gate = Barrier::new(2);
        let (archived, assigned) = std::thread::scope(|s| {
            let writer = s.spawn(|| {
                gate.wait();
                store.add(
                    dir.path(),
                    NewTodo {
                        target: Target::Workspace(Some(&reference)),
                        ..new("race")
                    },
                )
            });
            gate.wait();
            let archived = registry.archive(id, false).unwrap();
            (archived, writer.join().unwrap())
        });
        assert_ne!(
            matches!(archived, ArchiveResult::Archived(..)),
            assigned.is_ok(),
            "serialize archive with new workspace todos at iteration {i}"
        );
        if let Ok(todo) = assigned {
            store.done(&todo.id).unwrap();
        }
        registry.unarchive(id).unwrap();
    }
}

#[test]
fn space_kb_is_excluded_from_auto_target_and_only_repo_selection() {
    let (dir, registry, store) = setup();
    let (feature_id, feature_ws) = registry.create("dev", "feature-work", &[]).unwrap();
    let (spike_id, spike_ws) = registry.create("dev", "spike-work", &[]).unwrap();
    let app_id = Uuid::now_v7();
    let kb_id = Uuid::now_v7();
    let reg_path = paths::registry_json(dir.path());
    let mut reg: Value = serde_json::from_slice(&fs::read(&reg_path).unwrap()).unwrap();
    let now = "2026-12-20T00:00:00Z";
    reg["spaces"]["dev"]["kb"] = json!(kb_id);
    reg["repos"][app_id.to_string()] = json!({
        "space": "dev",
        "name": "app",
        "aliases": [],
        "github_id": null,
        "url": "local/app.git",
        "created_at": now,
        "archived_at": null
    });
    reg["repos"][kb_id.to_string()] = json!({
        "space": "dev",
        "name": "kb",
        "aliases": [],
        "github_id": null,
        "url": "local/kb.git",
        "created_at": now,
        "archived_at": null
    });
    reg["workspaces"][feature_id.to_string()]["repos"] = json!([
        {"repo": app_id, "dir": "app", "branch": null},
        {"repo": kb_id, "dir": "kb", "branch": null}
    ]);
    reg["workspaces"][spike_id.to_string()]["repos"] = json!([
        {"repo": kb_id, "dir": "kb", "branch": null}
    ]);
    fs::write(&reg_path, reg.to_string()).unwrap();

    // Auto-targeting in a single-repo workspace with kb also attached targets the non-kb repo.
    let auto_app = store
        .add(
            &feature_ws.path,
            NewTodo {
                target: Target::Auto,
                ..new("auto feature")
            },
        )
        .unwrap();
    assert_eq!(auto_app.repo, Some(app_id));

    // Explicit --repo kb still works from any workspace.
    let explicit_kb = store
        .add(
            &spike_ws.path,
            NewTodo {
                target: Target::Repo("kb"),
                ..new("explicit kb")
            },
        )
        .unwrap();
    assert_eq!(explicit_kb.repo, Some(kb_id));

    let ws_item = store
        .add(
            &feature_ws.path,
            NewTodo {
                target: Target::Workspace(None),
                ..new("ws item")
            },
        )
        .unwrap();
    assert_eq!(ws_item.workspace, Some(feature_id));

    // --only-repo selects app (ignoring kb), and default workspace listing excludes kb todos.
    let only_repo = store
        .list(
            &feature_ws.path,
            Query {
                scope: Scope {
                    only_repo: true,
                    ..Scope::default()
                },
                ..Query::default()
            },
        )
        .unwrap();
    assert_eq!(
        only_repo.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(),
        ["auto feature"]
    );
    let default_list = store.list(&feature_ws.path, Query::default()).unwrap();
    assert_eq!(
        default_list
            .iter()
            .map(|t| t.title.as_str())
            .collect::<Vec<_>>(),
        ["auto feature", "ws item"]
    );

    // Explicit --repo kb listing still returns kb todos.
    let explicit_kb_list = store
        .list(
            &feature_ws.path,
            Query {
                scope: Scope {
                    repo: Some("kb"),
                    only_repo: true,
                    ..Scope::default()
                },
                ..Query::default()
            },
        )
        .unwrap();
    assert_eq!(
        explicit_kb_list
            .iter()
            .map(|t| t.title.as_str())
            .collect::<Vec<_>>(),
        ["explicit kb"]
    );

    // Linked to app with only kb open, its todos are app's, until another repo is open in it too.
    let auto = |title| {
        store.add(
            &spike_ws.path,
            NewTodo {
                target: Target::Auto,
                ..new(title)
            },
        )
    };
    let relink = |repos: &[Uuid]| {
        let mut reg: Value = serde_json::from_slice(&fs::read(&reg_path).unwrap()).unwrap();
        let w = &mut reg["workspaces"][spike_id.to_string()];
        let was = w["repos"].clone();
        w["linked_repo"] = json!(app_id);
        w["repos"] = repos
            .iter()
            .map(|r| json!({"repo": r, "dir": r, "branch": null}))
            .collect();
        fs::write(&reg_path, reg.to_string()).unwrap();
        was
    };
    let was = relink(&[kb_id]);
    let linked = auto("linked").unwrap();
    assert_eq!(linked.repo, Some(app_id));
    let listed = store.list(&spike_ws.path, Query::default()).unwrap();
    assert!(listed.iter().any(|t| t.id == linked.id));
    let harness: Uuid = serde_json::from_value(reg["spaces"]["dev"]["harness"].clone()).unwrap();
    relink(&[app_id, harness]);
    assert!(auto("either").unwrap_err().to_string().contains("--repo"));

    // With none open or linked, its todos are those of the one repo it landed.
    let mut done: Value = serde_json::from_slice(&fs::read(&reg_path).unwrap()).unwrap();
    let w = &mut done["workspaces"][spike_id.to_string()];
    (w["linked_repo"], w["repos"]) = (Value::Null, json!([]));
    w["landed_repos"] = json!([harness]);
    fs::write(&reg_path, done.to_string()).unwrap();
    let landed = auto("landed").unwrap();
    assert_eq!(landed.repo, Some(harness));

    // With another open, a new todo is that one's, and those of the landed repo still show.
    done["workspaces"][spike_id.to_string()]["repos"] =
        json!([{"repo": app_id, "dir": "app", "branch": null}]);
    fs::write(&reg_path, done.to_string()).unwrap();
    let open = auto("open").unwrap();
    assert_eq!(open.repo, Some(app_id));
    let shown = |ready, only_repo| {
        let scope = Scope {
            only_repo,
            ..Scope::default()
        };
        let query = Query {
            scope,
            ready,
            ..Query::default()
        };
        let todos = store.list(&spike_ws.path, query).unwrap();
        [&landed.id, &open.id].map(|id| todos.iter().any(|t| t.id == *id))
    };
    for ready in [false, true] {
        assert_eq!(shown(ready, false), [true, true], "ready: {ready}");
        assert_eq!(shown(ready, true), [false, true], "ready: {ready}");
    }
    store.done(&open.id).unwrap();
    store.done(&landed.id).unwrap();
    store.done(&linked.id).unwrap();
    store.done(&auto_app.id).unwrap();
    reg["workspaces"][spike_id.to_string()]["repos"] = was;
    fs::write(&reg_path, reg.to_string()).unwrap();

    // In a workspace where only kb is attached, Target::Auto and --only-repo must refuse.
    assert!(store
        .add(
            &spike_ws.path,
            NewTodo {
                target: Target::Auto,
                ..new("auto spike")
            },
        )
        .is_err());
    assert!(store
        .list(
            &spike_ws.path,
            Query {
                scope: Scope {
                    only_repo: true,
                    ..Scope::default()
                },
                ..Query::default()
            },
        )
        .is_err());
    assert!(store
        .list(&spike_ws.path, Query::default())
        .unwrap()
        .is_empty());
}
