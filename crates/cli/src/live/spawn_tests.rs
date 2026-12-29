use super::*;
use crate::{Cli, Command as CliCommand, SessionOp};
use clap::Parser;
use claude_code_manager_core::registry::{testkit, RegistryStore};
use std::{fs, path::Path};

fn spawn(cfg: &OrchConfig, cwd: &Path, flags: &[&str]) -> Result<String> {
    let args = [
        "ccm",
        "session",
        "spawn",
        "--provider",
        "claude",
        "--cwd",
        cwd.to_str().unwrap(),
        "prompt",
    ];
    let cli = Cli::try_parse_from(args.into_iter().chain(flags.iter().copied())).unwrap();
    let Some(CliCommand::Session {
        op: SessionOp::Live(op),
    }) = cli.command
    else {
        panic!("expected live verb")
    };
    let (Request::Spawn { cwd, .. }, true) = request(&op, cfg, &|_| None)? else {
        panic!("expected spawn")
    };
    Ok(cwd)
}

#[test]
fn spawn_takes_every_provider_by_the_name_a_reader_shows_it_under() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = OrchConfig::in_dir(dir.path());
    let parse = |provider: &str| {
        let cwd = dir.path().to_str().unwrap();
        Cli::try_parse_from([
            "ccm",
            "session",
            "spawn",
            "--provider",
            provider,
            "--cwd",
            cwd,
            "prompt",
        ])
    };
    for named in claude_code_manager_core::store::Provider::ALL {
        let Some(CliCommand::Session {
            op: SessionOp::Live(op),
        }) = parse(named.as_str()).unwrap().command
        else {
            panic!("expected live verb")
        };
        let (request, _) = request(&op, &cfg, &|_| None).unwrap();
        assert!(
            matches!(&request, Request::Spawn { provider, .. } if provider.as_str() == named.as_str()),
            "{request:?}"
        );
    }
    let refused = parse("gemini")
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(
        refused.contains("[possible values: claude, agy, codex, opencode]"),
        "{refused}"
    );
}

const BOTH: &[&str] = &["--allow-worktree", "--allow-unregistered"];

#[test]
fn broken_registry_is_fatal_even_with_both_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = OrchConfig::in_dir(dir.path());
    fs::create_dir_all(&cfg.config_dir).unwrap();
    let path = cfg.config_dir.join("registry.json");
    for text in [
        "{",
        r#"{"version":2,"spaces":{},"repos":{},"workspaces":{}}"#,
    ] {
        fs::write(&path, text).unwrap();
        let error = spawn(&cfg, dir.path(), BOTH).unwrap_err();
        assert!(format!("{error:#}").contains("registry.json"));
    }
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(spawn(&cfg, dir.path(), BOTH).is_err());
}

#[test]
fn unregistered_folders_and_empty_registries_retain_the_linked_worktree_check() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cfg = OrchConfig::in_dir(root);
    let wt = root.join("linked");
    fs::create_dir(&wt).unwrap();
    fs::create_dir_all(root.join("main/.git/worktrees/wt")).unwrap();
    fs::write(wt.join(".git"), "gitdir: ../main/.git/worktrees/wt\n").unwrap();
    fs::write(root.join("main/.git/worktrees/wt/commondir"), "../..\n").unwrap();
    for empty in [false, true] {
        if empty {
            fs::create_dir_all(&cfg.config_dir).unwrap();
            fs::write(
                cfg.config_dir.join("registry.json"),
                r#"{"version":1,"spaces":{},"repos":{},"workspaces":{}}"#,
            )
            .unwrap();
        }
        assert!(spawn(&cfg, root, &[]).is_ok());
        assert!(spawn(&cfg, &wt, &[])
            .unwrap_err()
            .to_string()
            .contains("--allow-worktree"));
        assert!(spawn(&cfg, &wt, &["--allow-worktree"]).is_ok());
    }
    let store = RegistryStore::new(&cfg.config_dir);
    testkit::space(&store, "dev", &root.join("dev")).unwrap();
    for flags in [&[][..], &["--allow-worktree"]] {
        assert!(spawn(&cfg, root, flags)
            .unwrap_err()
            .to_string()
            .contains("--allow-unregistered"));
    }
    assert!(spawn(&cfg, root, &["--allow-unregistered"]).is_ok());
    assert!(spawn(&cfg, &wt, &["--allow-unregistered"])
        .unwrap_err()
        .to_string()
        .contains("--allow-worktree"));
    assert!(spawn(&cfg, &wt, BOTH).is_ok());
}

