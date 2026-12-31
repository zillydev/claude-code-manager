use super::*;
use claude_code_manager_core::registry::RegistryStore;
use uuid::Uuid;

fn setup(marker: Option<&str>) -> Sandbox {
    let mut s = Sandbox::new();
    let mut files=vec![
        ("space.toml","clone='foo/{name}'\ngithub_account='foo'\n[kinds.work]\ntitle='Work'\ndefault=true\n[kinds.timed]\ntitle='Scheduled'\n[kinds.other]\ntitle='Other'"),
        ("kinds/work/template/AGENTS.md","work"),
        ("kinds/timed/template/AGENTS.md","tasks"),
        ("kinds/timed/rules.md","local tasks"),
        ("kinds/other/template/AGENTS.md","other"),
    ];
    if let Some(marker) = marker {
        files.push(("automation-kind", marker));
    }
    let harness = s.bare("kit", &files);
    s.add("dev", &harness);
    s.cwd = s.root.join("dev");
    s
}

fn db(s: &Sandbox) -> PathBuf {
    s.root.join("config/automations/automations.json")
}

#[test]
fn six_verbs_share_previews_and_keep_applied_state_separate_from_edits() {
    let mut s = setup(Some("timed\n"));
    let made = s.ok(&["automation", "init", "--name", "Morning", "--repo", "kit"]);
    let id = made["id"].as_str().unwrap();
    let repo = &s.registry()["spaces"]["dev"]["harness"];
    assert_eq!(made["kind"], "timed");
    assert_eq!(&made["linked_repo"], repo);
    s.cwd = PathBuf::from(made["path"].as_str().unwrap());
    for path in [
        "AGENTS.md",
        "automation.toml",
        "run.sh",
        "state",
        "scratch",
        "worktrees/kit/space.toml",
    ] {
        assert!(s.cwd.join(path).exists(), "{path}");
    }
    assert!(s.context(&s.cwd).contains("local tasks"));
    assert_eq!(s.ok(&["automation", "get"])["status"], "draft");
    assert_eq!(s.ok(&["automation", "validate"])["next"], json!([]));
    let file = s.cwd.join("automation.toml");
    let text="command=['sh','run.sh']\n[[schedule]]\ncron='0 9 * * *'\ntimezone='Asia/Tokyo'\nname='first'\n[[schedule]]\ncron='0 0 * * *'\ntimezone='UTC'\nname='second'\n[policy]\nretries=3\n";
    fs::write(&file, text).unwrap();
    let before = fs::read(db(&s)).unwrap();
    let v = s.ok(&["automation", "validate", "Morning"]);
    assert_eq!(fs::read(db(&s)).unwrap(), before);
    assert_eq!(v["next"].as_array().unwrap().len(), 3);
    assert_eq!(v["next"][0]["name"], "first");
    assert!(v["summary"].as_str().unwrap().contains("09:00 every day"));
    let applied = s.ok(&["automation", "apply", id]);
    assert_eq!(v, applied);
    assert_eq!(applied["enabled"], false);
    let next = s.ok(&["automation", "next", "--count", "5"]);
    assert_eq!(next["next"].as_array().unwrap().len(), 5);
    assert_eq!(next["next"][0], v["next"][0]);
    assert!(s.run(&["automation", "next"], 0).contains("first"));
    assert!(s.run(&["automation", "validate"], 0).contains("Asia/Tokyo"));
    assert!(s.run(&["automation", "apply"], 0).contains("paused"));
    assert!(s
        .run(&["automation", "get"], 0)
        .contains("Applied configuration"));
    let row = s.ok(&["automation", "get", s.cwd.to_str().unwrap()]);
    assert_eq!(row["applied"]["config"]["policy"]["retries"], 3);
    assert_eq!(row["applied"]["sha256"], v["sha256"]);
    assert_eq!(row["unapplied_edits"], false);
    assert_eq!(row["latest_run"], Value::Null);
    assert_eq!(row["next_run"], v["next"][0]);
    let list = s.ok(&[
        "automation",
        "ls",
        "--space",
        "dev",
        "--repo",
        "kit",
        "--status",
        "paused",
    ]);
    assert_eq!(list[0]["id"], id);
    assert_eq!(
        s.ok(&["automation", "ls", "--status", "enabled"]),
        json!([])
    );
    assert!(s.run(&["automation", "ls"], 0).contains("Morning"));
    fs::write(&file, "command=['date']\n[policy]\nmissed='all'").unwrap();
    for verb in ["validate", "apply"] {
        let error = s.error(&["automation", verb]);
        assert!(
            error.contains("line 3") && error.contains("policy.missed"),
            "{error}"
        );
    }
    assert_eq!(s.ok(&["automation", "get"])["unapplied_edits"], true);
    assert_eq!(s.ok(&["automation", "next"])["next"], v["next"]);
    assert!(s
        .error(&["automation", "next", "--count", "0"])
        .contains("count"));
    let store = RegistryStore::new(s.root.join("config"));
    let uuid = Uuid::parse_str(id).unwrap();
    store
        .automations()
        .enable(uuid, chrono::Utc::now().timestamp_millis())
        .unwrap();
    fs::write(&file, text.replace("3\n", "2\n")).unwrap();
    assert_eq!(s.ok(&["automation", "apply"])["enabled"], true);
    assert!(s.error(&["workspace", "archive"]).contains("--force"));
    s.ok(&["workspace", "archive", "--force"]);
    assert_eq!(s.ok(&["automation", "get"])["enabled"], false);
    assert!(s.error(&["automation", "apply"]).contains("archived"));
    s.ok(&["workspace", "unarchive", id]);
    assert_eq!(s.ok(&["automation", "get"])["status"], "paused");
}

