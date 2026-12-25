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