#[test]
fn only_active_workspace_roots_are_runnable_inside_spaces() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = OrchConfig::in_dir(tmp.path());
    let store = RegistryStore::new(&cfg.config_dir);
    let space = testkit::space(&store, "dev", &tmp.path().join("space")).unwrap();
    let (id, w) = store.create("dev", "", &[]).unwrap();
    let path = w.path;
    let sub = path.join("worktrees/test");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("AGENTS.md"), "latest guidance").unwrap();
    fs::create_dir(space.repo_path(space.harness).join("skills")).unwrap();
    assert_eq!(spawn(&cfg, &path, &[]).unwrap(), path.to_str().unwrap());
    let link = tmp.path().join("alias");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert_eq!(spawn(&cfg, &link, BOTH).unwrap(), path.to_str().unwrap());
    for cwd in [
        &space.root,
        &space.root.join("repos"),
        &space.repo_path(space.harness),
        &space.root.join("w"),
        &sub,
    ] {
        assert!(spawn(&cfg, cwd, BOTH).is_err());
    }
    assert!(spawn(&cfg, &sub, BOTH)
        .unwrap_err()
        .to_string()
        .contains(&format!("--cwd {}", path.display())));
    use claude_code_manager_core::registry::ArchiveResult;
    assert!(matches!(
        store.archive(id, true).unwrap(),
        ArchiveResult::Unsafe(_)
    ));
    assert!(spawn(&cfg, &path, &[]).is_ok());
    assert!(!path.join(".agents/rules").exists());
    assert!(
        !path.join(".agents/skills").exists(),
        "spawn admission must leave missing guidance for sync"
    );
    fs::remove_file(sub.join("AGENTS.md")).unwrap();
    fs::remove_dir(sub).unwrap();
    let sub = path.join("worktrees");
    assert!(matches!(
        store.archive(id, false).unwrap(),
        ArchiveResult::Archived(..)
    ));
    for cwd in [&path, &sub, &link] {
        assert!(spawn(&cfg, cwd, BOTH)
            .unwrap_err()
            .to_string()
            .contains(&format!("ccm workspace unarchive {id}")));
    }
    store.unarchive(id).unwrap();
    assert!(spawn(&cfg, &path, &[]).is_ok());
    let file = cfg.config_dir.join("registry.json");
    let mut invalid: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    invalid["workspaces"][id.to_string()]["path"] = serde_json::json!(space.root);
    fs::write(file, invalid.to_string()).unwrap();
    assert!(format!("{:#}", spawn(&cfg, &space.root, BOTH).unwrap_err()).contains("registry.json"));
}

#[test]
fn archived_work_refuses_spawns_from_former_folders_even_with_both_overrides() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let cfg = OrchConfig::in_dir(&root);
    let store = RegistryStore::new(&cfg.config_dir);
    testkit::space(&store, "dev", &root.join("space")).unwrap();
    let (id, w) = store.create("dev", "work", &[]).unwrap();
    let old = root.join("Old");
    let link = root.join("shortcut");
    fs::create_dir_all(old.join("sub")).unwrap();
    std::os::unix::fs::symlink(&old, &link).unwrap();
    let registry = cfg.config_dir.join("registry.json");
    let mut data = serde_json::to_value(store.load().unwrap()).unwrap();
    data["workspaces"][id.to_string()]["former_paths"] = serde_json::json!([old, link]);
    fs::write(&registry, data.to_string()).unwrap();
    let reg = store.load().unwrap();
    for path in [&old, &link] {
        assert_eq!(reg.session_index().owner(&path.join("sub")), Some(id));
    }
    assert!(spawn(&cfg, &old, BOTH).is_ok());
    store.archive(id, false).unwrap();
    for cwd in [old, link.join("sub")] {
        let error = spawn(&cfg, &cwd, BOTH).unwrap_err().to_string();
        assert!(
            error.contains(&format!("ccm workspace unarchive {id}"))
                && error.contains(w.path.to_str().unwrap()),
            "{error}"
        );
    }
}