#[test]
fn committed_kind_marks_workspace_creation_and_keeps_links_across_kind_changes() {
    let mut s = setup(Some("timed"));
    let registry = s.registry();
    let repo = registry["spaces"]["dev"]["harness"].as_str().unwrap();
    let harness = s.root.join("dev/repos").join(repo);
    fs::write(harness.join("automation-kind"), "other").unwrap();
    let w = s.ok(&[
        "workspace",
        "create",
        "--kind",
        "timed",
        "--repo",
        "kit",
        "--alias",
        "task",
    ]);
    let id = w["id"].as_str().unwrap();
    assert_eq!(w["linked_repo"], repo);
    assert_eq!(s.ok(&["automation", "get", "task"])["id"], id);
    s.cwd = w["path"].as_str().unwrap().into();
    s.ok(&["workspace", "set-kind", "other"]);
    assert_eq!(s.ok(&["workspace", "get"])["linked_repo"], repo);
    s.ok(&["workspace", "unlink"]);
    s.ok(&["workspace", "link", "kit"]);
    assert_eq!(s.ok(&["automation", "get"])["repo"], "kit");
    assert!(s.registry()["workspaces"][id].get("automation").is_none());
    let other = s.ok(&[
        "workspace",
        "create",
        "--kind",
        "other",
        "--name",
        "regular",
    ]);
    assert!(s
        .error(&["automation", "get", other["id"].as_str().unwrap()])
        .contains("not an automation"));
    assert_eq!(s.ok(&["automation", "ls"]).as_array().unwrap().len(), 1);
}

#[test]
fn fallback_uses_the_default_kind_without_promoting_ordinary_workspaces() {
    let mut s = setup(None);
    let plain = s.ok(&["workspace", "create", "--kind", "work"]);
    assert!(!db(&s).exists());
    assert!(s
        .error(&["automation", "get", plain["id"].as_str().unwrap()])
        .contains("not an automation"));
    s.cwd = s.root.clone();
    let path = s.run(
        &["automation", "init", "--space", "dev", "--repo", "kit"],
        0,
    );
    let info = s.ok(&["automation", "get", &path]);
    assert_eq!(info["kind"], "work");
    assert_eq!(info["repo"], "kit");
    assert_eq!(info["enabled"], false);
    let kb = Sandbox::setup();
    assert!(kb
        .error(&["automation", "init", "--space", "dev", "--repo", "kb"])
        .contains("knowledge base"));
    assert!(!db(&kb).exists());
}

#[test]
fn invalid_marker_and_failed_rule_delivery_publish_nothing() {
    let s = setup(Some("missing"));
    assert!(s.error(&["automation", "init"]).contains("automation-kind"));
    assert!(!db(&s).exists());
    let s = setup(Some("timed"));
    let repo = s.registry()["spaces"]["dev"]["harness"]
        .as_str()
        .unwrap()
        .to_string();
    let main = s.root.join("dev/repos").join(repo);
    fs::create_dir(main.join("skills")).unwrap();
    fs::write(main.join("kinds/timed/template/.agents"), "clash").unwrap();
    let _ = s.error(&["automation", "init", "--repo", "kit"]);
    assert!(s.registry()["workspaces"].as_object().unwrap().is_empty());
    assert!(!db(&s).exists());
}

