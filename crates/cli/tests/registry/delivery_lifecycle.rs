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
    let text = |folder: &Path| {
        fs::read_to_string(folder.join(".agents/plugins/dev/rules/AGENTS.md")).unwrap()
    };
    s.commit(&kit, "rules.md", "new guidance");
    s.ok(&["space", "sync", "dev"]);
    assert!(!text(&s.cwd).contains("new guidance"));
    s.ok(&["repo", "land", "kit", "-m", "guidance"]);
    for w in [&active, &s.cwd] {
        assert!(text(w).contains("new guidance"));
    }
    assert!(!text(&archived).contains("new guidance"));
    s.ok(&["workspace", "unarchive", archived.to_str().unwrap()]);
    assert!(text(&archived).contains("new guidance"));
}

#[test]
fn read_stays_unlinked_and_real_add_restore_and_remove_rebuild_the_rule_copy() {
    let s = Sandbox::repos();
    let source = s.root.join("app");
    s.commit(&source, "CLAUDE.md", "native fallback");
    s.git(
        &source,
        &[
            "push",
            s.root.join("alice/app.git").to_str().unwrap(),
            "main",
        ],
    );
    s.ok(&["repo", "read", "app"]);
    let rule = s.cwd.join(".agents/rules/app.md");
    assert!(!rule.exists());
    let work = PathBuf::from(s.run(&["repo", "add", "app"], 0));
    assert!(!rule.is_symlink());
    let copy = fs::read_to_string(&rule).unwrap();
    assert!(copy.contains("trigger: always_on") && copy.contains("worktrees/app/CLAUDE.md"));
    s.git(&work, &["branch", "-m", "topic"]);
    let archived = s.ok(&["workspace", "archive"]);
    s.ok(&["workspace", "unarchive", archived["id"].as_str().unwrap()]);
    assert!(fs::read_to_string(&rule)
        .unwrap()
        .contains("native fallback"));
    s.ok(&["repo", "rm", "app"]);
    assert!(!rule.exists());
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
    assert_eq!(fs::read_to_string(both.join("AGENTS.md")).unwrap(), "# Current\n");
    assert_eq!(fs::read_to_string(both.join("CLAUDE.md")).unwrap(), "# Old\n");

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
