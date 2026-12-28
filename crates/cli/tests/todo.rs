#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use claude_code_manager_core::store::paths::CONFIG_DIR_VAR;
use serde_json::{json, Value};
use tempfile::TempDir;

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
        Self {
            daemon: Default::default(),
            _dir: dir,
            cwd: root.clone(),
            root,
        }
    }
    fn setup() -> Self {
        let s = Self::new();
        for space in ["dev", "alt"] {
            use claude_code_manager_core::registry::{testkit, RegistryStore};
            testkit::space(
                &RegistryStore::new(s.root.join("config")),
                space,
                &s.root.join(space),
            )
            .unwrap();
        }
        s
    }
    fn cd(&mut self, path: &str) {
        self.cwd = self.root.join(path);
    }
    fn path(&self) -> PathBuf {
        self.root.join("config/todos.json")
    }
    fn create(&self, name: &str) -> Value {
        self.workspace(&["create", "--space", "dev", "--name", name])
    }
    fn linked(&self, name: &str) -> Value {
        let w = self.create(name);
        let file = self.root.join("config/registry.json");
        let mut reg: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        reg["workspaces"][id(&w)]["repos"] =
            json!([{"repo":reg["spaces"]["dev"]["harness"],"dir":"base","branch":null}]);
        fs::write(file, reg.to_string()).unwrap();
        w
    }
    fn cli(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_ccm"));
        c.env_clear()
            .env("HOME", &self.root)
            .env("CCM_ORCH_RUNTIME_DIR", self.root.join("run"))
            .env("CODEX_HOME", self.root.join(".codex"))
            .env(CONFIG_DIR_VAR, self.root.join("config"))
            .current_dir(&self.cwd);
        c
    }
    fn command(&self, group: &str, args: &[&str]) -> Command {
        if group == "workspace" && args.first() == Some(&"archive") {
            self.daemon
                .get_or_init(|| archive::Daemon::start(self.cli(), &self.root));
        }
        let mut c = self.cli();
        c.arg(group).args(args);
        c
    }
    fn run(&self, group: &str, args: &[&str], code: i32) -> String {
        let out = self.command(group, args).output().unwrap();
        assert_eq!(out.status.code(), Some(code), "{group} {args:?}: {out:?}");
        let text = if code == 2 || (code == 1 && !args.contains(&"--json")) {
            assert!(out.stdout.is_empty() && !out.stderr.is_empty(), "{out:?}");
            out.stderr
        } else {
            assert!(out.stderr.is_empty(), "{out:?}");
            out.stdout
        };
        String::from_utf8(text).unwrap().trim_end().to_owned()
    }
    fn json_result(&self, group: &str, args: &[&str], code: i32) -> Value {
        let mut args = args.to_vec();
        args.push("--json");
        let v: Value = serde_json::from_str(&self.run(group, &args, code)).unwrap();
        if code == 1 {
            assert!(!v["message"].as_str().unwrap().is_empty());
            assert_eq!(v, json!({"type":"error","message":v["message"],"code":1}));
        }
        v
    }
    fn workspace(&self, args: &[&str]) -> Value {
        self.json_result("workspace", args, 0)
    }
    fn todo(&self, args: &[&str]) -> Value {
        self.json_result("todo", args, 0)
    }
    fn error(&self, args: &[&str]) -> String {
        self.json_result("todo", args, 1)["message"]
            .as_str()
            .unwrap()
            .into()
    }
    fn titles(&self, args: &[&str]) -> Vec<String> {
        self.todo(args)
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["title"].as_str().unwrap().to_owned())
            .collect()
    }
}

fn id(v: &Value) -> &str {
    v["id"].as_str().unwrap()
}

