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
        actor: Actor::default(),
        body: None,
        tags: &[],
        after: &[],
        attachments: &[],
        claim: false,
        target: Some(Target::Space("dev".into())),
        parent: None,
    }
}

fn row(id: &str) -> Value {
    json!({"id":id,"title":format!("title {id}"),"space":"dev","ownership":Uuid::new_v4(),"revision":Uuid::new_v4(),"updated_at":"2026-12-20T00:00:00Z","created_at":"2026-12-20T00:00:00Z"})
}

#[test]
fn missing_reads_empty_and_invalid_documents_never_get_replaced() {
    let (dir, _, store) = setup();
    let path = paths::todos_json(dir.path());
    assert!(store.list(Query::new(Scope::All)).unwrap().is_empty());
    assert!(!path.exists());
    let valid = row("aaaaaa");
    let mut missing = valid.clone();
    missing.as_object_mut().unwrap().remove("space");
    let mut both = valid.clone();
    both["repo"] = json!(Uuid::now_v7());
    both["workspace"] = json!(Uuid::now_v7());
    let mut bad = vec![
        json!({"version":2,"items":[both]}).to_string(),
        "{".to_owned(),
        "{}".into(),
        json!({"version":1,"items":[]}).to_string(),
        json!({"version":3,"items":[]}).to_string(),
        json!({"version":2,"items":[],"extra":true}).to_string(),
        json!({"version":2,"items":[missing]}).to_string(),
        json!({"version":2,"items":[valid,valid]}).to_string(),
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
        ("done_by", json!({})),
        ("done_at", json!("2026-12-20T01:00:00Z")),
        (
            "notes",
            json!([{"text":"ok","at":"2026-12-20T01:00:00Z","by":1}]),
        ),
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
        bad.push(json!({"version":2,"items":[task]}).to_string());
    }
    for name in [
        "../foo".into(),
        "b".repeat(63),
        format!("{}.PNG", "b".repeat(64)),
    ] {
        let mut task = valid.clone();
        task["attachments"] = json!([{"name":name,"display_name":"f"}]);
        bad.push(json!({"version":2,"items":[task]}).to_string());
    }
    for raw in bad {
        fs::write(&path, &raw).unwrap();
        assert!(store.load().is_err(), "{raw}");
        assert!(store.gc().is_err(), "{raw}");
        assert!(store.add(new("x")).is_err(), "{raw}");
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
    second["claimed_by"] = json!({"workspace":uuid,"session":"test","at":second["created_at"]});
    let path = paths::todos_json(dir.path());
    fs::write(
        path,
        json!({"version":2,"items":[second,first,row("efffee")]}).to_string(),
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
    let sorted = store.list(Query::new(Scope::All)).unwrap();
    assert_eq!(
        sorted.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        ["abcd12", "abcd22", "efffee"]
    );
    let shown = store.show("abcd1").unwrap();
    assert_eq!(shown.state, "ready");
    assert!(shown.unmet_blockers.is_empty());
    let change = |r| store.change("abcd1", Actor::default(), Change::Unblock(r));
    assert!(change("ccff").is_err());
    assert_eq!(change("[CCFF11]").unwrap().item.blocked_by, ["dddddd"]);
    assert!(change("ccff11").is_err());
    assert_eq!(store.show("abcd2").unwrap().state, "stale");
    let before = store.load().unwrap().items;
    let gc = store.gc().unwrap();
    let after = store.load().unwrap().items;
    assert_ne!(
        before[0].ownership, after[0].ownership,
        "clearing a stale claim invalidates ownership receipts"
    );
    assert_eq!(
        before[1].ownership, after[1].ownership,
        "pruning missing blockers preserves ownership receipts"
    );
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
            item["parent"] = json!(format!("{:06x}", i - 1));
        }
        items.push(serde_json::from_value::<Todo>(item).unwrap());
    }
    let mut data = Data { version: 2, items };
    data.validate().unwrap();
    data.items[0].parent = Some(format!("{:06x}", 11999));
    assert!(data.validate().is_err());
    data.items[0].parent = None;
    data.items[0].blocked_by.push(format!("{:06x}", 11999));
    assert!(data.validate().is_err());
}

#[test]
fn failed_publish_removes_new_files_and_preserves_existing_blobs() {
    let (dir, _, store) = setup();
    let file = dir.path().join("one.TXT");
    fs::write(&file, "one").unwrap();
    let t = store
        .add(NewTodo {
            attachments: std::slice::from_ref(&file),
            ..new("one")
        })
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
    assert!(store.add(new("first")).is_err());
    assert!(
        !todos.exists(),
        "acquire registry.json.lock before touching todos.json.lock"
    );
    fs::remove_dir(&registry).unwrap();
    let t = store.add(new("first")).unwrap();
    fs::remove_file(&registry).unwrap();
    fs::create_dir(&registry).unwrap();
    store
        .change(&t.id, Actor::default(), Change::Note("single lock"))
        .unwrap();
    assert!(store.gc().is_err());
    fs::remove_file(&todos).unwrap();
    for change in [
        Change::Reparent(None),
        Change::Move(Target::Space("dev".into())),
    ] {
        assert!(store.change(&t.id, Actor::default(), change).is_err());
        assert!(
            !todos.exists(),
            "tree changes must acquire registry.json.lock first"
        );
    }
    fs::create_dir(&todos).unwrap();
    assert!(store.done(&t.id, Actor::default()).is_err());
    fs::remove_dir(&todos).unwrap();
    assert_eq!(store.show(&t.id).unwrap().notes.len(), 1);
}

#[test]
fn concurrent_snapshot_reads_and_writers_preserve_every_update() {
    let (dir, _, store) = setup();
    let root = dir.path();
    let t = store.add(new("shared")).unwrap();
    let gate = Barrier::new(8);
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                let other = TodoStore::new(root);
                gate.wait();
                for _ in 0..8 {
                    other.add(new("another")).unwrap();
                    other
                        .change(&t.id, Actor::default(), Change::Note("note"))
                        .unwrap();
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
    let (_dir, registry, store) = setup();
    let (id, _) = registry.create("dev", "work", &[]).unwrap();

    for i in 0..32 {
        let gate = Barrier::new(2);
        let (archived, assigned) = std::thread::scope(|s| {
            let writer = s.spawn(|| {
                gate.wait();
                store.add(NewTodo {
                    target: Some(Target::Workspace(id)),
                    ..new("race")
                })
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
            store.done(&todo.id, Actor::default()).unwrap();
        }
        registry.unarchive(id).unwrap();
    }
}

mod lifecycle;
mod migration;
mod nesting;
