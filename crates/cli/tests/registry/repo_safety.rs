use super::*;

#[test]
fn landing_reports_hook_stderr_and_delivery_conflicts_without_hiding_success() {
    let s = Sandbox::repos();
    for json in [false, true] {
        let work = s.open("topic");
        let main = s.main("app");
        s.commit(&work, "file", if json { "two" } else { "one" });
        executable(
            &main.join(".git/hooks/post-merge"),
            "echo install-failed >&2; exit 1",
        );
        let settings = s.cwd.join(".claude/settings.json");
        fs::write(&settings, "custom").unwrap();
        let mut cmd = s.cli();
        cmd.args(["repo", "land", "topic", "-m", "ship"]);
        if json {
            cmd.arg("--json");
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let sha = s.head(&s.root.join("alice/app.git"));
        assert_eq!(s.head(&main), sha);
        assert!(!work.exists());
        let warnings = if json {
            assert!(out.stderr.is_empty());
            let result: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(result["sha"], sha);
            result["warnings"].to_string()
        } else {
            assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), sha);
            String::from_utf8(out.stderr).unwrap()
        };
        assert!(warnings.contains("install-failed"), "{warnings}");
        assert!(
            warnings.contains(&format!("landed {sha}, delivery failed")),
            "{warnings}"
        );
        assert!(warnings.contains("ccm space sync dev"));
        assert_eq!(fs::read_to_string(&settings).unwrap(), "custom");
        fs::remove_file(settings).unwrap();
        s.ok(&["space", "sync"]);
    }
}

#[test]
fn ignored_env_blocks_rm_archive_and_land_but_build_outputs_are_disposable() {
    let s = Sandbox::repos();
    let work = s.open("topic");
    let main = s.main("app");
    let remote = s.root.join("alice/app.git");
    let before = s.head(&remote);
    s.commit(
        &work,
        ".gitignore",
        ".env\n.env.*\ntarget/\n.venv/\ntsconfig.tsbuildinfo\n",
    );
    let protected = [".env", "some folder/nested/.env.local", ".env.example"];
    let disposable = ["target/.env", ".venv/.env.dev", "tsconfig.tsbuildinfo"];
    for file in protected.into_iter().chain(disposable) {
        let path = work.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "private").unwrap();
    }
    let land = ["repo", "land", "topic", "-m", "ship"];
    let registry = s.registry();
    for args in [
        &["repo", "rm", "topic"][..],
        &["workspace", "archive"],
        &["workspace", "archive", "--force"],
        &land,
    ] {
        let err = s.error(args);
        for file in protected {
            assert!(err.contains(file), "{err}");
            assert_eq!(fs::read_to_string(work.join(file)).unwrap(), "private");
        }
        assert!(err.contains("scratch/") && err.contains("delete"), "{err}");
        assert!(
            !err.contains("target/.env") && !err.contains(".venv/.env.dev"),
            "{err}"
        );
        assert_eq!(s.head(&remote), before);
        assert_eq!(s.head(&main), before);
        assert_eq!(s.registry(), registry);
    }
    for file in protected {
        fs::remove_file(work.join(file)).unwrap();
    }
    fs::copy(work.join("file"), work.join(".env.example")).unwrap();
    s.ok(&land);
    assert!(!work.exists());
    assert_ne!(s.head(&remote), before);
}