#[test]
fn no_home_path_usage_errors_and_broken_stores() {
    let s = Sandbox::new();
    assert_eq!(s.todo(&["list"]), json!([]));
    assert!(!s.root.join("config").exists());
    for args in [
        &["ls", "--all", "--space", "dev"][..],
        &["ls", "--project", "x"],
        &["ls", "--only-space", "--repo", "x"],
        &["ls", "--only-space", "--only-repo"],
        &["ls", "--repo", "x", "-w"],
        &["ls", "--all", "-w"],
        &["ready", "--blocked"],
        &["ready", "--wip"],
        &["move", "ab12"],
        &["move", "ab12", "--space", "dev", "-w"],
        &["import", "x"],
        &["import", "x", "--space", "d", "--repo", "p"],
        &["bug", "test", "-w", "--repo", "p"],
        &["feature", "x", "--space", "d", "--repo", "p"],
        &["edit", "aa12", "--kind", "wrong"],
        &["show", "--json"],
        &["note", "ab12"],
        &["block", "ab12"],
        &["attach", "ab12"],
        &["ls", "--unknown", "session", "spawn"],
    ] {
        s.run("todo", args, 2);
    }
    s.run("todo", &["show", "nope"], 1);
    s.error(&["show", "nope"]);
    fs::create_dir_all(s.root.join("config")).unwrap();
    fs::write(s.path(), "{").unwrap();
    for args in [&["ls"][..], &["gc"], &["note", "abcd", "note"]] {
        assert!(s.error(args).contains("todos.json"));
    }
    fs::write(s.root.join("config/registry.json"), "{").unwrap();
    for args in [
        &["ls"][..],
        &["gc"],
        &["done", "abcd"],
        &["bug", "x", "--space", "dev"],
    ] {
        assert!(s.error(args).contains("registry.json"));
    }
    assert_eq!(s.run("todo", &["path"], 0), s.path().display().to_string());
    assert_eq!(fs::read_to_string(s.path()).unwrap(), "{");
}

#[test]
fn sparse_storage_complete_views_edits_filters_and_invalid_inputs() {
    let s = Sandbox::setup();
    let a = s.todo(&["bug", " fix", "thing ", "--space", "dev"]);
    let key = id(&a);
    assert_eq!(key.len(), 6);
    assert_eq!(
        a,
        json!({"id":key,"space":"dev","repo":null,"repo_name":null,"workspace":null,"workspace_name":null,"kind":"bug","state":"ready",
        "title":"fix thing","body":null,"tags":[],"blocked_by":[],"unmet_blockers":[],"blocks":[],"claimed_by":null,
        "claimed_by_name":null,"claim_state":null,"notes":[],"attachments":[],"created_at":a["created_at"]})
    );
    let disk: Value = serde_json::from_slice(&fs::read(s.path()).unwrap()).unwrap();
    assert_eq!(
        disk,
        json!({"version":1,"items":[{"id":key,"space":"dev","kind":"bug","title":"fix thing","created_at":a["created_at"]}]})
    );
    for r in [&key[..4], &key[..5], &format!("[{}]", key.to_uppercase())] {
        assert_eq!(s.todo(&["show", r]), a);
    }
    let before = fs::read(s.path()).unwrap();
    for args in [
        &["show", "thing"][..],
        &["edit", key],
        &["edit", key, "--title", "bad\t"],
        &["edit", key, "--body", "a\rb"],
        &["edit", key, "--add-tag", "a,b"],
        &["edit", key, "--add-tag", "a b"],
        &["note", key, " "],
        &["bug", "x", "--space", "dev", "--claim"],
        &["bug", "x", "--space", "dev", "--after", "absent"],
        &["bug", "x", "--space", "no"],
        &["feature", "x", "--space", "alt", "--attach", "missing"],
    ] {
        s.error(args);
    }
    assert_eq!(fs::read(s.path()).unwrap(), before);
    for _ in 0..2 {
        let t = s.todo(&[
            "edit",
            key,
            "--title",
            "Changed",
            "--body",
            "line\nhere\t",
            "--kind",
            "feature",
            "--add-tag",
            " #DEV ",
            "--add-tag",
            "dev",
            "--add-tag",
            "more",
            "--rm-tag",
            "old",
        ]);
        assert_eq!(t["tags"], json!(["dev", "more"]));
    }
    let note = s.todo(&["note", key, "two", "words"]);
    assert_eq!(note["notes"][0]["text"], "two words");
    for text in ["HERE", "Two Words", "More", "Changed", key] {
        assert_eq!(
            s.titles(&[
                "ls",
                "--feature",
                "--tag",
                "#dev",
                "--tag",
                "MORE",
                "--match",
                text
            ]),
            ["Changed"]
        );
    }
    assert_eq!(
        s.todo(&["ls", "--tag", "dev", "--tag", "absent"]),
        json!([])
    );
    assert_eq!(s.todo(&["ls", "--bug"]), json!([]));
    let t = s.todo(&["edit", key, "--body", "", "--rm-tag", "#Dev"]);
    assert_eq!(t["tags"], json!(["more"]));
    assert_eq!(t["body"], Value::Null);
    assert!(s.run("todo", &["ls", "--full"], 0).contains("two words"));
}

