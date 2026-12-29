#![allow(clippy::unwrap_used)]

use claude_code_manager_core::store::paths::CONFIG_DIR_VAR;
use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;
use tempfile::TempDir;

fn idle(row: &Value) -> Value {
    let mut view = row.clone();
    view["linked_repo_name"] = Value::Null;
    view["repo_names"] = json!([]);
    view["sessions"] = json!([]);
    view["running"] = json!([]);
    view["last"] = Value::Null;
    view
}

#[path = "support/archive.rs"]
mod archive;

struct Sandbox {
    daemon: std::sync::OnceLock<archive::Daemon>,
    _dir: TempDir,
    root: PathBuf,
    cwd: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::create_dir(root.join(".codex")).unwrap();
        fs::write(
            root.join(".codex/config.toml"),
            r#"project_root_markers = [".git", ".ccm-space"]"#,
        )
        .unwrap();
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_ccm"), root.join("ccm")).unwrap();
        fs::write(root.join("gh"), "#!/bin/sh\nexit 1\n").unwrap();
        fs::set_permissions(root.join("gh"), fs::Permissions::from_mode(0o755)).unwrap();
        Self {
            daemon: Default::default(),
            _dir: dir,
            cwd: root.clone(),
            root,
        }
    }
    fn command(&self, program: &str) -> Command {
        let mut cmd = Command::new(program);
        cmd.env_clear()
            .current_dir(&self.cwd)
            .env("HOME", &self.root)
            .env("CCM_ORCH_RUNTIME_DIR", self.root.join("run"))
            .env("CLAUDE_CODE_MANAGER_CACHE_DIR", self.root.join("cache"))
            .env("CODEX_HOME", self.root.join(".codex"))
            .env(CONFIG_DIR_VAR, self.root.join("config"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ALLOW_PROTOCOL", "file")
            .env("PATH", format!("{}:/usr/bin:/bin", self.root.display()));
        cmd
    }
    fn bare(&self, name: &str, files: &[(&str, &str)]) -> String {
        let work = self.root.join(name);
        fs::create_dir(&work).unwrap();
        let git = |args: &[&str]| {
            let out = self
                .command("git")
                .current_dir(&work)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {out:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        for (name, text) in files {
            let path = work.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        git(&["add", "."]);
        git(&[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.org",
            "commit",
            "-qm",
            "fixture",
        ]);
        let bare = self.root.join(format!("{name}.git")).display().to_string();
        git(&["clone", "-q", "--bare", ".", &bare]);
        bare
    }
    fn cli(&self) -> Command {
        self.command(env!("CARGO_BIN_EXE_ccm"))
    }
    fn prepare_archive(&self, args: &[&str]) {
        if args.starts_with(&["workspace", "archive"]) {
            self.daemon
                .get_or_init(|| archive::Daemon::start(self.cli(), &self.root));
        }
    }
    fn run(&self, args: &[&str], code: i32) -> String {
        self.prepare_archive(args);
        let out = self.cli().args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(code), "{args:?} {out:?}");
        if code == 0 && args.starts_with(&["repo", "add"]) {
            let notice = std::str::from_utf8(&out.stderr).unwrap();
            assert_eq!(notice.lines().count(), 1, "{out:?}");
            assert!(notice.contains("`worktrees/"), "{out:?}");
        } else {
            assert!(out.stderr.is_empty(), "{out:?}");
        }
        String::from_utf8(out.stdout).unwrap().trim_end().into()
    }
    fn json(&self, args: &[&str], code: i32) -> Value {
        let mut args = args.to_vec();
        args.push("--json");
        let result: Value = serde_json::from_str(&self.run(&args, code)).unwrap();
        if code != 0 {
            assert_eq!(
                result,
                json!({"type":"error","code":1,"message":result["message"]})
            );
        }
        result
    }
    fn ok(&self, args: &[&str]) -> Value {
        self.json(args, 0)
    }
    fn error(&self, args: &[&str]) -> String {
        self.json(args, 1)["message"].as_str().unwrap().into()
    }
    fn registry(&self) -> Value {
        serde_json::from_slice(&fs::read(self.root.join("config/registry.json")).unwrap()).unwrap()
    }
    fn add(&self, name: &str, harness: &str) -> Value {
        self.ok(&["space", "add", name, "--root", name, "--harness", harness])
    }
    fn setup() -> Self {
        let s = Self::new();
        let kb = s.bare("guide", &[("note.md", "text")]);
        let config = format!("clone='example/{{name}}'\ngithub_account='first'\nkb='{kb}'\nprotected_files=['example']\n[kinds.sample]\ntitle='Samples'\ndefault=true\nby_repo=true");
        let harness = s.bare(
            "kit",
            &[
                ("space.toml", &config),
                (
                    "kinds/sample/template/notes/run",
                    "{{NAME}} {{DATE}} {{NAME}}",
                ),
                ("setup", "#!/bin/sh\nexit 0"),
            ],
        );
        s.add("dev", &harness);
        s
    }
}

#[test]
fn registration_and_workspace_lifecycle_preserve_paths_and_files() {
    let mut s = Sandbox::setup();
    let r = s.registry();
    let space = &r["spaces"]["dev"];
    assert_eq!(r["version"], 1);
    assert_eq!(r["repos"].as_object().unwrap().len(), 2);
    assert_eq!(s.ok(&["space", "ls"])[0]["harness"], space["harness"]);
    for (key, name) in [("kb", "guide"), ("harness", "kit")] {
        let id = space[key].as_str().unwrap();
        assert_eq!(r["repos"][id]["name"], name);
        assert!(s.root.join("dev/repos").join(id).join(".git").is_dir());
    }
    assert!(s.error(&["workspace", "create"]).contains("--space"));
    s.cwd = s.root.join("dev");
    let path = PathBuf::from(s.run(
        &[
            "workspace",
            "create",
            "--name",
            "Issue {{DATE}}",
            "--alias",
            "Ticket",
        ],
        0,
    ));
    let run = path.join("notes/run");
    let text = fs::read_to_string(&run).unwrap();
    assert_eq!(text.len(), "Issue {{DATE}} 2026-01-01 Issue {{DATE}}".len());
    assert!(text.starts_with("Issue {{DATE}} 20") && text.ends_with(" Issue {{DATE}}"));
    assert_ne!(fs::metadata(&run).unwrap().permissions().mode() & 0o111, 0);
    s.cwd = path.join("notes");
    let w = s.ok(&["workspace", "get"]);
    let id = w["id"].as_str().unwrap();
    assert_eq!(w["repos"], json!([]));
    assert_eq!(path, s.root.join("dev/w").join(id));
    assert_eq!(
        s.run(&["workspace", "get", "--path"], 0),
        path.to_str().unwrap()
    );
    assert_eq!(s.ok(&["workspace", "get", "--path"]), w["path"]);
    for reference in [id, ".", "run", "ticket", "SSue"] {
        assert_eq!(s.ok(&["workspace", "get", reference]), w);
    }
    for reference in ["ick", "Tikcet", &id[..12]] {
        let error = s.error(&["workspace", "get", reference]);
        assert!(
            error.contains("Ticket") && error.contains("Issue") && error.contains(id),
            "{error}"
        );
    }
    for args in [
        &["workspace", "archive", "ick"][..],
        &["workspace", "alias", "add", "ick", "more"],
        &["workspace", "rename", "ick", "new"],
        &["todo", "bug", "example", "--workspace", "ick"],
        &["todo", "ls", "--workspace", "ick"],
    ] {
        assert!(s.error(args).contains("Ticket"));
    }
    assert_eq!(s.ok(&["todo", "ls", "--workspace", "SSue"]), json!([]));
    assert!(s.error(&["space", "rm", "dev"]).contains(id));
    assert!(s.ok(&["workspace", "archive"])["archived_at"].is_string());
    assert_eq!(s.ok(&["workspace", "ls"]), json!([]));
    assert_eq!(s.ok(&["workspace", "ls", "--archived"])[0]["id"], id);
    assert_eq!(idle(&s.ok(&["workspace", "unarchive", id])), w);
    s.ok(&["workspace", "archive", id]);
    let saved = s.registry();
    let error = s.error(&["space", "rm", "dev"]);
    assert!(
        error.contains("archived workspaces (1)") && error.contains("--force"),
        "{error}"
    );
    assert_eq!(s.registry(), saved);
    s.ok(&["space", "rm", "dev", "--force"]);
    assert_eq!(
        s.registry(),
        json!({"version":1,"repos":{},"workspaces":{},"spaces":{}})
    );
    assert_eq!(fs::read_to_string(run).unwrap(), text);
    assert_eq!(
        fs::read_to_string(
            s.root
                .join("dev/repos")
                .join(space["kb"].as_str().unwrap())
                .join("note.md")
        )
        .unwrap(),
        "text"
    );
}

#[test]
fn removed_checkout_points_back_to_the_workspace_root() {
    let s = Sandbox::setup();
    let workspace = PathBuf::from(s.run(&["workspace", "create", "--space", "dev"], 0));
    let removed = workspace.join("worktrees/topic");
    for args in [
        &["repo", "ls"][..],
        &["workspace", "get"],
        &["kb", "audit"],
        &["todo", "ls"],
    ] {
        fs::create_dir_all(&removed).unwrap();
        let out = s
            .command("/bin/sh")
            .current_dir(&removed)
            .env("PWD", &removed)
            .args([
                "-c",
                r#"/bin/rmdir "$PWD" && exec "$@""#,
                "sh",
                env!("CARGO_BIN_EXE_ccm"),
            ])
            .args(args)
            .arg("--json")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?} {out:?}");
        let error = String::from_utf8(out.stdout).unwrap();
        assert!(
            error.contains("current folder no longer exists")
                && error.contains(workspace.to_str().unwrap()),
            "{args:?}: {error}"
        );
        assert!(!error.contains("os error"), "{error}");
    }
}

#[test]
fn collisions_are_scoped_and_ambiguities_list_all_candidates() {
    let s = Sandbox::setup();
    let other = s.bare(
        "second",
        &[
            (
                "space.toml",
                "clone='example/{name}'\ngithub_account='second'\n[kinds.sample]\ntitle='Samples'\ndefault=true\nby_repo=true",
            ),
            ("kinds/sample/template/file", "text"),
        ],
    );
    assert!(s.add("alt", &other)["kb"].is_null());
    let create = |space: &str| {
        s.ok(&[
            "workspace",
            "create",
            "--space",
            space,
            "--name",
            "Fix",
            "--alias",
            "task",
        ])
    };
    let a = create("dev");
    let b = create("alt");
    let id = a["id"].as_str().unwrap();
    let other = b["id"].as_str().unwrap();
    let error = s.error(&["workspace", "get", "FIX"]);
    assert!(error.contains(id) && error.contains(other));
    s.ok(&["workspace", "archive", other]);
    let miss = s.error(&["workspace", "get", "ask"]);
    assert!(miss.contains("task") && miss.contains(id) && miss.contains(other));
    assert_eq!(s.ok(&["workspace", "get", "task"]), idle(&a));
    assert!(s.error(&["workspace", "get", "ix"]).contains("ambiguous"));
    let c = s.ok(&[
        "workspace",
        "create",
        "--space",
        "dev",
        "--name",
        "Fix tests",
    ]);
    let third = c["id"].as_str().unwrap();
    assert_eq!(s.ok(&["workspace", "get", "fix"]), idle(&a));
    for args in [
        &["workspace", "create", "--space", "dev", "--name", "TaSk"][..],
        &["workspace", "create", "--space", "dev", "--alias", "FiX"],
        &["workspace", "rename", third, "TASK"],
        &["workspace", "alias", "add", third, "new", "fix"],
    ] {
        assert!(s.error(args).contains(id));
    }
    assert_eq!(s.ok(&["workspace", "get", third]), idle(&c));
    s.ok(&["workspace", "alias", "add", id, "one", "two", "TwO"]);
    s.ok(&["workspace", "alias", "rm", id, "ONE", "two"]);
    let changed = s.ok(&["workspace", "rename", id, "Task"]);
    assert_eq!(changed["aliases"], json!(["Fix"]));
    assert_eq!(changed["path"], a["path"]);
    assert_eq!(
        s.ok(&["workspace", "ls", "ask", "--space", "dev"]),
        json!([idle(&changed)])
    );
    assert!(s
        .error(&["workspace", "get", "missing"])
        .contains("not found"));
}

#[test]
fn space_roots_must_be_disjoint_even_through_symlinks() {
    let s = Sandbox::setup();
    let kit = s.root.join("kit.git");
    let harness = kit.to_str().unwrap();
    std::os::unix::fs::symlink(s.root.join("dev"), s.root.join("link")).unwrap();
    let registry = s.registry();
    for path in ["dev", "dev/nested/deeper", "link/sub", ".", "link/.."] {
        let error = s.error(&[
            "space",
            "add",
            "other",
            "--root",
            path,
            "--harness",
            harness,
        ]);
        assert!(error.contains("overlaps space dev"), "{path}: {error}");
        assert_eq!(s.registry(), registry);
    }
    assert!(!s.root.join("dev/nested").exists());
    assert!(!s.root.join("dev/sub").exists());
    assert!(!s.root.join("repos").exists());
    s.add("developer", harness);
}

#[test]
fn failed_harness_or_kb_leaves_no_registration_or_clone() {
    let s = Sandbox::new();
    for (name, config) in [
        ("bad", "unknown=1\nclone='x'\ngithub_account='a'\n[kinds.sample]\ntitle='Samples'\ndefault=true\nby_repo=true"),
        (
            "missing",
            "clone='x'\ngithub_account='a'\nkb='missing-kb.git'\n[kinds.sample]\ntitle='Samples'\ndefault=true\nby_repo=true",
        ),
    ] {
        let harness = s.bare(name, &[("space.toml", config),("kinds/sample/template/a","")]);
        s.error(&[
            "space",
            "add",
            "dev",
            "--root",
            "space",
            "--harness",
            &harness,
        ]);
        assert!(!s.root.join("config/registry.json").exists());
        assert_eq!(fs::read_dir(s.root.join("space/repos")).unwrap().count(), 0);
    }
}

#[test]
fn independent_writers_preserve_every_alias() {
    let s = Sandbox::setup();
    let w = s.ok(&["workspace", "create", "--space", "dev"]);
    let id = w["id"].as_str().unwrap();
    let barrier = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        for i in 0..8 {
            let barrier = &barrier;
            let s = &s;
            scope.spawn(move || {
                barrier.wait();
                s.ok(&["workspace", "alias", "add", id, &format!("alias-{i}")]);
            });
        }
    });
    let saved = s.ok(&["workspace", "get", id]);
    assert_eq!(saved["aliases"].as_array().unwrap().len(), 8);
}