#[test]
fn land_preserves_ignored_main_file_after_push_and_retries_fast_forward() {
    let s = Sandbox::repos();
    let work = s.open("topic");
    let main = s.main("app");
    let origin = s.root.join("alice/app.git");
    let before = s.head(&main);
    s.commit(&work, ".env", "tracked");
    fs::write(main.join(".git/info/exclude"), ".env\n").unwrap();
    fs::write(main.join(".env"), "local").unwrap();
    let land = ["repo", "land", "topic", "-m", "ship"];
    let err = s.error(&land);
    let accepted = s.head(&origin);
    assert_ne!(accepted, before);
    assert!(
        err.contains("origin accepted") && err.contains(&accepted) && err.contains(".env"),
        "{err}"
    );
    assert_eq!(s.head(&main), before);
    assert!(work.exists());
    assert_eq!(fs::read_to_string(main.join(".env")).unwrap(), "local");
    fs::rename(main.join(".env"), s.root.join("saved")).unwrap();
    assert_eq!(s.ok(&land)["sha"], accepted);
    assert_eq!(s.head(&main), accepted);
    assert_eq!(s.head(&origin), accepted);
    assert_eq!(fs::read_to_string(main.join(".env")).unwrap(), "tracked");
    assert!(!work.exists());
}

#[test]
fn git_clones_run_in_the_destination_spaces_repos_folder() {
    let s = Sandbox::repos();
    executable(
        &s.root.join("git"),
        r#"if [ "$1" = clone ]; then pwd -P >> "$HOME/clone-cwds"; fi
exec /usr/bin/git "$@""#,
    );
    let root = s.root.join("other space");
    s.ok(&[
        "space",
        "add",
        "other",
        "--root",
        root.to_str().unwrap(),
        "--harness",
        s.root.join("alice/kit.git").to_str().unwrap(),
    ]);
    s.open("checkout");
    let log = fs::read_to_string(s.root.join("clone-cwds")).unwrap();
    assert_eq!(
        log.lines().map(PathBuf::from).collect::<Vec<_>>(),
        [
            root.join("repos"),
            root.join("repos"),
            s.root.join("dev/repos")
        ]
    );
}

fn reuse_remote(s: &Sandbox, name: &str) -> (PathBuf, PathBuf) {
    let old = s.root.join("alice/app.git");
    let renamed = s.root.join(format!("alice/{name}.git"));
    fs::rename(&old, &renamed).unwrap();
    // Both remotes can accept the same fast-forward, so a stale URL would silently push to the wrong repo.
    s.git(
        &s.root,
        &[
            "clone",
            "--bare",
            renamed.to_str().unwrap(),
            old.to_str().unwrap(),
        ],
    );
    (renamed, old)
}

fn renamed_snapshot(s: &Sandbox) -> PathBuf {
    let snapshot = PathBuf::from(s.run(&["repo", "read", "app"], 0));
    reuse_remote(s, "renamed");
    fs::write(
        s.root.join("list"),
        json!([{"name":"renamed","id":"A"},{"name":"app","id":"B"},{"name":"kit","id":"H"}])
            .to_string(),
    )
    .unwrap();
    s.ok(&["repo", "ls"]);
    snapshot
}

#[test]
fn shared_commit_and_reused_name_get_distinct_stable_snapshots() {
    let s = Sandbox::repos();
    let old = renamed_snapshot(&s);
    let new = PathBuf::from(s.run(&["repo", "read", "app"], 0));
    assert_ne!(new, old);
    assert_eq!(s.head(&old), s.head(&new));
    for (path, name) in [(&new, "app"), (&old, "renamed")] {
        let common = s.git(
            path,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        );
        assert_eq!(PathBuf::from(common), s.main(name).join(".git"));
        let event =
            json!({"cwd":s.cwd,"tool_name":"Edit","tool_input":{"file_path":path.join("file")}});
        s.refuse("claude", event, &format!("ccm repo add {name}"));
    }
    assert_eq!(s.ok(&["repo", "read", "app"])["path"], json!(new));
    assert!(old.join("file").exists());
}