#[test]
fn cwd_defaults_and_explicit_targets() {
    let mut s = Sandbox::setup();
    let solo = s.create("solo");
    let single = s.linked("single");
    for path in ["", "dev", solo["path"].as_str().unwrap()] {
        s.cd(path);
        let msg = s.error(&["bug", "ambiguous"]);
        for flag in ["--repo", "-w", "--space"] {
            assert!(msg.contains(flag), "{msg}");
        }
    }
    s.cd(single["path"].as_str().unwrap());
    let a = s.todo(&["feature", "one"]);
    assert_eq!(a["repo_name"], "dev-harness");
    let b = s.todo(&["bug", "two", "--workspace"]);
    assert_eq!(b["workspace"], id(&single));
    let c = s.todo(&["bug", "three", "--workspace", "solo"]);
    assert_eq!(c["workspace"], id(&solo));
    s.todo(&["bug", "four", "--space", "dev"]);
    assert_eq!(s.titles(&["ls"]), ["one", "two"]);
    assert_eq!(s.titles(&["ls", "--only-space"]), ["four"]);
    assert_eq!(s.titles(&["ls", "--repo", "dev-harness"]), ["one", "two"]);
    assert_eq!(s.titles(&["ls", "--only-repo"]), ["one"]);
    assert_eq!(s.titles(&["ready", "-w"]), ["two"]);
    assert_eq!(s.titles(&["ls", "--workspace", "solo"]), ["three"]);
    assert_eq!(s.titles(&["ls", "--all"]).len(), 4);
    let items: Value = serde_json::from_slice(&fs::read(s.path()).unwrap()).unwrap();
    assert_eq!(items["items"][0]["repo"], a["repo"]);
    assert_eq!(items["items"][1]["workspace"], id(&single));
    assert!(items["items"][1].get("repo").is_none());
    let moved = s.todo(&["move", id(&b), "--repo", "dev-harness"]);
    assert_eq!(moved["workspace"], Value::Null);
    assert_eq!(moved["repo"], a["repo"]);
    s.workspace(&["archive", "single"]);
    s.error(&["bug", "archived", "--workspace", "single"]);
    s.error(&["bug", "archived"]);
}

#[test]
fn cross_space_edges_reject_cycles_and_report_only_newly_unblocked_todos() {
    let s = Sandbox::setup();
    let a = s.todo(&["bug", "first", "--space", "dev"]);
    let b = s.todo(&[
        "feature",
        "second",
        "--space",
        "alt",
        "--after",
        id(&a),
        "--after",
        id(&a),
    ]);
    assert_eq!(b["blocked_by"], json!([id(&a)]));
    let c = s.todo(&["bug", "third", "--space", "dev"]);
    for _ in 0..2 {
        let blocked = s.todo(&["block", id(&c), id(&b), id(&a), id(&b)]);
        assert_eq!(blocked["state"], "blocked");
        assert_eq!(blocked["unmet_blockers"], json!([id(&b), id(&a)]));
    }
    assert_eq!(s.titles(&["ready"]), ["first"]);
    assert_eq!(s.titles(&["ls", "--blocked"]), ["second", "third"]);
    assert!(s
        .run("todo", &["ls"], 0)
        .contains(&format!("[after:{}]", id(&a))));
    s.error(&["block", id(&a), id(&a)]);
    assert!(s.error(&["block", id(&a), id(&c)]).contains("cycle"));
    s.todo(&["unblock", id(&c), id(&a)]);
    s.error(&["unblock", id(&c), id(&a)]);
    s.error(&["block", id(&a), id(&c)]);
    s.todo(&["block", id(&c), id(&a)]);
    let result = s.todo(&["done", id(&a)]);
    assert_eq!(result["removed"]["blocks"], json!([id(&b), id(&c)]));
    assert_eq!(result["unblocked"], json!([s.todo(&["show", id(&b)])]));
    assert_eq!(result["deleted_attachments"], json!([]));
    assert_eq!(s.todo(&["show", id(&c)])["blocked_by"], json!([id(&b)]));
    s.error(&["show", id(&a)]);
}

