use super::*;

#[test]
fn config_comes_from_head_and_precommit_checks_the_index() {
    let s = Sandbox::repos();
    let main = s.main("kit");
    let valid = fs::read(main.join("space.toml")).unwrap();
    fs::write(main.join("space.toml"), "bad").unwrap();
    assert!(s.ok(&["repo", "ls"])["offline"].is_null());
    fs::write(main.join("space.toml"), &valid).unwrap();
    let work = PathBuf::from(s.run(&["repo", "add", "kit"], 0));
    let file = work.join("space.toml");
    fs::write(&file, "unknown = 1").unwrap();
    s.git(&work, &["add", "space.toml"]);
    fs::write(&file, &valid).unwrap();
    let out = s.git_out(&work, &["commit", "-m", "invalid"]);
    assert!(
        !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("space.toml"),
        "{out:?}"
    );
    s.git(&work, &["add", "space.toml"]);
    fs::write(&file, "bad").unwrap();
    s.git(
        &work,
        &["commit", "--allow-empty", "-m", "valid staged config"],
    );
}

#[test]
fn first_checkout_holds_only_the_repo_locks() {
    use claude_code_manager_core::registry::RegistryStore;
    if let Some(dir) = std::env::var_os("CCM_CHECKOUT_TEST_CHILD") {
        RegistryStore::new(dir)
            .create_with_repo("dev", "app")
            .unwrap();
        return;
    }
    let s = Sandbox::repos();
    executable(
        &s.root.join("git"),
        r#"case " $* " in
 *" worktree add "*)
 python3 - <<'PY' || exit 1
import fcntl, os, pathlib
lock = pathlib.Path(os.environ['CLAUDE_CODE_MANAGER_CONFIG_DIR']) / 'registry.json.lock'
with lock.open('a') as f: fcntl.flock(f,fcntl.LOCK_EX|fcntl.LOCK_NB)
pathlib.Path(os.environ['HOME'],'observed').touch()
PY
 ;;
esac
exec /usr/bin/git "$@""#,
    );
    let out = s
        .command(std::env::current_exe().unwrap().to_str().unwrap())
        .env("CCM_CHECKOUT_TEST_CHILD", s.root.join("config"))
        .args([
            "--exact",
            "repos::boundaries::first_checkout_holds_only_the_repo_locks",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success() && s.root.join("observed").is_file(),
        "{out:?}"
    );
    assert_eq!(s.registry()["workspaces"].as_object().unwrap().len(), 2);
}

fn snapshot(dir: &Path) -> std::collections::BTreeMap<PathBuf, (u64, u64, std::time::SystemTime)> {
    use std::os::unix::fs::MetadataExt;
    let mut result = std::collections::BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let meta = path.symlink_metadata().unwrap();
        result.insert(
            path.clone(),
            (meta.ino(), meta.len(), meta.modified().unwrap()),
        );
        if meta.is_dir() {
            result.extend(snapshot(&path));
        }
    }
    result
}

