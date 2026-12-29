use super::*;

const CONFIG:&str = "clone='owner/{name}'\ngithub_account='tester'\n[kinds.zed]\ntitle='Zeds'\nby_repo=true\n[kinds.alpha]\ntitle='Alphas'\ndefault=true\narchive_needs='Answer'";
fn typed() -> Sandbox {
    let mut s = Sandbox::new();
    let kit = s.bare(
        "kit",
        &[
            ("space.toml", CONFIG),
            ("rules.md", "shared guidance"),
            (
                "kinds/alpha/template/AGENTS.md",
                "# {{NAME}}\n## Answer\n<!-- answer -->\n",
            ),
            ("kinds/alpha/template/a", "alpha"),
            (
                "kinds/zed/template/AGENTS.md",
                "# Z\n## Plan\nPlan {{NAME}}\n",
            ),
            ("kinds/zed/template/z", "zed"),
            ("kinds/zed/rules.md", "zed guidance"),
            ("kinds/alpha/rules.md", "alpha guidance"),
        ],
    );
    s.add("dev", &kit);
    s.cwd = s.root.join("dev");
    s
}

#[test]
fn harness_order_and_settings_survive_registration_and_create() {
    let s = typed();
    let kinds = &s.registry()["spaces"]["dev"]["kinds"];
    assert_eq!(kinds[0]["key"], "zed", "{kinds}");
    assert_eq!(kinds[0]["by_repo"], true);
    assert_eq!(kinds[1]["default"], true);
    assert_eq!(kinds[1]["archive_needs"], "Answer");
    for (choice, kind, file) in [
        (None, "alpha", "a"),
        (Some("alpha"), "alpha", "a"),
        (Some("zed"), "zed", "z"),
    ] {
        let mut args = vec!["workspace", "create"];
        if let Some(key) = choice {
            args.extend(["--kind", key]);
        }
        let row = s.ok(&args);
        assert_eq!(row["kind"], kind);
        let path = PathBuf::from(row["path"].as_str().unwrap());
        assert_eq!(fs::read_to_string(path.join(file)).unwrap(), kind);
        assert_eq!(
            s.ok(&["workspace", "get", row["id"].as_str().unwrap()]),
            idle(&row)
        );
    }
    let error = s.error(&["workspace", "create", "--kind", "unknown"]);
    assert!(error.contains("zed, alpha"), "{error}");
}

#[test]
fn every_kind_must_have_a_template_and_the_root_must_not() {
    for extra in ["template/file", "other"] {
        let s = Sandbox::new();
        let kit = s.bare(
            "kit",
            &[
                ("space.toml", CONFIG),
                ("kinds/zed/template/file", ""),
                (extra, ""),
            ],
        );
        let error = s.error(&["space", "add", "dev", "--root", "dev", "--harness", &kit]);
        assert!(error.contains("template"), "{error}");
        assert!(s.ok(&["space", "ls"]).as_array().unwrap().is_empty());
    }
}

#[test]
fn a_workspace_made_in_a_repo_stays_linked_to_it_and_requires_the_repo_type() {
    let mut s = typed();
    let create = |args: &[&str]| s.ok(&[&["workspace", "create", "--repo", "kit"], args].concat());
    let kit = s.registry()["spaces"]["dev"]["harness"].clone();
    let row = create(&["--name", "Topic", "--alias", "work"]);
    assert_eq!(
        (&row["kind"], &row["name"], &row["aliases"], &row["linked_repo"]),
        (&json!("zed"), &json!("Topic"), &json!(["work"]), &kit)
    );
    assert_eq!(row["repos"][0]["repo"], kit);
    let path = PathBuf::from(row["path"].as_str().unwrap());
    assert!(path.join("worktrees/kit/space.toml").is_file());

    let explicit = create(&["--kind", "zed"]);
    assert_eq!((&explicit["kind"], &explicit["linked_repo"]), (&json!("zed"), &kit));
    assert_eq!(s.ok(&["workspace", "create"])["linked_repo"], Value::Null);

    // Non-repo types and duplicate labels are refused before any workspace or checkout is made.
    let made = || fs::read_dir(s.root.join("dev/w")).unwrap().count();
    let before = made();
    let wrong_kind = s.error(&["workspace", "create", "--repo", "kit", "--kind", "alpha"]);
    assert!(
        wrong_kind.contains("\"alpha\"") && wrong_kind.contains("zed"),
        "{wrong_kind}"
    );
    let taken = s.error(&["workspace", "create", "--repo", "kit", "--name", "WORK"]);
    assert!(taken.contains("already in use"), "{taken}");
    assert_eq!(made(), before);

    // Neither closing its worktree nor opening it again moves the link.
    s.cwd = path;
    let linked = || s.ok(&["workspace", "get"])["linked_repo"].clone();
    s.ok(&["repo", "rm", "kit"]);
    assert_eq!(linked(), kit);
    s.ok(&["workspace", "unlink"]);
    s.ok(&["repo", "add", "kit"]);
    assert_eq!(linked(), Value::Null);
}