#[test]
fn claims_archive_protection_and_force_have_distinct_rules() {
    let mut s = Sandbox::setup();
    let work = s.linked("work");
    s.create("notes");
    s.cd(work["path"].as_str().unwrap());
    let a = s.todo(&["bug", "first", "--claim", "-w"]);
    let b = s.todo(&["bug", "-w", "second"]);
    let repo = s.todo(&["feature", "repo", "--claim"]);
    assert_eq!(s.todo(&["claim", id(&a)]), a);
    assert!(s.run("todo", &["ls"], 0).contains("[wip:work]"));
    assert_eq!(s.titles(&["ls", "--wip"]), ["first", "repo"]);
    let blocked = s.todo(&["block", id(&a), id(&b)]);
    assert_eq!(blocked["state"], "blocked");
    assert_eq!(blocked["claim_state"], "wip");
    assert_eq!(s.titles(&["ls", "--wip", "--blocked"]), ["first"]);
    s.todo(&["unblock", id(&a), id(&b)]);
    s.error(&["claim", id(&a), "notes"]);
    s.error(&["claim", id(&a), "base", "--force"]);
    assert_eq!(
        s.todo(&["claim", id(&a), "notes", "--force"])["claimed_by_name"],
        "notes"
    );
    let error = s.json_result("workspace", &["archive", "work"], 1);
    for part in [
        &format!("[{}] first", id(&a)),
        &format!("[{}] second", id(&b)),
        "ccm todo move",
        "ccm todo done",
        "--force",
    ] {
        assert!(error["message"].as_str().unwrap().contains(part), "{error}");
    }
    s.workspace(&["archive", "work", "--force"]);
    s.error(&["claim", id(&b), "work", "--force"]);
    s.error(&["move", id(&a), "--workspace", "work"]);
    let moved = s.todo(&["move", id(&a), "--space", "alt"]);
    assert_eq!(moved["claimed_by_name"], "notes");
    assert_eq!(moved["workspace"], Value::Null);
    assert_eq!(s.todo(&["show", id(&repo)])["state"], "stale");
    assert!(s.run("todo", &["ls"], 0).contains("[stale:work]"));
    assert_eq!(s.titles(&["ready", "--all"]), ["second", "repo"]);
    assert_eq!(s.todo(&["claim", id(&repo), "notes"])["state"], "wip");
    for _ in 0..2 {
        assert_eq!(s.todo(&["unclaim", id(&repo)])["claim_state"], Value::Null);
    }
    s.workspace(&["archive", "notes"]);
    assert_eq!(
        s.todo(&["gc"]),
        json!({"cleared_claims":[id(&a)],"dropped_blockers":[],"deleted_attachments":[]})
    );
    let saved = fs::read(s.path()).unwrap();
    fs::write(s.path(), "{").unwrap();
    s.workspace(&["archive", "work"]);
    s.workspace(&["unarchive", "work"]);
    assert!(
        s.json_result("workspace", &["archive", "work"], 1)["message"]
            .as_str()
            .unwrap()
            .contains("todos.json")
    );
    assert_eq!(s.workspace(&["get", "work"])["archived_at"], Value::Null);
    s.workspace(&["archive", "work", "--force"]);
    fs::write(s.path(), saved).unwrap();
    assert_eq!(s.todo(&["show", id(&b)])["workspace_name"], "work");
}

