use super::*;

#[test]
fn landing_the_harness_refreshes_active_workspaces_and_only_main_supplies_rules() {
    let mut s = Sandbox::repos();
    let archived = s.cwd.clone();
    s.ok(&["workspace", "archive"]);
    s.new_work();
    let active = s.cwd.clone();
    s.new_work();
    let kit = PathBuf::from(s.run(&["repo", "add", "kit"], 0));
    let text =
        |folder: &Path| fs::read_to_string(folder.join(".agents/skills/helper/SKILL.md")).unwrap();
    fs::create_dir_all(kit.join("skills/helper")).unwrap();
    s.commit(&kit, "skills/helper/SKILL.md", "new guidance");
    s.ok(&["space", "sync", "dev"]);
    assert!(!s.cwd.join(".agents/skills").exists());
    s.ok(&["repo", "land", "kit", "-m", "guidance"]);
    for w in [&active, &s.cwd] {
        assert!(text(w).contains("new guidance"));
    }
    assert!(!archived.join(".agents/skills").exists());
    s.ok(&["workspace", "unarchive", archived.to_str().unwrap()]);
    assert!(text(&archived).contains("new guidance"));
}

#[test]
fn repo_add_reports_only_the_opened_checkout_on_stderr_and_preserves_stdout() {
    let s = Sandbox::repos();
    let plain = s.cli().args(["repo", "add", "kit"]).output().unwrap();
    assert!(plain.status.success(), "{plain:?}");
    assert_eq!(
        String::from_utf8(plain.stdout).unwrap(),
        format!("{}/worktrees/kit\n", s.cwd.display())
    );
    assert_eq!(
        plain.stderr,
        b"Opened `worktrees/kit` without repo instructions.\n"
    );

    let source = s.source("alice", "app");
    fs::create_dir(source.join(".claude")).unwrap();
    s.commit(&source, ".claude/CLAUDE.md", "native fallback");
    s.git(
        &source,
        &[
            "push",
            s.root.join("alice/app.git").to_str().unwrap(),
            "main",
        ],
    );
    let out = s
        .cli()
        .args(["repo", "add", "app", "--as", "topic", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        out.stderr,
        b"Read `worktrees/topic/.claude/CLAUDE.md` before changing this repo.\n"
    );
    let opened: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(opened["path"], json!(s.cwd.join("worktrees/topic")));
    assert_eq!(opened["warnings"], json!([]));
    assert_eq!(opened.as_object().unwrap().len(), 5);
    assert!(s
        .context(&s.cwd)
        .contains(String::from_utf8(out.stderr).unwrap().trim()));
    assert!(!s.cwd.join(".agents/rules").exists());
}

#[test]
fn unarchive_migrates_legacy_claude_md_and_warns_when_not_safe() {
    let mut s = Sandbox::repos();
    // Case 1: legacy regular CLAUDE.md with no AGENTS.md -> renamed cleanly.
    let legacy = s.cwd.clone();
    let legacy_id = legacy.file_name().unwrap().to_str().unwrap().to_owned();
    let _ = fs::remove_file(legacy.join("AGENTS.md"));
    fs::write(legacy.join("CLAUDE.md"), "# Legacy notes\n").unwrap();
    s.ok(&["workspace", "archive"]);
    let restored = s.ok(&["workspace", "unarchive", &legacy_id]);
    assert!(restored["warnings"].is_null(), "{restored}");
    assert!(!legacy.join("CLAUDE.md").exists());
    assert_eq!(
        fs::read_to_string(legacy.join("AGENTS.md")).unwrap(),
        "# Legacy notes\n"
    );

    // Case 2: both CLAUDE.md and AGENTS.md exist -> keep both and warn.
    s.new_work();
    let both = s.cwd.clone();
    let both_id = both.file_name().unwrap().to_str().unwrap().to_owned();
    fs::write(both.join("AGENTS.md"), "# Current\n").unwrap();
    fs::write(both.join("CLAUDE.md"), "# Old\n").unwrap();
    s.ok(&["workspace", "archive"]);
    let restored = s.ok(&["workspace", "unarchive", &both_id]);
    let warnings = restored["warnings"].to_string();
    assert!(
        warnings.contains("CLAUDE.md") && warnings.contains("AGENTS.md"),
        "{restored}"
    );
    assert_eq!(
        fs::read_to_string(both.join("AGENTS.md")).unwrap(),
        "# Current\n"
    );
    assert_eq!(
        fs::read_to_string(both.join("CLAUDE.md")).unwrap(),
        "# Old\n"
    );

    // Case 3: symlinked CLAUDE.md without AGENTS.md -> keep untouched and warn.
    s.new_work();
    let linked = s.cwd.clone();
    let linked_id = linked.file_name().unwrap().to_str().unwrap().to_owned();
    let _ = fs::remove_file(linked.join("AGENTS.md"));
    fs::write(linked.join("notes.md"), "# Target\n").unwrap();
    std::os::unix::fs::symlink("notes.md", linked.join("CLAUDE.md")).unwrap();
    s.ok(&["workspace", "archive"]);
    let restored = s.ok(&["workspace", "unarchive", &linked_id]);
    let warnings = restored["warnings"].to_string();
    assert!(
        warnings.contains("CLAUDE.md") && warnings.contains("AGENTS.md"),
        "{restored}"
    );
    assert!(linked.join("CLAUDE.md").is_symlink());
    assert!(!linked.join("AGENTS.md").exists());
}

#[test]
fn a_checkouts_own_skills_are_pointed_to_and_never_copied() {
    let s = Sandbox::repos();
    let source = s.source("alice", "app");
    fs::create_dir_all(source.join(".agents/skills/run")).unwrap();
    s.commit(&source, ".agents/skills/run/SKILL.md", "private-skill-text");
    let remote = s.root.join("alice/app.git");
    s.git(&source, &["push", remote.to_str().unwrap(), "main"]);
    let add = |dir: &str| {
        let out = s
            .cli()
            .args(["repo", "add", "app", "--as", dir])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stderr).unwrap()
    };
    let skills = "Its skills are in `worktrees/one/.agents/skills/`.";
    assert_eq!(
        add("one"),
        format!("Opened `worktrees/one` without repo instructions. {skills}\n")
    );
    let one = s.cwd.join("worktrees/one");
    assert!(s.context(&s.cwd).contains(&format!(
        "`worktrees/one` has no repo instructions. {skills}"
    )));
    fs::write(one.join("AGENTS.md"), "rules").unwrap();
    s.ok(&["repo", "add", "kit"]);
    s.ok(&["space", "sync"]);
    let context = s.context(&s.cwd);
    assert!(context.contains(&format!(
        "Read `worktrees/one/AGENTS.md` before changing this repo. {skills}"
    )));
    assert!(!context.contains("worktrees/kit") && !context.contains("private-skill-text"));
    assert!(!s.cwd.join(".agents").exists() && !s.cwd.join(".claude").exists());
}
