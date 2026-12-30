use super::*;
use std::fs;

#[test]
fn strict_harness() {
    let valid =
        "clone='x/{name}'\ngithub_account='someone'\n[kinds.sample]\ntitle='Samples'\ndefault=true";
    let config = SpaceConfig::parse(valid).unwrap();
    assert!(config.kb.is_none() && config.protected_files.is_empty());
    for bad in [
        "",
        "clone='a'",
        "github_account='b'",
        "clone=1\ngithub_account='a'",
        "clone=''\ngithub_account='a'",
    ] {
        assert!(SpaceConfig::parse(bad).is_err());
    }
    for bad in [
        "other=1",
        "clone='dup'",
        "protected_files=[1]",
        "kb=false",
        "[unknown]",
    ] {
        assert!(SpaceConfig::parse(&format!("{valid}\n{bad}")).is_err());
    }
}

#[test]
fn rollback_after_template_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let store = RegistryStore::new(tmp.path());
    let space = testkit::space(&store, "dev", tmp.path()).unwrap();
    let path = crate::store::paths::registry_json(tmp.path());
    let before = fs::read(&path).unwrap();
    let template = space.repo_path(space.harness).join("kinds/sample/template");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(tmp.path(), template.join("cycle")).unwrap();
        assert!(store.create("dev", "broken", &[]).is_err());
        assert_eq!(fs::read_dir(space.root.join("w")).unwrap().count(), 0);
        fs::remove_file(template.join("cycle")).unwrap();
    }
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn failed_atomic_rename_removes_only_unpublished_folders() {
    let tmp = tempfile::tempdir().unwrap();
    let store = RegistryStore::new(tmp.path());
    let path = crate::store::paths::registry_json(tmp.path());
    let kept = tmp.path().join("kept");
    fs::create_dir(&kept).unwrap();
    let unpublished = tmp.path().join("unpublished");
    let error = store
        .update(|_, rollback| {
            rollback.create(&unpublished)?;
            fs::write(unpublished.join("file"), "data")?;
            // The destination becomes a directory between loading and publishing the snapshot.
            fs::create_dir(&path)?;
            Ok(())
        })
        .unwrap_err();
    assert!(format!("{error:#}").contains("writing"));
    assert!(!unpublished.exists());
    assert!(kept.is_dir());
}

#[test]
fn invalid_snapshots_fail_closed_before_mutation() {
    let tmp = tempfile::tempdir().unwrap();
    let store = RegistryStore::new(tmp.path());
    testkit::space(&store, "dev", tmp.path()).unwrap();
    let (id, _) = store.create("dev", "first", &["reserved".into()]).unwrap();
    let (second, _) = store.create("dev", "other", &[]).unwrap();
    let path = crate::store::paths::registry_json(tmp.path());
    let data: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for (pointer, value) in [
        (
            format!("/workspaces/{second}/name"),
            serde_json::json!("RESERVED"),
        ),
        (
            format!("/workspaces/{id}/path"),
            serde_json::json!("/other"),
        ),
        ("/spaces/dev/harness".to_string(), serde_json::json!(id)),
        ("/version".to_string(), serde_json::json!(2)),
    ] {
        let mut bad = data.clone();
        *bad.pointer_mut(&pointer).unwrap() = value;
        let bytes = bad.to_string();
        fs::write(&path, &bytes).unwrap();
        assert!(store.create("dev", "ignored", &[]).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), bytes);
    }
}

#[test]
fn naming_is_conditional_and_aliases_reserve_labels() {
    let tmp = tempfile::tempdir().unwrap();
    let store = RegistryStore::new(tmp.path());
    testkit::space(&store, "dev", tmp.path()).unwrap();
    let (id, w) = store.create("dev", "", &["reserved".into()]).unwrap();
    let (_, other) = store.create("dev", "", &[]).unwrap();
    assert!(store.name_untitled(&other.path, "RESERVED").is_err());
    assert_eq!(
        store.name_untitled(&w.path, "Title").unwrap().unwrap().0,
        id
    );
    assert!(store.name_untitled(&w.path, "Later").unwrap().is_none());
    let (id, _) = store.create("dev", "Title", &[]).unwrap();
    assert!(store
        .edit(id, Edit::Rename("Next"))
        .unwrap()
        .aliases
        .is_empty());
    let w = store.edit(id, Edit::Rename("new")).unwrap();
    assert_eq!(w.aliases, ["Next"]);
    assert_eq!(
        store.edit(id, Edit::Rename("NEXT")).unwrap().aliases,
        ["new"]
    );
}