#[test]
fn attachments_deduplicate_reject_traversal_and_reclaim_only_last_references() {
    let s = Sandbox::setup();
    let hash = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
    for path in [
        "a.PNG",
        "copy.png",
        "b.foo-bar",
        "noext",
        "x.12345678901234567",
    ] {
        fs::write(s.root.join(path), "test").unwrap();
    }
    let dir = s.root.join("config/todo-attachments");
    let name = format!("{hash}.png");
    let blob = dir.join(&name);
    #[cfg(unix)]
    std::os::unix::fs::symlink("a.PNG", s.root.join("link.PNG")).unwrap();
    s.error(&[
        "bug", "broken", "--space", "dev", "--attach", "a.PNG", "--attach", "dev",
    ]);
    assert!(!s.path().exists() && !blob.exists());
    let a = s.todo(&[
        "bug", "a", "--space", "dev", "--attach", "a.PNG", "--attach", "copy.png",
    ]);
    assert_eq!(a["attachments"], json!([{"name":name,"path":blob}]));
    assert_eq!(fs::read(&blob).unwrap(), b"test");
    #[cfg(unix)]
    assert_eq!(s.todo(&["attach", id(&a), "link.PNG"]), a);
    let b = s.todo(&["feature", "b", "--space", "dev"]);
    let t = s.todo(&[
        "attach",
        id(&b),
        "copy.png",
        "b.foo-bar",
        "noext",
        "x.12345678901234567",
    ]);
    assert_eq!(t["attachments"].as_array().unwrap().len(), 2);
    assert_eq!(t["attachments"][1]["name"], hash);
    for invalid in [
        &hash[..7],
        &hash[..8],
        &format!("../{name}"),
        &format!("{}/../todo-attachments/{name}", dir.display()),
        &format!("/else/{name}"),
    ] {
        s.error(&["detach", id(&b), invalid]);
    }
    s.todo(&["detach", id(&b), hash]);
    assert!(!dir.join(hash).exists());
    s.todo(&["detach", id(&a), blob.to_str().unwrap()]);
    assert!(blob.exists());
    s.todo(&["attach", id(&a), "a.PNG"]);
    assert_eq!(s.todo(&["done", id(&b)])["deleted_attachments"], json!([]));
    fs::write(dir.join("orphan"), "unused").unwrap();
    assert_eq!(s.todo(&["gc"])["deleted_attachments"], json!(["orphan"]));
    assert!(blob.exists());
    s.todo(&["detach", id(&a), &hash[..8]]);
    assert!(!blob.exists());
    s.todo(&["attach", id(&a), "copy.png"]);
    assert_eq!(
        s.todo(&["done", id(&a)])["deleted_attachments"],
        json!([name])
    );
    assert!(!blob.exists());
}

#[test]
fn legacy_import_maps_duplicates_and_drops_only_invalid_edges() {
    let s = Sandbox::setup();

    let old = s.todo(&["bug", "Same   title", "--repo", "dev-harness"]);
    let file = ".git/todos.json";
    fs::create_dir(s.root.join(".git")).unwrap();
    let path = s.root.join(file);
    let args = ["import", file, "--repo", "dev-harness"];
    let saved = fs::read(s.path()).unwrap();
    for raw in [
        "{",
        r#"{"version":2,"items":[]}"#,
        r#"{"version":1,"items":[{"id":"x"}]}"#,
    ] {
        fs::write(&path, raw).unwrap();
        s.error(&args);
        assert_eq!(fs::read(s.path()).unwrap(), saved);
    }
    let input=json!({"version":1,"items":[
        {"id":"old","kind":"bug","title":" SAME title "},
        {"id":"a","kind":"feature","title":"New","body":"see screenshots/a.png","created":"2024-12-01","wip":"topic","after":["old","a","missing","b","b"],
          "notes":[{"text":"   "},{"date":"2025-01-01T04:00:00+04:00","text":"screenshots/b.png"}]},
        {"id":"b","kind":"bug","title":"Two","created":"bad","after":["a"]},
        {"id":"c","kind":"bug","title":" new "},
        {"id":"d","kind":"bug","title":"Three","after":["c"]}
    ]}).to_string();
    fs::write(&path, &input).unwrap();
    let v = s.todo(&args);
    assert_eq!(v["skipped"], 2);
    assert_eq!(v["remapped_edges"], 3);
    assert_eq!(v["noted_legacy_claims"], 1);
    let items = v["added"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    let a = &items[0];
    assert_eq!(a["blocked_by"], json!([id(&old), id(&items[1])]));
    assert_eq!(items[1]["blocked_by"], json!([]));
    assert_eq!(items[2]["blocked_by"], json!([id(a)]));
    assert_eq!(a["created_at"], "2024-12-01T00:00:00Z");
    assert_eq!(a["body"], "see screenshots/a.png");
    assert_eq!(
        a["notes"][0],
        json!({"at":"2025-01-01T00:00:00Z","text":"screenshots/b.png"})
    );
    assert_eq!(a["notes"][1]["text"], "imported: legacy wip branch topic");
    assert_eq!(a["claimed_by"], Value::Null);
    assert_eq!(s.todo(&args)["skipped"], 5);
    assert_eq!(s.todo(&["import", file, "--space", "dev"])["skipped"], 1);
    assert_eq!(fs::read_to_string(path).unwrap(), input);
    assert_eq!(
        s.titles(&["ls", "--only-repo", "--repo", "dev-harness"])[0],
        "New"
    );
}

#[test]
fn independent_cli_processes_serialize_add_and_note() {
    let s = Sandbox::setup();
    let first = s.todo(&["bug", "shared", "--space", "dev"]);
    let barrier = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                barrier.wait();
                s.todo(&["bug", "concurrent", "--space", "dev"]);
                s.todo(&["note", id(&first), "new", "note"]);
            });
        }
    });
    assert_eq!(s.titles(&["ls"]).len(), 9);
    assert_eq!(
        s.todo(&["show", id(&first)])["notes"]
            .as_array()
            .unwrap()
            .len(),
        8
    );
}