#[test]
fn protected_store_covers_nested_edits_commands_and_parent_removal() {
    let mut s = setup(Some("timed"));
    let init = s.ok(&["automation", "init"]);
    s.cwd = init["path"].as_str().unwrap().into();
    let dir = s.root.join("config/automations");
    let log = dir.join("draft/logs/new.log");
    let alias = s.cwd.join("alias");
    std::os::unix::fs::symlink(&dir, &alias).unwrap();
    for path in [log.clone(), alias.join("attempts/run.exit"), db(&s)] {
        s.refuse(
            "claude",
            json!({"cwd":s.cwd,"tool_name":"Edit","tool_input":{"file_path":path}}),
            "ccm automation",
        );
    }
    for command in [
        format!("rm -rf {}", dir.display()),
        format!("rm -f {}", log.display()),
        format!("echo hi > {}", log.display()),
    ] {
        s.refuse(
            "claude",
            json!({"cwd":s.cwd,"tool_name":"Bash","tool_input":{"command":command}}),
            "ccm automation",
        );
    }
    assert_eq!(s.ok(&["hook", "log"])["counts"]["store-edit"], 6);
}

#[test]
fn a_manual_run_blocks_forced_archive_and_get_shows_the_latest_history_entry() {
    use claude_code_manager_core::automations::{history::Entry, plan::Outcome};
    let mut s = setup(Some("timed"));
    let made = s.ok(&["automation", "init"]);
    s.cwd = made["path"].as_str().unwrap().into();
    s.ok(&["automation", "apply"]);
    let id = Uuid::parse_str(made["id"].as_str().unwrap()).unwrap();
    let db = RegistryStore::new(s.root.join("config")).automations();
    let past = Uuid::now_v7();
    let entry = Entry {
        number: 1,
        run_id: past,
        attempt: 1,
        transition: "finished".into(),
        at_ms: 100,
        slot: None,
        outcome: Some(Outcome::Quiet),
        sessions: vec![],
        extra: Default::default(),
    };
    db.history(id).append(&entry).unwrap();
    db.claim_manual(id, Uuid::now_v7()).unwrap();
    assert!(s
        .error(&["workspace", "archive", "--force"])
        .contains("active run"));
    let row = s.ok(&["automation", "get"]);
    assert_eq!(row["status"], "active");
    assert_eq!(row["latest_run"], json!(entry));
    assert_eq!(row["active"]["phase"], "pending");
    assert!(s.registry()["workspaces"][id.to_string()]["archived_at"].is_null());
}

/// `other`'s run is found whichever automation the store lists first, so both take a turn at being unreadable.
#[test]
fn logs_finds_a_run_past_another_automations_unreadable_history() {
    use claude_code_manager_core::automations::{history::Entry, plan::Outcome};
    let s = setup(Some("timed"));
    let db = RegistryStore::new(s.root.join("config")).automations();
    let made = ["A", "B"].map(|name| {
        let made = s.ok(&["automation", "init", "--name", name]);
        let id = Uuid::parse_str(made["id"].as_str().unwrap()).unwrap();
        let run = Uuid::now_v7();
        let entry = Entry {
            number: 1,
            run_id: run,
            attempt: 1,
            transition: "settled".into(),
            at_ms: 100,
            slot: None,
            outcome: Some(Outcome::Quiet),
            sessions: vec![],
            extra: Default::default(),
        };
        db.history(id).append(&entry).unwrap();
        let log = db.log(id, run, 1);
        fs::create_dir_all(log.parent().unwrap()).unwrap();
        fs::write(log, format!("from {name}\n")).unwrap();
        (id, run.to_string(), format!("from {name}"))
    });
    for (broken, other) in [(0, 1), (1, 0)] {
        let (id, lost, _) = &made[broken];
        let (_, run, said) = &made[other];
        let path = db.history(*id).path().to_owned();
        let kept = fs::read(&path).unwrap();
        fs::write(&path, "half a row\n").unwrap();
        assert_eq!(s.run(&["automation", "logs", run], 0).trim_end(), said);
        for missing in [lost, &Uuid::nil().to_string()] {
            let why = s.error(&["automation", "logs", missing]);
            for part in [missing, &id.to_string(), "runs.jsonl line 1"] {
                assert!(why.contains(part), "{why}");
            }
        }
        fs::write(&path, kept).unwrap();
    }
    let unknown = s.error(&["automation", "logs", &Uuid::nil().to_string()]);
    assert_eq!(unknown, format!("unknown run {}", Uuid::nil()));
}