#[test]
fn paths_beat_labels_and_ids_beat_paths() {
    let mut s = Sandbox::setup();
    let w = s.ok(&["workspace", "create", "--space", "dev"]);
    let other = s.ok(&["workspace", "create", "--space", "dev", "--name", "notes"]);
    let id = other["id"].as_str().unwrap();
    s.cwd = PathBuf::from(w["path"].as_str().unwrap());
    fs::create_dir(s.cwd.join(id)).unwrap();
    assert_eq!(s.ok(&["workspace", "get", "notes"]), idle(&w));
    assert_eq!(s.ok(&["workspace", "get", id]), idle(&other));
}

#[test]
fn multiple_repos_require_a_target_and_repo_todos_do_not_block_archive() {
    let mut s = Sandbox::setup();
    let w = s.ok(&["workspace", "create", "--space", "dev"]);
    let id = w["id"].as_str().unwrap();
    let mut reg = s.registry();
    let harness = reg["spaces"]["dev"]["harness"].clone();
    let kb = reg["spaces"]["dev"]["kb"].clone();
    let second = "019a0000-0000-7000-8000-000000000099";
    reg["repos"][second] = json!({
        "space": "dev",
        "name": "other",
        "aliases": [],
        "github_id": null,
        "url": "local/other.git",
        "created_at": "2026-12-20T00:00:00Z",
        "archived_at": null
    });
    // Attaching the space's kb alongside one repo still counts as a single linked repo.
    reg["workspaces"][id]["repos"] = json!([
        {"dir":"kit","repo":harness,"branch":null},
        {"dir":"guide","repo":kb,"branch":null}
    ]);
    fs::write(s.root.join("config/registry.json"), reg.to_string()).unwrap();
    s.cwd = PathBuf::from(w["path"].as_str().unwrap());
    let auto = s.ok(&["todo", "feature", "single-with-kb"]);
    assert_eq!(auto["repo"], harness);
    s.ok(&["todo", "done", auto["id"].as_str().unwrap()]);
    // Two non-kb linked repos require an explicit target.
    reg["workspaces"][id]["repos"] = json!([
        {"dir":"kit","repo":harness,"branch":null},
        {"dir":"other","repo":second,"branch":null}
    ]);
    fs::write(s.root.join("config/registry.json"), reg.to_string()).unwrap();
    assert!(s.error(&["todo", "feature", "new"]).contains("--repo"));
    let item = s.ok(&["todo", "feature", "new", "--repo", "kit", "--claim"]);
    assert_eq!(item["claimed_by"], id);
    assert_eq!(item["repo"], reg["spaces"]["dev"]["harness"]);
    s.ok(&["workspace", "archive"]);
    assert_eq!(
        s.ok(&["todo", "show", item["id"].as_str().unwrap()])["claim_state"],
        "stale"
    );
}

#[path = "registry/repos.rs"]
mod repos;

#[path = "registry/delivery.rs"]
mod delivery;

#[path = "registry/guards.rs"]
mod guards;

#[path = "registry/kinds.rs"]
mod kinds;

#[path = "registry/automation.rs"]
mod automation;