#[test]
fn an_interrupted_unpublished_workspace_is_kept_and_blocks_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let store = RegistryStore::new(tmp.path());
    let space = testkit::space(&store, "dev", tmp.path()).unwrap();
    let id = Uuid::now_v7();
    let base = space.root.join("w");
    let orphan = base.join(id.to_string());
    fs::create_dir_all(&orphan).unwrap();
    fs::write(orphan.join("notes"), "local").unwrap();
    fs::write(
        base.join(".ccm-creating.json"),
        serde_json::to_vec(&id).unwrap(),
    )
    .unwrap();
    store.create("dev", "new", &[]).unwrap();
    assert_eq!(fs::read_to_string(orphan.join("notes")).unwrap(), "local");
}

#[test]
fn a_creation_asked_for_again_is_the_workspace_it_made() {
    let tmp = tempfile::tempdir().unwrap();
    let store = RegistryStore::new(tmp.path());
    testkit::space(&store, "dev", tmp.path()).unwrap();
    let new = NewWorkspace {
        space: "dev",
        creation: Some(Uuid::now_v7()),
        ..NewWorkspace::default()
    };
    let ids: HashSet<Uuid> = std::thread::scope(|s| {
        let asks: Vec<_> = (0..4)
            .map(|_| s.spawn(|| store.create_new(&new).unwrap().0))
            .collect();
        asks.into_iter().map(|ask| ask.join().unwrap()).collect()
    });
    assert_eq!((ids.len(), store.load().unwrap().workspaces.len()), (1, 1));
    let (id, w) = store
        .create_new(&NewWorkspace {
            kind: Some("review"),
            ..new
        })
        .unwrap();
    assert!(ids.contains(&id));
    assert_eq!(w.kind, "review", "the type chosen since");
    assert!(w.path.join("title").is_file());

    let other = NewWorkspace {
        creation: Some(Uuid::now_v7()),
        ..new
    };
    assert_ne!(store.create_new(&other).unwrap().0, id);
    store.archive(id, false).unwrap();
    assert_ne!(
        store.create_new(&new).unwrap().0,
        id,
        "one put away since takes no session"
    );
}

/// Holds an archive lease for the test below, in a process of its own to kill.
#[test]
fn lease_holder() {
    let Some(dir) = std::env::var_os("CCM_TEST_LEASE") else {
        return;
    };
    let store = RegistryStore::new(dir);
    let id = *store.load().unwrap().workspaces.keys().next().unwrap();
    let _lease = store.lease_archive(id).unwrap();
    std::thread::sleep(std::time::Duration::from_secs(60));
}

#[test]
fn an_archive_lease_keeps_sessions_out_until_its_process_ends() {
    use std::process::{Command, Stdio};
    let tmp = tempfile::tempdir().unwrap();
    let store = RegistryStore::new(tmp.path());
    testkit::space(&store, "dev", tmp.path()).unwrap();
    let (id, w) = store.create("dev", "one", &[]).unwrap();
    let admitted = || store.admit_session(&w.path).map(|(_, owner)| owner);
    assert_eq!(admitted().unwrap(), Some(id));
    let mut holder = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "registry::tests::lease_holder"])
        .env("CCM_TEST_LEASE", tmp.path())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let until = |held: bool| {
        (0..2000).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(5));
            store.archiving(id).unwrap() == held
        })
    };
    let taken = until(true);
    let refused = admitted();
    holder.kill().unwrap();
    holder.wait().unwrap();
    assert!(taken);
    let refused = refused.unwrap_err().to_string();
    assert!(refused.contains("reserved for archive"), "{refused}");
    assert!(until(false), "the kernel lets go of a dead process's lease");
    assert_eq!(admitted().unwrap(), Some(id));

    // The archive that holds it may still go on.
    let lease = store.lease_archive(id).unwrap();
    assert!(admitted().is_err());
    let archived = store.archive_with(&lease, ArchiveOptions::default());
    assert!(matches!(archived.unwrap(), ArchiveResult::Archived(..)));
}

#[test]
fn kinds_require_one_default_valid_keys_titles_and_unique_repo_grouping() {
    let parse =
        |table: &str| SpaceConfig::parse(&format!("clone='x'\ngithub_account='a'\n{table}"));
    for bad in [
        "",
        "[kinds]",
        "kinds=[]",
        "[kinds.a]\ndefault=true",
        "[kinds.a]\ntitle='  '\ndefault=true",
        "[kinds.a]\ntitle='A'",
        "[kinds.a]\ntitle='A'\ndefault=true\nunknown=1",
        "[kinds.a]\ntitle='A'\ndefault=true\narchive_needs='Verdict'",
        "[kinds.a]\ntitle='A'\ndefault=true\nby_repo=1",
        "[kinds.a]\ntitle='A'\ndefault=true\n[kinds.b]\ntitle='B'\ndefault=true",
        "[kinds.a]\ntitle='A'\ndefault=true\nby_repo=true\n[kinds.b]\ntitle='B'\nby_repo=true",
    ] {
        assert!(parse(bad).is_err(), "{bad}");
    }
    for key in ["", "A", "1x", "-a", "a_b", "a.b", "../x", "ä"] {
        assert!(
            parse(&format!("[kinds.'{key}']\ntitle='A'\ndefault=true")).is_err(),
            "{key}"
        );
    }
    assert!(parse("[kinds.a-b2]\ntitle='A'\ndefault=true").is_ok());
}