#[test]
fn link_and_unlink_take_a_reference_or_the_workspace_they_run_in() {
    let mut s = typed();
    let kit = s.registry()["spaces"]["dev"]["harness"].clone();
    let row = s.ok(&["workspace", "create", "--kind", "zed", "--name", "Topic"]);
    let id = row["id"].as_str().unwrap();
    let get = |s: &Sandbox| s.run(&["workspace", "get", id], 0);
    assert!(get(&s).contains("\nLinked  -\nRepos   -\n"), "{}", get(&s));

    let linked = s.ok(&["workspace", "link", "kit", "topic"]);
    assert_eq!((&linked["id"], &linked["linked_repo"]), (&row["id"], &kit));
    assert!(get(&s).contains("\nLinked  kit\nRepos   -\n"), "{}", get(&s));
    let shown = s.ok(&["workspace", "get", id]);
    assert_eq!((&shown["linked_repo"], &shown["linked_repo_name"]), (&kit, &json!("kit")));
    for find in [&["--repo", "kit"][..], &["ki"]] {
        let found = s.ok(&[&["workspace", "ls"], find].concat());
        assert_eq!(found, json!([shown]), "{find:?}");
    }

    s.cwd = PathBuf::from(row["path"].as_str().unwrap()).join(".claude");
    assert_eq!(s.ok(&["workspace", "unlink"])["linked_repo"], Value::Null);
    assert!(s.run(&["workspace", "link", "kit"], 0).starts_with(id));
    assert_eq!(s.registry()["workspaces"][id]["linked_repo"], kit);
    s.ok(&["workspace", "set-kind", "alpha"]);
    assert!(s.registry()["workspaces"][id].get("linked_repo").is_none());
    let error = s.error(&["workspace", "link", "kit"]);
    assert!(error.contains("ccm workspace set-kind zed"), "{error}");
}

fn harness(s: &Sandbox) -> PathBuf {
    s.root
        .join("dev/repos")
        .join(s.registry()["spaces"]["dev"]["harness"].as_str().unwrap())
}