#[test]
fn doctor_checks_registry_outputs_hooks_and_kb_then_runs_the_harness_without_repairs() {
    let mut s = Sandbox::new();
    let kb = s.remote(
        "manual",
        "group",
        &[
            ("kb.toml", "[[domain]]\nname='tools'\ntitle='Tools'"),
            (
                "tools/info.md",
                "---\nsummary: An entry\nverified: 2026-01-01\n---\n# Entry\n",
            ),
        ],
    );
    let cfg = format!("clone='example/{{name}}'\ngithub_account='sample'\nkb='{kb}'\n[kinds.sample]\ntitle='Samples'\ndefault=true\nby_repo=true");
    let kit = s.remote(
        "kit",
        "sample",
        &[
            ("space.toml", &cfg),
            ("rules.md", "rules"),
            ("kinds/sample/template/AGENTS.md", "workspace"),
            (
                "doctor",
                "#!/bin/sh\ntest \"$CCM_SPACE\" = dev && echo harness-ok",
            ),
            ("skills/demo/SKILL.md", "example"),
        ],
    );
    let space = s.add("dev", &kit);
    s.new_work();
    let main = s
        .root
        .join("dev/repos")
        .join(space["harness"].as_str().unwrap());
    let db = s.root.join("dev/repos").join(space["kb"].as_str().unwrap());
    fs::write(main.join("space.toml"), "invalid working file").unwrap();
    let before = snapshot(&s.root);
    assert!(s.run(&["space", "doctor", "dev"], 0).contains("harness-ok"));
    assert_eq!(snapshot(&s.root), before);
    let hook = main.join(".git/hooks/pre-commit");
    fs::remove_file(&hook).unwrap();
    let rule = s.cwd.join(".agents/plugins/dev/rules/AGENTS.md");
    fs::remove_file(&rule).unwrap();
    let settings = s.cwd.join(".claude/settings.json");
    fs::remove_file(&settings).unwrap();
    executable(&s.root.join("codex"), "exit 1");
    fs::write(s.root.join(".codex/hooks.json"), "{}").unwrap();
    let unknown = s.root.join("dev/w/019a0000-0000-7000-8000-000000000000");
    fs::create_dir(&unknown).unwrap();
    executable(&main.join("doctor"), "echo harness-broken >&2; exit 1");
    fs::write(db.join("tools/info.md"), "bad").unwrap();
    s.git(
        &db,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "--no-verify",
            "-am",
            "invalid fixture",
        ],
    );
    let before = snapshot(&s.root);
    let error = s.error(&["space", "doctor"]);
    for msg in [
        "pre-commit",
        "plugins/dev",
        "settings.json",
        "Codex",
        "unregistered workspace",
        "kb check",
        "ccm kb land",
        "harness-broken",
        "ccm space sync",
    ] {
        assert!(error.contains(msg), "missing {msg}: {error}");
    }
    assert_eq!(
        snapshot(&s.root),
        before,
        "doctor must leave the sandbox untouched"
    );
    fs::remove_file(s.root.join("codex")).unwrap();
    fs::remove_dir(unknown).unwrap();
    fs::remove_dir_all(s.cwd.join(".agents/plugins/dev")).unwrap();
    s.ok(&["space", "sync"]);
    assert!(hook.is_file() && settings.is_file() && rule.is_file());
}

#[test]
fn doctor_checks_the_committed_config_and_missing_workspaces_even_with_broken_rules() {
    let mut s = Sandbox::repos();
    let main = s.main("kit");
    fs::write(main.join("space.toml"), "invalid").unwrap();
    s.git(
        &main,
        &["commit", "--no-verify", "-am", "invalid config fixture"],
    );
    let removed = s.cwd.clone();
    s.cwd = s.root.clone();
    fs::remove_dir_all(&removed).unwrap();
    let error = s.error(&["space", "doctor", "dev"]);
    for part in [
        "space.toml",
        "missing workspace",
        "rules.md",
        "ccm repo add kit",
    ] {
        assert!(error.contains(part), "{error}");
    }
    assert!(!removed.exists());
}

