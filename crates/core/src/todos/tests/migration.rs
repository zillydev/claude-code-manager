use super::*;

#[test]
fn migration_matches_golden_and_resumes_only_identical_backup() {
    let (dir, _, store) = setup();
    let path = paths::todos_json(dir.path());
    let backup = dir.path().join("todos.v1.json");
    let source = include_bytes!("v1.json");
    fs::write(&path, source).unwrap();
    assert!(format!("{:#}", store.load().err().unwrap()).contains("migrate-v2"));
    fs::write(&backup, "different").unwrap();
    assert!(store.migrate_v2().is_err());
    assert_eq!(fs::read(&path).unwrap(), source);
    assert_eq!(fs::read(&backup).unwrap(), b"different");
    fs::write(&backup, source).unwrap();
    assert_eq!(store.migrate_v2().unwrap().count, 2);
    let bytes = fs::read(&path).unwrap();
    let mut result: Value = serde_json::from_slice(&bytes).unwrap();
    for item in result["items"].as_array_mut().unwrap() {
        for key in ["revision", "ownership"] {
            let id = item.as_object_mut().unwrap().remove(key).unwrap();
            assert!(serde_json::from_value::<Uuid>(id).is_ok());
        }
    }
    assert_eq!(
        result,
        serde_json::from_str::<Value>(include_str!("v2.json")).unwrap()
    );
    assert!(!store.migrate_v2().unwrap().migrated);
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(fs::read(backup).unwrap(), source);
}

#[test]
fn claims_require_an_eligible_owner_and_workspace_claims_need_a_session() {
    let (dir, registry, store) = setup();
    let (w, _) = registry.create("dev", "work", &[]).unwrap();
    let (dead, _) = registry.create("dev", "dead", &[]).unwrap();
    registry.archive(dead, false).unwrap();
    let mut rows = vec![];
    for (i, id) in [w, w, dead, Uuid::new_v4()].into_iter().enumerate() {
        let mut item = json!({"id":format!("{i:06x}"),"title":"Task","space":"dev","kind":"bug","claimed_by":id,"created_at":"2026-01-01T00:00:00Z"});

        if i == 1 {
            item["workspace"] = json!(w);
        }
        rows.push(item);
    }
    let raw = json!({"version":1,"items":rows}).to_string();
    fs::write(paths::todos_json(dir.path()), &raw).unwrap();
    assert_eq!(
        store.migrate_v2().unwrap().released,
        ["000001", "000002", "000003"]
    );
    assert_eq!(
        store.show("000000").unwrap().claimed_by.unwrap().workspace,
        w
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("todos.v1.json")).unwrap(),
        raw
    );
}

#[test]
fn migration_rejects_invalid_input_and_accepts_empty_documents() {
    let (dir, _, store) = setup();
    let path = paths::todos_json(dir.path());
    for raw in [
        "{",
        r#"{"items":[]}"#,
        r#"{"version":1,"items":[],"extra":1}"#,
        r#"{"version":3,"items":[]}"#,
    ] {
        fs::write(&path, raw).unwrap();
        assert!(store.migrate_v2().is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);
        assert!(!dir.path().join("todos.v1.json").exists());
    }
    fs::write(path, r#"{"version":1,"items":[]}"#).unwrap();
    assert!(store.migrate_v2().unwrap().migrated);
    assert!(store.load().unwrap().items.is_empty());
}