#[test]
fn delivery_and_filtering_follow_synced_kinds_and_tolerate_retired_ones() {
    let mut s = typed();
    let a = s.ok(&["workspace", "create"]);
    let z = s.ok(&["workspace", "create", "--kind", "zed"]);
    assert_eq!(
        s.ok(&["workspace", "ls", "--kind", "zed"]),
        json!([idle(&z)])
    );
    assert!(s
        .error(&["workspace", "ls", "--kind", "none"])
        .contains("zed, alpha"));
    s.cwd = PathBuf::from(a["path"].as_str().unwrap());
    let claude = s.cwd.join(".claude/rules/alpha.md");
    assert!(!claude.exists());
    assert_eq!(s.context(&s.cwd), "alpha guidance");
    fs::remove_file(s.root.join(".codex/config.toml")).unwrap();
    let text = s.context(&s.cwd);
    assert!(text.find("shared guidance").unwrap() < text.find("alpha guidance").unwrap());
    assert!(!text.contains("zed guidance"));
    fs::write(
        s.root.join(".codex/config.toml"),
        r#"project_root_markers = [".git", ".ccm-space"]"#,
    )
    .unwrap();
    let kit = harness(&s);
    let config =
        "clone='owner/{name}'\ngithub_account='tester'\n[kinds.zed]\ntitle='Changed'\ndefault=true";
    fs::write(kit.join("space.toml"), config).unwrap();
    let out = s
        .command("git")
        .current_dir(&kit)
        .args([
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.org",
            "commit",
            "--no-verify",
            "-am",
            "retire",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    fs::write(kit.join("space.toml"), CONFIG).unwrap();
    assert!(s
        .error(&["space", "doctor"])
        .contains("stale workspace kinds"));
    s.ok(&["space", "sync"]);
    assert_eq!(
        s.registry()["spaces"]["dev"]["kinds"][0]["title"],
        "Changed"
    );
    assert_eq!(
        s.ok(&["workspace", "ls", "--kind", "alpha"]),
        json!([idle(&a)])
    );
    assert!(!claude.exists());
    assert!(!s.context(&s.cwd).contains("alpha guidance"));
    s.ok(&["space", "doctor"]);
    s.ok(&["workspace", "archive"]);
    s.ok(&["workspace", "unarchive", a["id"].as_str().unwrap()]);
    assert_eq!(s.ok(&["workspace", "set-kind", "zed"])["kind"], "zed");
}

#[test]
fn switch_in_place_merges_only_missing_sections_and_reads_kind_rules_at_startup() {
    let mut s = typed();
    let row = s.ok(&["workspace", "create", "--name", "topic", "--alias", "work"]);
    s.cwd = PathBuf::from(row["path"].as_str().unwrap());
    let agents = s.cwd.join("AGENTS.md");
    let original = "My notes\n## Answer\nWritten\n```\n## Plan\n```";
    fs::write(&agents, original).unwrap();
    fs::write(s.cwd.join("z"), "mine").unwrap();
    let switch = ["workspace", "set-kind", "zed", "work"];
    let rules = harness(&s).join("kinds/zed/rules.md");
    fs::remove_file(s.cwd.join(".claude/ccm-guard.sh")).unwrap();
    let guidance = s.guidance();
    assert_eq!(s.run(&switch, 0), rules.to_str().unwrap());
    assert_eq!(
        s.guidance(),
        guidance,
        "set-kind must leave generated guidance alone"
    );
    assert_eq!(fs::read_to_string(s.cwd.join("z")).unwrap(), "mine");
    let expected = format!("{original}\n\n## Plan\nPlan topic\n");
    assert_eq!(fs::read_to_string(&agents).unwrap(), expected);
    let current = s.ok(&["workspace", "get"]);
    for key in ["id", "repos", "path", "name", "aliases", "created_at"] {
        assert_eq!(row[key], current[key]);
    }
    let claude = s.cwd.join(".claude/rules/zed.md");
    assert!(!s.cwd.join(".claude/rules/alpha.md").exists());
    assert!(!claude.exists());
    fs::remove_file(s.cwd.join("z")).unwrap();
    assert_eq!(s.ok(&switch)["rules"], json!(rules));
    assert_eq!(fs::read_to_string(s.cwd.join("z")).unwrap(), "zed");
    assert_eq!(s.context(&s.cwd), "zed guidance");
    for _ in 0..2 {
        s.ok(&["workspace", "set-kind", "alpha"]);
    }
    assert!(!claude.exists());
    assert_eq!(fs::read_to_string(&agents).unwrap(), expected);
    assert!(s
        .error(&["workspace", "set-kind", "nope"])
        .contains("zed, alpha"));
    s.ok(&["workspace", "archive"]);
    assert!(s.error(&switch).contains("archived"));
}

#[test]
fn switch_refuses_redirected_files_and_leaves_private_rules_untouched() {
    let mut s = typed();
    s.cwd = s.run(&["workspace", "create"], 0).into();
    let initial = s.registry();
    let agents = s.cwd.join("AGENTS.md");
    let original = fs::read(&agents).unwrap();
    let switch = ["workspace", "set-kind", "zed"];
    let dest = s.cwd.join("z");
    std::os::unix::fs::symlink(&agents, &dest).unwrap();
    assert!(s.error(&switch).contains("symlink"));
    assert_eq!(fs::read(&agents).unwrap(), original);
    assert_eq!(s.registry(), initial);
    fs::remove_file(dest).unwrap();
    let rule = s.cwd.join(".claude/rules/zed.md");
    fs::create_dir_all(rule.parent().unwrap()).unwrap();
    fs::write(&rule, "own").unwrap();
    s.ok(&switch);
    assert_eq!(s.ok(&["workspace", "get"])["kind"], "zed");
    assert_eq!(fs::read_to_string(&rule).unwrap(), "own");
    assert_eq!(s.context(&s.cwd), "zed guidance");
    assert_eq!(
        fs::read_to_string(agents)
            .unwrap()
            .matches("## Plan")
            .count(),
        1
    );
}

#[test]
fn simultaneous_type_changes_leave_one_consistent_delivery() {
    let mut s = typed();
    s.cwd = s.run(&["workspace", "create"], 0).into();
    let jobs = ["alpha", "zed"].map(|kind| {
        s.cli()
            .args(["workspace", "set-kind", kind])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap()
    });
    for mut j in jobs {
        assert!(j.wait().unwrap().success());
    }
    let row = s.ok(&["workspace", "get"]);
    let kind = row["kind"].as_str().unwrap();
    assert!(s.context(&s.cwd).contains(&format!("{kind} guidance")));
    assert!(!s.cwd.join(".claude/rules").exists());
    s.ok(&["space", "doctor"]);
}

#[test]
fn required_section_follows_copy_safety_and_precedes_todos() {
    let mut s = typed();
    s.cwd = s.run(&["workspace", "create"], 0).into();
    let agents = s.cwd.join("AGENTS.md");
    s.ok(&["todo", "bug", "open", "--workspace"]);
    fs::remove_file(&agents).unwrap();
    assert!(s.error(&["workspace", "archive"]).contains("AGENTS.md"));
    for text in [
        "# Other",
        "## Answer\n \n## Next\ntext",
        "## Answer\n<!-- first\nsecond -->\n <!-- next -->",
        "```\n## Answer\nyes\n```",
    ] {
        fs::write(&agents, text).unwrap();
        let msg = s.error(&["workspace", "archive"]);
        assert!(
            msg.contains("## Answer") && msg.contains(agents.to_str().unwrap()),
            "{msg}"
        );
    }
    fs::write(&agents, "## Answer\n<!-- first --> text").unwrap();
    assert!(s.error(&["workspace", "archive"]).contains("open todos"));
    fs::write(&agents, "## Answer\n").unwrap();
    let work = PathBuf::from(s.run(&["repo", "add", "kit"], 0));
    fs::write(work.join("dirty"), "local").unwrap();
    for args in [
        &["workspace", "archive"][..],
        &["workspace", "archive", "--force"],
    ] {
        assert!(s.error(args).contains("uncommitted"));
    }
    fs::remove_file(work.join("dirty")).unwrap();
    s.ok(&["workspace", "archive", "--force"]);
}

#[test]
fn switching_to_a_type_without_rules_and_back_allows_a_filled_archive() {
    let mut s = typed();
    s.cwd = s.run(&["workspace", "create"], 0).into();
    fs::remove_file(harness(&s).join("kinds/zed/rules.md")).unwrap();
    assert_eq!(s.run(&["workspace", "set-kind", "zed"], 0), "");
    assert!(!s.cwd.join(".claude/rules/alpha.md").exists());
    s.ok(&["workspace", "set-kind", "alpha"]);
    fs::write(s.cwd.join("AGENTS.md"), "## Answer\nDone.").unwrap();
    s.ok(&["workspace", "archive"]);
}

#[test]
fn startup_context_respects_native_discovery_and_client_limits() {
    use std::io::Write;
    use std::process::Stdio;
    let s = typed();
    let w = PathBuf::from(s.run(&["workspace", "create"], 0));
    let hook = |client: &str, event: Value| {
        let mut child = s
            .cli()
            .args(["hook", "session-start", client])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(event.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{out:?}");
        if out.stdout.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&out.stdout).unwrap()
        }
    };
    for client in ["codex", "claude"] {
        assert!(hook(client, json!({"cwd":w, "source":"resume"})).is_null());
    }
    for source in ["startup", "clear", "compact"] {
        let result = hook("claude", json!({"cwd":w, "source":source}));
        assert_eq!(
            result["hookSpecificOutput"],
            json!({"hookEventName":"SessionStart","additionalContext":"alpha guidance"})
        );
    }
    let agy = hook("agy", json!({"workspacePaths":[w]}));
    let body = agy["injectSteps"][0]["systemMessage"]["systemMessage"]
        .as_str()
        .unwrap();
    assert!(body.contains("shared guidance") && body.contains("alpha guidance"));
    assert_eq!(s.context(&w), "alpha guidance");
    let checkout = w.join("worktrees/example");
    fs::create_dir_all(checkout.join(".git")).unwrap();
    fs::write(checkout.join("CLAUDE.md"), "private-repo-text").unwrap();
    assert!(s.context(&checkout).contains("shared guidance"));
    let child = hook(
        "claude",
        json!({"cwd":checkout, "hook_event_name":"SubagentStart"}),
    );
    let output = &child["hookSpecificOutput"];
    assert_eq!(output["hookEventName"], "SubagentStart");
    let body = output["additionalContext"].as_str().unwrap();
    for file in [
        w.join("AGENTS.md"),
        s.cwd.join("AGENTS.md"),
        PathBuf::from("worktrees/example/CLAUDE.md"),
    ] {
        assert!(body.contains(file.to_str().unwrap()), "{body}");
    }
    assert!(!body.contains("private-repo-text"));
    fs::remove_file(s.cwd.join(".ccm-space")).unwrap();
    assert!(s.context(&w).contains("shared guidance"));
    let rules = harness(&s).join("kinds/alpha/rules.md");
    fs::write(&rules, "é".repeat(6000)).unwrap();
    for n in 0..32 {
        let repo = w
            .join("worktrees")
            .join(format!("repo{n}-{}", "x".repeat(100)));
        fs::create_dir(&repo).unwrap();
        fs::write(repo.join("AGENTS.md"), "").unwrap();
    }
    let result = hook("claude", json!({"cwd":w, "source":"clear"}));
    let text = result["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(text.chars().count() <= 9000);
    assert_eq!(text.matches('é').count(), 6000);
    assert!(text.ends_with(
        "Read the instruction file in each `worktrees/<dir>` before changing that repo."
    ));
    fs::write(&rules, "é".repeat(6001)).unwrap();
    assert!(s.error(&["space", "doctor"]).contains("6000"));
}