#[test]
fn reject_importing_the_destination_as_legacy_input() {
    let s = Sandbox::setup();
    s.todo(&["bug", "same file", "--space", "dev"]);
    let before = fs::read(s.path()).unwrap();
    s.error(&["import", "config/./todos.json", "--space", "alt"]);
    assert_eq!(fs::read(s.path()).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn only_implicit_scopes_require_a_working_directory() {
    let s = Sandbox::setup();
    s.create("work");
    let task = s.todo(&["bug", "survives", "--space", "dev"]);
    let removed = s.root.join("removed");
    let run = |args: &[&str], code| {
        fs::create_dir(&removed).unwrap();
        let out = Command::new("/bin/sh")
            .env_clear()
            .env("HOME", &s.root)
            .env("CODEX_HOME", s.root.join(".codex"))
            .env(CONFIG_DIR_VAR, s.root.join("config"))
            .current_dir(&removed)
            .args(["-c", r#"/bin/rmdir "$1" && shift && exec "$@""#, "sh"])
            .arg(&removed)
            .arg(env!("CARGO_BIN_EXE_ccm"))
            .arg("todo")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code), "{args:?}: {out:?}");
        String::from_utf8(if code == 0 { out.stdout } else { out.stderr }).unwrap()
    };
    assert_eq!(run(&["path"], 0).trim(), s.path().to_str().unwrap());
    assert!(run(&["show", id(&task)], 0).contains("survives"));
    assert!(run(&["ls", "--all"], 0).contains("survives"));
    assert!(run(&["ls", "--space", "dev"], 0).contains("survives"));
    run(&["move", id(&task), "--workspace", "work"], 0);
    assert!(run(&["ls", "--workspace", "work"], 0).contains("survives"));
    run(&["claim", id(&task), "work"], 0);
    for args in [
        &["ls"][..],
        &["bug", "implicit"],
        &["claim", id(&task)],
        &["bug", "explicit", "--space", "dev", "--claim"],
        &["move", id(&task), "-w"],
    ] {
        let message = run(args, 1);
        assert!(message.contains("current folder no longer exists"), "{args:?}: {message}");
        assert!(!message.contains("os error"), "{message}");
    }
    run(&["done", id(&task)], 0);
    assert_eq!(s.todo(&["ls", "--all"]), json!([]));
}

#[test]
fn legacy_import_rejects_centralized_copies_but_accepts_author_metadata() {
    let s = Sandbox::setup();
    s.todo(&["bug", "centralized", "--space", "dev"]);
    let before = fs::read(s.path()).unwrap();
    let input = s.root.join("backup.json");
    fs::copy(s.path(), &input).unwrap();
    let args = ["import", "backup.json", "--space", "alt"];
    let reject = || {
        let message = s.error(&args);
        assert!(
            message.contains("centralized todos.json")
                && message.contains("legacy .git/todos.json"),
            "{message}"
        );
        assert_eq!(fs::read(s.path()).unwrap(), before);
    };
    reject();
    assert_eq!(fs::read(&input).unwrap(), before);

    let legacy = json!({
        "id": "old", "kind": "bug", "title": "legacy", "by": "agent",
        "notes": [{"text":"evidence", "by":"agent"}]
    });
    let copy: Value = serde_json::from_slice(&before).unwrap();
    for field in ["space", "created_at"] {
        let mut item = copy["items"][0].clone();
        item.as_object_mut().unwrap().remove(field);
        fs::write(
            &input,
            json!({"version":1,"items":[legacy,item]}).to_string(),
        )
        .unwrap();
        reject();
    }
    fs::write(&input, json!({"version":1,"items":[legacy]}).to_string()).unwrap();
    let result = s.todo(&args);
    assert_eq!(result["added"][0]["notes"][0]["text"], "evidence");
}
