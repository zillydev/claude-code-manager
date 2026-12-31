use super::*;
use claude_code_manager_core::store::paths::encode_project_dir;

impl Sandbox {
    pub(super) fn transcript(&self, root: &str, cwd: &Path, n: u32) -> String {
        let id = format!("{n:08x}-0000-4000-8000-000000000000");
        let dir = self
            .root
            .join(root)
            .join("projects")
            .join(encode_project_dir(cwd.to_str().unwrap()));
        fs::create_dir_all(&dir).unwrap();
        let turn = json!({"type":"user","uuid":id,"sessionId":id,"cwd":cwd,"timestamp":format!("2026-03-{n:02}T10:00:00.000Z"),"message":{"role":"user","content":format!("request {n}")}});
        fs::write(dir.join(format!("{id}.jsonl")), format!("{turn}\n")).unwrap();
        id
    }
    fn sessions(&self, root: &str, args: &[&str]) -> Output {
        self.cli()
            .arg("--root")
            .arg(self.root.join(root))
            .arg("--cache-dir")
            .arg(self.root.join("cache"))
            .arg("sessions")
            .args(args)
            .output()
            .unwrap()
    }
    pub(super) fn selected(&self, filters: &[&str]) -> Vec<String> {
        let out = self.sessions("logs", &[&["list", "--ids"][..], filters].concat());
        assert!(out.status.success(), "{filters:?} {out:?}");
        String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

#[test]
fn live_registry_relabels_cached_sessions_and_finds_old_folders() {
    let s = Sandbox::repos();
    let id = s.cwd.file_name().unwrap().to_str().unwrap();
    let direct = s.transcript("logs", &s.cwd, 1);
    let old = s.root.join("gone");
    let former = s.transcript("logs", &old.join("nested"), 2);
    let branch = s.transcript("logs", &s.root.join("APP/worktrees/topic"), 3);
    let legacy = s.transcript("logs", &s.root.join("old/worktrees/app"), 4);
    s.transcript("logs", &s.root.join("application"), 5);
    s.transcript("other", &s.cwd, 6);
    s.ok(&["repo", "read", "app"]);
    assert_eq!(
        s.selected(&["--repo", "app"]),
        [legacy.clone(), branch.clone()]
    );
    assert_eq!(
        s.selected(&["--workspace", id]),
        std::slice::from_ref(&direct)
    );
    let mut reg = s.registry();
    reg["workspaces"][id]["former_paths"] = json!([old]);
    fs::write(s.root.join("config/registry.json"), reg.to_string()).unwrap();
    s.ok(&["workspace", "rename", id, "Work item"]);
    s.ok(&["repo", "add", "app"]);
    s.ok(&["workspace", "link", "app"]);
    s.list("renamed");
    s.ok(&["repo", "ls"]);
    let both = [former.clone(), direct.clone()];
    for filter in [
        &["--workspace", "item"][..],
        &["--space", "dev"],
        &["--repo", "app", "--workspace", id, "--space", "dev"],
    ] {
        assert_eq!(s.selected(filter), both);
    }
    assert_eq!(
        s.selected(&["--repo", "renamed"]),
        [legacy, branch, former, direct]
    );
    let out = s.sessions(
        "other",
        &[
            "sql",
            "select workspace, repos, space, label from sessions",
            "--json",
        ],
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        json!([{"workspace":"Work item","repos":"renamed","space":"dev","label":"renamed · Work item"}])
    );
    s.ok(&["workspace", "archive"]);
    s.ok(&["repo", "archive", "renamed"]);
    assert_eq!(s.selected(&["--repo", "app", "--space", "dev"]), both);
    for (flag, bad, near) in [
        ("--repo", "renamd", "renamed"),
        ("--workspace", "wrk", "Work item"),
        ("--space", "dv", "dev"),
    ] {
        let out = s.sessions("logs", &["list", "--ids", flag, bad]);
        assert!(
            !out.status.success()
                && out.stdout.is_empty()
                && String::from_utf8_lossy(&out.stderr).contains(near),
            "{out:?}"
        );
    }
}

#[test]
fn root_is_never_a_repo_name_with_or_without_a_registry() {
    for s in [Sandbox::new(), Sandbox::repos()] {
        s.transcript("logs", &s.root.join("tool/worktrees/topic"), 1);
        let out = s.sessions("logs", &["list", "--repo", "/", "--ids"]);
        assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("unknown repo"),
            "{out:?}"
        );
    }
}

#[test]
fn folders_work_without_a_registry_and_corruption_never_expands_a_filter() {
    let s = Sandbox::new();
    let id = s.transcript("logs", &s.root.join("tool/worktrees/topic"), 1);
    assert_eq!(s.selected(&["--repo", "TOOL"]), [id]);
    assert!(!s
        .sessions("logs", &["list", "--repo", "too"])
        .status
        .success());
    fs::create_dir_all(s.root.join("config")).unwrap();
    fs::write(s.root.join("config/registry.json"), "{").unwrap();
    let out = s.sessions("logs", &["list"]);
    assert!(
        out.status.success()
            && String::from_utf8_lossy(&out.stderr).contains("Warning")
            && String::from_utf8_lossy(&out.stdout).contains("topic"),
        "{out:?}"
    );
    for flag in ["--workspace", "--repo", "--space"] {
        assert!(!s.sessions("logs", &["list", flag, "tool"]).status.success());
    }
}

#[test]
fn same_repo_across_spaces_and_link_changes_use_the_current_registry() {
    use claude_code_manager_core::registry::{testkit, RegistryStore};
    let s = Sandbox::new();
    let store = RegistryStore::new(s.root.join("config"));
    let mut ids = vec![];
    let mut workspaces = vec![];
    for (n, name) in [(1, "north"), (2, "south")] {
        let space = testkit::space(&store, name, &s.root.join(name)).unwrap();
        let (id, w) = store.create(name, "", &["ticket".into()]).unwrap();
        ids.push(s.transcript("logs", &w.path, n));
        workspaces.push(id);
        let mut reg = s.registry();
        reg["repos"][space.harness.to_string()]["name"] = json!("shared");
        reg["workspaces"][id.to_string()]["repos"] =
            json!([{"repo":space.harness,"dir":"local","branch":null}]);
        reg["workspaces"][id.to_string()]["linked_repo"] = json!(space.harness);
        fs::write(s.root.join("config/registry.json"), reg.to_string()).unwrap();
    }
    assert_eq!(
        s.selected(&["--repo", "SHARED"]),
        [&ids[1], &ids[0]].map(Clone::clone)
    );
    assert_eq!(
        s.selected(&[
            "--repo",
            "shared",
            "--space",
            "north",
            "--workspace",
            "ticket"
        ]),
        [ids[0].clone()]
    );
    assert!(!s
        .sessions("logs", &["list", "--workspace", "ticket"])
        .status
        .success());
    let before = s.sessions("logs", &["list"]);
    assert!(String::from_utf8_lossy(&before.stdout).contains("shared · New workspace"));
    store.unlink_repo(workspaces[0]).unwrap();
    let after = s.sessions("logs", &["list", "--space", "north"]);
    let text = String::from_utf8_lossy(&after.stdout);
    assert!(
        text.contains("New workspace") && !text.contains("shared ·"),
        "{text}"
    );
}

#[test]
fn workspace_activity_is_ordered_scoped_and_readable_during_a_writer() {
    use claude_code_manager_core::store::paths::Roots;
    use claude_code_manager_query::Store;
    let mut s = Sandbox::repos();
    s.open("one");
    s.open("two");
    let first = s.cwd.clone();
    s.new_work();
    let id = s.transcript("logs", &first, 4);
    s.transcript("logs", &first.join("worktrees/one"), 3);
    s.transcript("logs", &s.cwd, 1);
    let roots = Roots {
        claude: Some(s.root.join("logs")),
        agy: Some(s.root.join("agy")),
        codex: Some(s.root.join(".codex")),
        ..Roots::default()
    };
    let cache = s.root.join("cache");
    let ls = |opts: &[&str]| {
        let out = s
            .cli()
            .arg("--root")
            .arg(s.root.join("logs"))
            .arg("--agy-root")
            .arg(s.root.join("agy"))
            .args(["workspace", "ls", "--json"])
            .args(opts)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let rows = ls(&[]);
    assert_eq!(rows[0]["path"], json!(first), "{rows}");
    assert_eq!(rows[0]["sessions"][0], id);
    assert_eq!(rows[0]["repo_names"], json!(["app"]));
    assert_eq!(rows[0]["running"], json!([]));
    assert!(rows[0]["last"].is_string());
    for opts in [&["AP"][..], &["--repo", "app", "--space", "dev"]] {
        assert_eq!(ls(opts), json!([rows[0]]));
    }
    let store = Store::open(&roots, &cache).unwrap();
    store
        .conn
        .execute_batch("begin immediate; delete from s_sessions")
        .unwrap();
    s.transcript("logs", &s.cwd, 5);
    assert_eq!(ls(&[]), rows);
    store.conn.execute_batch("rollback").unwrap();
    assert_eq!(ls(&[])[0]["path"], json!(s.cwd));
    let bad = s
        .cli()
        .arg("--cache-dir")
        .arg(s.root.join("list"))
        .args(["workspace", "ls"])
        .output()
        .unwrap();
    assert!(
        bad.status.success() && String::from_utf8_lossy(&bad.stdout).contains("?"),
        "{bad:?}"
    );
}

#[test]
fn work_has_no_type_to_filter_or_group_by() {
    let s = Sandbox::repos();
    s.transcript("logs", &s.cwd, 1);
    for args in [
        &["workspace", "create", "--kind", "sample"][..],
        &["workspace", "ls", "--kind", "sample"],
        &["workspace", "set-kind", "sample"],
        &["sessions", "list", "--kind", "sample"],
    ] {
        let out = s.cli().args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?} {out:?}");
    }
    for view in [
        "sessions",
        "turns",
        "prompts",
        "replies",
        "calls",
        "questions",
        "events",
        "commands",
        "failures",
        "children",
        "workflows",
        "swarms",
        "board",
    ] {
        let query = format!("select * from {view} limit 0");
        let out = s.sessions("logs", &["sql", &query, "--csv"]);
        assert!(out.status.success(), "{view} {out:?}");
        let head = String::from_utf8(out.stdout).unwrap();
        let names: Vec<_> = head.trim_end().split(',').collect();
        assert!(
            names.contains(&"space") && !names.contains(&"kind"),
            "{view} {names:?}"
        );
        let own = match view {
            "turns" | "prompts" => "turn_kind",
            "children" => "child_kind",
            "board" => "post_kind",
            _ => continue,
        };
        assert!(names.contains(&own), "{view} {names:?}");
    }
}