#[test]
fn edit_refusals_and_duplicate_add_name_the_actual_open_worktree() {
    let s = Sandbox::repos();
    let snapshot = renamed_snapshot(&s);
    let main = s.main("renamed");
    s.open("replacement");
    let add = ["repo", "add", "renamed", "--as", "custom"];
    let work = PathBuf::from(s.run(&add, 0));
    let error = s.error(&add);
    assert!(
        error.contains(work.to_str().unwrap()) && error.contains("Edit") && error.contains("--as"),
        "{error}"
    );
    for folder in [&main, &snapshot] {
        let event =
            json!({"cwd":s.cwd,"tool_name":"Edit","tool_input":{"file_path":folder.join("file")}});
        s.refuse("claude", event, work.to_str().unwrap());
    }
    let moved = s.cwd.join("worktrees/manual");
    s.git(
        &main,
        &[
            "worktree",
            "move",
            work.to_str().unwrap(),
            moved.to_str().unwrap(),
        ],
    );
    s.refuse("codex",json!({"cwd":s.cwd,"tool_name":"Bash","tool_input":{"command":format!("touch {}/file",main.display())}}), moved.to_str().unwrap());
}

#[test]
fn several_open_copies_prefer_the_call_folder_or_list_their_actual_branches() {
    let mut s = Sandbox::repos();
    let red = s.open("red");
    let alt = s.open("red-alt");
    s.git(&red, &["branch", "-m", "first-topic"]);
    s.git(&alt, &["branch", "-m", "second-topic"]);
    let nested = alt.join("src");
    fs::create_dir(&nested).unwrap();
    let read = PathBuf::from(s.run(&["repo", "read", "app"], 0));
    let check = |msg: &str, both: bool| {
        assert!(msg.contains(alt.to_str().unwrap()), "{msg}");
        assert_eq!(msg.contains("first-topic"), both, "{msg}");
        if both {
            assert!(
                msg.contains("second-topic") && msg.contains(&format!("{} ", red.display())),
                "{msg}"
            );
        }
    };
    for target in [s.main("app"), read] {
        for cwd in [&nested, &s.cwd] {
            let event = json!({"cwd":cwd,"tool_name":"Edit","tool_input":{"file_path":target.join("file")}});
            check(&s.refusal("codex", event), cwd == &s.cwd);
        }
    }
    let add = ["repo", "add", "app", "--as", "red"];
    check(&s.error(&add), true);
    s.cwd = nested;
    check(&s.error(&add), false);
}

#[test]
fn snapshot_refusal_follows_the_owner_after_its_name_is_reused() {
    let s = Sandbox::repos();
    let snapshot = renamed_snapshot(&s);
    s.ok(&["repo", "add", "app"]);
    for folder in [snapshot, s.main("renamed")] {
        let event =
            json!({"cwd":s.cwd,"tool_name":"Edit","tool_input":{"file_path":folder.join("file")}});
        s.refuse("claude", event, "ccm repo add renamed");
    }
}

#[test]
fn catalog_rename_redirects_origin_before_landing_even_when_the_old_name_is_reused() {
    let s = Sandbox::repos();
    let work = s.open("topic");
    let main = s.main("app");
    let (renamed, reused) = reuse_remote(&s, "renamed");
    let before = s.head(&reused);
    s.list("renamed");
    assert_eq!(s.main("renamed"), main);
    let id = main.file_name().unwrap().to_str().unwrap();
    let registry = s.registry();
    let url = &registry["repos"][id]["url"];
    assert_eq!(*url, json!(renamed));
    assert_eq!(s.git(&main, &["remote", "get-url", "origin"]), *url);
    s.commit(&work, "change", "belongs to the original repo");
    let result = s.ok(&["repo", "land", "topic", "-m", "ship"]);
    assert_eq!(result["sha"], s.head(&renamed));
    assert_eq!(before, s.head(&reused));
}

#[test]
fn rename_updates_an_explicit_old_push_url_and_waits_for_git_before_publishing() {
    let s = Sandbox::repos();
    s.open("topic");
    let main = s.main("app");
    let old = s.git(&main, &["remote", "get-url", "origin"]);
    s.git(&main, &["remote", "set-url", "--push", "origin", &old]);
    let before = s.registry();
    s.list("renamed");
    let lock = main.join(".git/config.lock");
    fs::write(&lock, "held").unwrap();
    s.error(&["repo", "ls"]);
    assert_eq!(s.registry(), before);
    fs::remove_file(lock).unwrap();
    s.ok(&["repo", "ls"]);
    assert_eq!(
        s.git(&main, &["remote", "get-url", "--push", "origin"]),
        s.root.join("alice/renamed.git").to_str().unwrap()
    );
}