#[test]
fn former_paths_are_session_only_and_cannot_claim_another_workspaces_folders() {
    let tmp = tempfile::tempdir().unwrap();
    let store = RegistryStore::new(tmp.path());
    let space = testkit::space(&store, "dev", tmp.path()).unwrap();
    let (a, one) = store.create("dev", "one", &[]).unwrap();
    let (b, _) = store.create("dev", "two", &[]).unwrap();
    let old = space.root.join("old");
    fs::create_dir(&old).unwrap();
    let file = crate::store::paths::registry_json(tmp.path());
    let mut data = serde_json::to_value(store.load().unwrap()).unwrap();
    data["workspaces"][a.to_string()]["former_paths"] =
        serde_json::json!([old, space.root.join("gone")]);
    fs::write(&file, data.to_string()).unwrap();
    let reg = store.load().unwrap();
    assert!(reg.containing(&old).is_none());
    assert!(reg.resolve(&old, None).is_err());
    for bad in [
        one.path,
        old.join("nested"),
        "relative".into(),
        space.root.join("../elsewhere"),
    ] {
        data["workspaces"][b.to_string()]["former_paths"] = serde_json::json!([bad]);
        fs::write(&file, data.to_string()).unwrap();
        assert!(store.load().is_err(), "{bad:?}");
    }
}

#[test]
fn work_in_a_former_folder_goes_on_in_the_workspace_that_moved() {
    let tmp = tempfile::tempdir().unwrap();
    let store = RegistryStore::new(tmp.path());
    let space = testkit::space(&store, "dev", tmp.path()).unwrap();
    let (id, w) = store.create("dev", "one", &[]).unwrap();
    let mut reg = store.load().unwrap();
    let old = space.root.join("Old");
    let one = reg.workspaces.get_mut(&id).unwrap();
    one.former_paths = vec![old.clone()];
    fs::create_dir_all(w.path.join("worktrees/app")).unwrap();
    let to = |p: &str| reg.moved_to(&space.root.join(p)).unwrap();
    assert_eq!(to("old/worktrees/app"), Some(w.path.join("worktrees/app")));
    assert_eq!(to("Old/gone"), Some(w.path.clone()));
    assert_eq!(to("Old"), Some(w.path.clone()));
    assert_eq!(to("older"), None);
    reg.workspaces.get_mut(&id).unwrap().archived_at = Some(chrono::Utc::now());
    let error = reg.moved_to(&old).unwrap_err().to_string();
    assert!(error.contains(&format!("unarchive {id}")), "{error}");
}

#[test]
fn session_folders_ignore_ascii_case_but_have_one_owner() {
    let tmp = tempfile::tempdir().unwrap();
    let store = RegistryStore::new(tmp.path());
    let space = testkit::space(&store, "dev", tmp.path()).unwrap();
    let (a, _) = store.create("dev", "one", &[]).unwrap();
    let (b, _) = store.create("dev", "two", &[]).unwrap();
    let mut reg = store.load().unwrap();
    reg.workspaces
        .get_mut(&a)
        .unwrap()
        .former_paths
        .push(space.root.join("Old"));
    let index = reg.session_index();
    for path in ["Old/sub", "old/sub"] {
        assert_eq!(index.owner(&space.root.join(path)), Some(a));
    }
    assert_eq!(index.owner(&space.root.join("older/sub")), None);
    assert_eq!(
        index.owner(&space.root.join("W").join(a.to_string())),
        Some(a)
    );
    for path in ["old", "oLd/nested"] {
        reg.workspaces.get_mut(&b).unwrap().former_paths = vec![space.root.join(path)];
        assert!(reg.validate().is_err(), "{path}");
    }
}

#[test]
fn registry_load_ignores_retired_archive_needs_field_and_drops_it_on_save() {
    let tmp = tempfile::tempdir().unwrap();
    let store = RegistryStore::new(tmp.path());
    testkit::space(&store, "dev", tmp.path()).unwrap();
    let file = crate::store::paths::registry_json(tmp.path());
    let mut data: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    data["spaces"]["dev"]["kinds"][1]["archive_needs"] = serde_json::json!("Verdict");
    fs::write(&file, data.to_string()).unwrap();

    let reg = store.load().unwrap();
    assert_eq!(reg.spaces["dev"].kinds.len(), 2);
    store.create("dev", "demo", &[]).unwrap();
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert!(saved["spaces"]["dev"]["kinds"][1]
        .get("archive_needs")
        .is_none());
}