#[test]
fn doctor_recovery_clears_missing_registration_and_preserves_local_work() {
    let mut s = Sandbox::new();
    executable(
        &s.root.join("gh"),
        r#"case "$1" in
auth) echo token ;;
repo) echo '[{"name":"app","id":"A"},{"name":"kit","id":"K"}]' ;;
esac"#,
    );
    let cfg = format!(
        "clone='{}/owner/{{name}}.git'\ngithub_account='sample'\n[kinds.sample]\ntitle='Samples'\ndefault=true\nby_repo=true",
        s.root.display()
    );
    let kit = s.remote(
        "kit",
        "owner",
        &[
            ("space.toml", &cfg),
            ("rules.md", "rules"),
            ("kinds/sample/template/AGENTS.md", "workspace"),
        ],
    );
    s.remote("app", "owner", &[("file", "base")]);
    s.add("dev", &kit);
    s.new_work();
    for op in ["read", "add"] {
        let open = s.ok(&["repo", op, "app"]);
        let path = PathBuf::from(open["path"].as_str().unwrap());
        let main = s.main("app");
        let id = open["repo"].as_str().unwrap();
        let file = s.root.join("config/registry.json");
        let backup = fs::read(&file).unwrap();
        let mut registry = s.registry();
        registry["repos"].as_object_mut().unwrap().remove(id);
        if op == "add" {
            fs::write(&file, registry.to_string()).unwrap();
            let message = s.error(&["space", "doctor"]);
            assert!(message.contains("missing repo registration") && message.contains("backup"));
            fs::write(&file, backup).unwrap();
            s.ok(&["space", "doctor"]);
        }
        for w in registry["workspaces"].as_object_mut().unwrap().values_mut() {
            w["repos"] = json!([]);
        }
        fs::write(file, registry.to_string()).unwrap();
        if op == "add" {
            fs::write(path.join("file"), "local work").unwrap();
        }
        let error = s.error(&["space", "doctor"]);
        for hint in [
            "missing repo registration",
            "ccm repo ls",
            &format!("ccm repo {op}"),
            path.to_str().unwrap(),
        ] {
            assert!(error.contains(hint), "{error}");
        }
        assert!(!error.contains("git worktree repair"), "{error}");
        s.ok(&["repo", "ls"]);
        if op == "read" {
            assert!(error.contains("worktree remove"));
            fs::write(path.join("file"), "local work").unwrap();
            let dirty = s.error(&["space", "doctor"]);
            assert!(dirty.contains("worktree move") && !dirty.contains("worktree remove"));
            fs::write(path.join("file"), "base").unwrap();
            s.git(&main, &["worktree", "remove", path.to_str().unwrap()]);
            s.ok(&["space", "doctor"]);
        } else {
            assert!(error.contains("worktree move") && !error.contains("worktree remove"));
            let saved = s.cwd.join("scratch/saved");
            fs::create_dir_all(saved.parent().unwrap()).unwrap();
            s.git(
                &main,
                &[
                    "worktree",
                    "move",
                    path.to_str().unwrap(),
                    saved.to_str().unwrap(),
                ],
            );
            assert_eq!(
                fs::read_to_string(saved.join("file")).unwrap(),
                "local work"
            );
        }
        let restored = s.ok(&["repo", op, "app"]);
        assert_ne!(restored["repo"], open["repo"]);
        s.ok(&["space", "doctor"]);
        if op == "read" {
            s.git(
                &s.main("app"),
                &["worktree", "remove", restored["path"].as_str().unwrap()],
            );
        }
    }
}

#[test]
fn harness_hook_validates_the_staged_layout_and_doctor_checks_each_template() {
    let s = Sandbox::repos();
    let work = PathBuf::from(s.run(&["repo", "add", "kit"], 0));
    s.git(&work, &["rm", "--cached", "-r", "kinds"]);
    let out = s.git_out(&work, &["commit", "-m", "missing staged template"]);
    assert!(
        !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("template"),
        "{out:?}"
    );
    s.git(&work, &["add", "kinds"]);
    fs::create_dir(work.join("template")).unwrap();
    fs::write(work.join("template/file"), "bad").unwrap();
    s.git(&work, &["add", "template"]);
    let out = s.git_out(&work, &["commit", "-m", "root template"]);
    assert!(
        !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("root template"),
        "{out:?}"
    );
    let main = s.main("kit");
    fs::remove_dir_all(main.join("kinds/sample/template")).unwrap();
    assert!(s
        .error(&["space", "doctor"])
        .contains("kinds/sample/template"));
    assert!(s
        .error(&["space", "sync"])
        .contains("kinds/sample/template"));
}