fn reused_name_selects_new_repo(name: &str) {
    let s = Sandbox::repos();
    let old = s.ok(&["repo", "add", "app", "--as", "original"]);
    let (renamed, reused) = reuse_remote(&s, name);
    s.list(name);
    let original = s.main(name);
    assert_eq!(s.main("APP"), original);
    fs::write(
        s.root.join("list"),
        json!([{"name":name,"id":"A"},{"name":"app","id":"B"},{"name":"kit","id":"H"}]).to_string(),
    )
    .unwrap();
    let archived = s.ok(&["repo", "archive", "APP"]);
    assert_eq!(archived["github_id"], "B");
    assert_ne!(archived["id"], old["repo"]);
    assert!(s.error(&["repo", "add", "app"]).contains("unarchive"));
    s.ok(&["repo", "unarchive", "app"]);
    let new = s.ok(&["repo", "add", "app"]);
    assert_eq!(new["repo"], archived["id"]);
    let registry = s.registry();
    let old = &registry["repos"][old["repo"].as_str().unwrap()];
    assert_eq!(old["aliases"], json!([]));
    assert!(old["archived_at"].is_null());
    assert_eq!(
        s.git(&original, &["remote", "get-url", "origin"]),
        renamed.to_str().unwrap()
    );
    assert_eq!(
        s.git(&s.main("app"), &["remote", "get-url", "origin"]),
        reused.to_str().unwrap()
    );
}

#[test]
fn reused_name_beats_alias_sorted_before_it() {
    reused_name_selects_new_repo("aaa");
}

#[test]
fn catalog_refresh_updates_mismatched_origin_url_without_rename() {
    let s = Sandbox::repos();
    let kit = PathBuf::from(s.run(&["repo", "add", "kit"], 0));
    s.commit(&kit, "rules.md", "rules");
    s.ok(&["repo", "land", "kit", "-m", "rules"]);
    let kb = PathBuf::from(s.run(&["repo", "add", "kb"], 0));
    fs::write(kb.join("kb.toml"), "[[domain]]\nname='notes'\ntitle='Notes'\n").unwrap();
    s.ok(&["kb", "land", "-m", "schema"]);
    s.open("topic");
    let main = s.main("app");
    let id = main.file_name().unwrap().to_str().unwrap().to_owned();
    let expected = s.root.join("alice/app.git").display().to_string();
    let reg_path = s.root.join("config/registry.json");

    // Case 1: github_id already recorded, registry stores https:// while git origin is an SSH alias.
    let mut reg = s.registry();
    reg["repos"][&id]["url"] = json!("https://github.com/alice/app.git");
    fs::write(&reg_path, reg.to_string()).unwrap();
    s.git(
        &main,
        &[
            "remote",
            "set-url",
            "origin",
            "git@github-alt:alice/app.git",
        ],
    );
    assert!(s
        .error(&["space", "doctor"])
        .contains("origin differs from registry"));

    s.ok(&["repo", "ls"]);
    let after = s.registry();
    assert_eq!(after["repos"][&id]["url"], expected);
    assert_eq!(after["repos"][&id]["aliases"], json!([]));
    assert_eq!(s.git(&main, &["remote", "get-url", "origin"]), expected);
    s.ok(&["space", "doctor"]);

    // Case 2: github_id is null and an explicit push URL matches the old origin URL.
    let mut reg = s.registry();
    reg["repos"][&id]["github_id"] = Value::Null;
    reg["repos"][&id]["url"] = json!("https://github.com/alice/app.git");
    fs::write(&reg_path, reg.to_string()).unwrap();
    s.git(
        &main,
        &[
            "remote",
            "set-url",
            "origin",
            "git@github-alt:alice/app.git",
        ],
    );
    s.git(
        &main,
        &[
            "remote",
            "set-url",
            "--push",
            "origin",
            "git@github-alt:alice/app.git",
        ],
    );

    s.ok(&["repo", "ls"]);
    let after = s.registry();
    assert_eq!(after["repos"][&id]["github_id"], "A");
    assert_eq!(after["repos"][&id]["url"], expected);
    assert_eq!(after["repos"][&id]["aliases"], json!([]));
    assert_eq!(s.git(&main, &["remote", "get-url", "origin"]), expected);
    assert_eq!(
        s.git(&main, &["remote", "get-url", "--push", "origin"]),
        expected
    );
    s.ok(&["space", "doctor"]);

    // Case 3: git config lock failure leaves registry.json untouched until retry succeeds.
    let mut reg = s.registry();
    reg["repos"][&id]["url"] = json!("https://github.com/alice/app.git");
    fs::write(&reg_path, reg.to_string()).unwrap();
    let before = s.registry();
    let lock = main.join(".git/config.lock");
    fs::write(&lock, "held").unwrap();
    s.error(&["repo", "ls"]);
    assert_eq!(s.registry(), before);
    fs::remove_file(lock).unwrap();
    s.ok(&["repo", "ls"]);
    assert_eq!(s.registry()["repos"][&id]["url"], expected);
    assert_eq!(s.git(&main, &["remote", "get-url", "origin"]), expected);
    s.ok(&["space", "doctor"]);
}

#[test]
fn reused_name_retires_alias_sorted_after_it() {
    reused_name_selects_new_repo("zzz");
}

#[test]
fn a_registered_rename_retires_another_repos_alias() {
    let s = Sandbox::repos();
    let original = s.open("original");
    reuse_remote(&s, "aaa");
    fs::write(
        s.root.join("list"),
        json!([{"name":"aaa","id":"A"},{"name":"next","id":"B"}]).to_string(),
    )
    .unwrap();
    let other = s.ok(&["repo", "archive", "next"]);
    fs::write(
        s.root.join("list"),
        json!([{"name":"aaa","id":"A"},{"name":"App","id":"B"}]).to_string(),
    )
    .unwrap();
    let renamed = s.ok(&["repo", "unarchive", "app"]);
    assert_eq!(renamed["id"], other["id"]);
    assert_eq!(renamed["aliases"], json!(["next"]));
    assert_eq!(
        s.ok(&["repo", "ls", "aaa"])["repos"][0]["aliases"],
        json!([])
    );
    assert!(original.is_dir());
}

#[test]
fn commit_then_reset_preserves_the_only_reflog_through_archive_and_restore() {
    let s = Sandbox::repos();
    let work = PathBuf::from(s.run(&["repo", "add", "app"], 0));
    let main = s.main("app");
    let id = s.cwd.file_name().unwrap().to_str().unwrap();
    let base = s.head(&work);
    s.commit(&work, "local", "recover me");
    let local = s.head(&work);
    s.git(&work, &["reset", "--hard", &base]);
    let reflog = format!("refs/heads/{id}@{{1}}");
    assert_eq!(s.git(&main, &["rev-parse", &reflog]), local);
    s.ok(&["workspace", "archive"]);
    assert!(!work.exists());
    assert_eq!(s.git(&main, &["branch", "--list", id]).trim(), id);
    assert_eq!(s.git(&main, &["rev-parse", &reflog]), local);
    s.ok(&["workspace", "unarchive", id]);
    assert_eq!(s.head(&work), base);
    assert_eq!(s.git(&work, &["branch", "--show-current"]), id);
    s.git(&main, &["tag", "kept", &local]);
    s.ok(&["workspace", "archive"]);
    assert!(s.git(&main, &["branch", "--list", id]).is_empty());
}
