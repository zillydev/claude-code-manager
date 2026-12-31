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
    assert_eq!(s.todo(&["ls", "--all"]), json!([]));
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
        &["move", "ab12", "--space", "dev", "-w"],
        &["add", "test", "-w", "--repo", "p"],
        &["feature", "x"],
        &["bug", "x"],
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
    for args in [&["ls", "--all"][..], &["gc"], &["note", "abcd", "note"]] {
        assert!(s.error(args).contains("todos.json"));
    }
    fs::write(s.root.join("config/registry.json"), "{").unwrap();
    for args in [
        &["ls", "--all"][..],
        &["gc"],
        &["done", "abcd"],
        &["add", "x", "--space", "dev"],
    ] {
        assert!(s.error(args).contains("registry.json"));
    }
    assert_eq!(s.run("todo", &["path"], 0), s.path().display().to_string());
    assert_eq!(fs::read_to_string(s.path()).unwrap(), "{");
}

#[test]
fn sparse_storage_complete_views_edits_filters_and_invalid_inputs() {
    let s = Sandbox::setup();
    let a = s.todo(&["add", " fix", "thing ", "--space", "dev"]);
    let key = id(&a);
    assert_eq!(key.len(), 6);
    assert_eq!(a["title"], "fix thing");
    assert_eq!(a["state"], "ready");
    assert_eq!(a["tags"], json!([]));
    assert_eq!(a["created_at"], a["updated_at"]);
    assert!(a.get("kind").is_none());
    let disk: Value = serde_json::from_slice(&fs::read(s.path()).unwrap()).unwrap();
    let ownership = disk["items"][0]["ownership"].as_str().unwrap();
    assert!(uuid::Uuid::parse_str(ownership).is_ok());
    assert_eq!(
        disk,
        json!({"version":2,"items":[{"id":key,"space":"dev","title":"fix thing","created_at":a["created_at"],"updated_at":a["updated_at"],"updated_by":{},"ownership":ownership,"revision":a["revision"]}]})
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
        &["add", "x", "--space", "dev", "--claim"],
        &["add", "x", "--space", "dev", "--after", "absent"],
        &["add", "x", "--space", "no"],
        &["add", "x", "--space", "alt", "--attach", "missing"],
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
            s.titles(&["ls", "--all", "--tag", "#dev", "--tag", "MORE", "--match", text]),
            ["Changed"]
        );
    }
    assert_eq!(
        s.todo(&["ls", "--all", "--tag", "dev", "--tag", "absent"]),
        json!([])
    );
    assert_eq!(s.todo(&["ls", "--all", "--tag", "bug"]), json!([]));
    let t = s.todo(&["edit", key, "--body", "", "--rm-tag", "#Dev"]);
    assert_eq!(t["tags"], json!(["more"]));
    assert_eq!(t["body"], Value::Null);
    assert!(s
        .run("todo", &["ls", "--all", "--full"], 0)
        .contains("two words"));
}

#[test]
fn explicit_targets_even_inside_a_workspace() {
    let mut s = Sandbox::setup();
    let solo = s.create("solo");
    let single = s.linked("single");
    for path in ["", "dev", solo["path"].as_str().unwrap()] {
        s.cd(path);
        let msg = s.error(&["add", "ambiguous"]);
        for flag in ["--repo", "-w", "--space"] {
            assert!(msg.contains(flag), "{msg}");
        }
    }
    s.cd(single["path"].as_str().unwrap());
    for args in [
        &["add", "one"][..],
        &["ls"],
        &["ready"],
        &["move", "aaaaaa"],
        &["import", "file"],
    ] {
        assert!(s.error(args).contains("--repo"));
    }
    let a = s.todo(&["add", "one", "--repo", "dev-harness", "--space", "dev"]);
    assert_eq!(a["repo_name"], "dev-harness");
    let b = s.todo(&["add", "two", "--workspace"]);
    assert_eq!(b["workspace"], id(&single));
    let c = s.todo(&["add", "three", "--workspace", "solo"]);
    assert_eq!(c["workspace"], id(&solo));
    s.todo(&["add", "four", "--space", "dev"]);
    assert_eq!(s.titles(&["ls", "-w"]), ["two"]);
    assert_eq!(
        s.titles(&["ls", "--space", "dev", "--only-space"]),
        ["four"]
    );
    assert_eq!(s.titles(&["ls", "--repo", "dev-harness"]), ["one"]);
    assert_eq!(
        s.titles(&["ls", "--repo", "dev-harness", "--only-repo"]),
        ["one"]
    );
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
    s.error(&["add", "archived", "--workspace", "single"]);
    s.error(&["add", "archived"]);
}

#[test]
fn cross_space_edges_reject_cycles_and_reactivate_after_reopen() {
    let s = Sandbox::setup();
    let a = s.todo(&["add", "first", "--space", "dev"]);
    let b = s.todo(&[
        "add",
        "second",
        "--space",
        "alt",
        "--after",
        id(&a),
        "--after",
        id(&a),
    ]);
    assert_eq!(b["blocked_by"], json!([id(&a)]));
    let c = s.todo(&["add", "third", "--space", "dev"]);
    for _ in 0..2 {
        let blocked = s.todo(&["block", id(&c), id(&b), id(&a), id(&b)]);
        assert_eq!(blocked["state"], "blocked");
        assert_eq!(blocked["unmet_blockers"], json!([id(&b), id(&a)]));
    }
    assert_eq!(s.titles(&["ready", "--all"]), ["first"]);
    assert_eq!(s.titles(&["ls", "--all", "--blocked"]), ["second", "third"]);
    assert!(s
        .run("todo", &["ls", "--all"], 0)
        .contains(&format!("[after:{}]", id(&a))));
    s.error(&["block", id(&a), id(&a)]);
    assert!(s.error(&["block", id(&a), id(&c)]).contains("cycle"));
    s.todo(&["unblock", id(&c), id(&a)]);
    s.error(&["unblock", id(&c), id(&a)]);
    s.error(&["block", id(&a), id(&c)]);
    s.todo(&["block", id(&c), id(&a)]);
    let result = s.todo(&["done", id(&a)]);
    assert_eq!(result["blocks"], json!([id(&b), id(&c)]));
    assert_eq!(s.todo(&["done", id(&a)]), result);
    assert_eq!(s.titles(&["ls", "--all", "--done"]), ["first"]);
    assert_eq!(
        s.todo(&["show", id(&c)])["blocked_by"],
        json!([id(&b), id(&a)])
    );
    assert_eq!(s.titles(&["ready", "--all"]), ["second"]);
    s.error(&["edit", id(&a), "--title", "no", "--add-tag", "no"]);
    s.todo(&["edit", id(&a), "--add-tag", "done"]);
    s.error(&["block", id(&a), id(&c)]);
    let reopened = s.todo(&["reopen", id(&a)]);
    assert!(reopened["notes"][0]["text"]
        .as_str()
        .unwrap()
        .starts_with("Reopened."));
    assert_eq!(s.titles(&["ready", "--all"]), ["first"]);
    s.error(&["rm", &id(&a)[..5]]);
    s.todo(&["rm", id(&a)]);
    s.error(&["show", id(&a)]);
    assert_eq!(s.titles(&["ready", "--all"]), ["second"]);
}

#[test]
fn an_opencode_claim_uses_the_commands_session_over_the_inherited_client() {
    let mut s = Sandbox::setup();
    let work = s.create("work");
    s.cd(work["path"].as_str().unwrap());
    let out = s
        .command("todo", &["add", "review", "-w", "--claim", "--json"])
        .env("CCM_SESSION_ID", "outer")
        .env("OPENCODE_SESSION_ID", "ses_review")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let item: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(item["claimed_by"]["session"], "ses_review");
    let done = s.todo(&["done", id(&item)]);
    assert_eq!(done["done_by"]["session"], "ses_review");
}

#[test]
fn claims_and_archive_groups_are_distinct() {
    let mut s = Sandbox::setup();
    let work = s.linked("work");
    let papers = s.create("papers");
    s.cd(work["path"].as_str().unwrap());
    s.error(&["add", "sessionless", "--claim", "-w"]);
    let a = s.todo(&["add", "first", "--claim", "-w", "--session", "one"]);
    let b = s.todo(&["add", "second", "--repo", "dev-harness", "--claim"]);
    assert_eq!(s.titles(&["ls", "-w"]), ["first", "second"]);
    assert_eq!(s.todo(&["claim", id(&a), "--session", "one"]), a);
    s.error(&[
        "claim",
        id(&a),
        "--workspace",
        "papers",
        "--force",
        "--session",
        "two",
    ]);
    assert!(s
        .error(&["claim", id(&a), "--session", "two"])
        .contains("--force"));
    let call = |args: &[&str]| {
        let out = s
            .command("todo", args)
            .env("CCM_SESSION_ID", " two ")
            .env("CODEX_THREAD_ID", "ignored")
            .arg("--json")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let claimed = call(&["claim", id(&a), "--force"]);
    assert_eq!(claimed["claimed_by"]["session"], "two");
    let adopted = call(&["claim", id(&b)]);
    assert_eq!(adopted["claimed_by"]["session"], "two");
    let other = call(&["claim", id(&b), "--workspace", "papers", "--force"]);
    assert_eq!(other["claimed_by"]["workspace"], id(&papers));
    assert_eq!(other["claimed_by"]["session"], Value::Null);
    let finished = call(&["done", id(&b)]);
    assert_eq!(finished["done_by"]["workspace"], id(&papers));
    assert_eq!(
        s.titles(&["ls", "--workspace", "papers", "--done"]),
        ["second"]
    );
    s.todo(&["reopen", id(&b)]);
    call(&["claim", id(&b)]);
    let refusal = s.json_result("workspace", &["archive", "work"], 1);
    let text = refusal["message"].as_str().unwrap();
    assert!(
        text.contains("IN THIS WORKSPACE")
            && text.contains("CLAIMED FROM ELSEWHERE")
            && text.contains("dev-harness")
            && text.contains("two"),
        "{text}"
    );
    assert_eq!(text.matches(id(&a)).count(), 1);
    let saved = fs::read(s.path()).unwrap();
    fs::write(s.path(), "{").unwrap();
    assert!(
        s.json_result("workspace", &["archive", "work", "--force"], 1)["message"]
            .as_str()
            .unwrap()
            .contains("todos.json")
    );
    fs::write(s.path(), saved).unwrap();
    s.workspace(&["archive", "work", "--force"]);
    assert_eq!(s.titles(&["ls", "--workspace", "work"]), ["first"]);
    assert_eq!(s.titles(&["ls", "--all", "--wip"]), Vec::<String>::new());
    s.error(&["claim", id(&b), "--workspace", "work", "--force"]);
    s.todo(&["move", id(&a), "--space", "alt"]);
    assert_eq!(s.todo(&["gc"])["cleared_claims"], json!([]));
}

#[test]
fn cli_migrates_once() {
    let s = Sandbox::setup();
    let raw = r#"{"version":1,"items":[{"id":"aabbcc","space":"dev","title":"item","kind":"feature","created_at":"2026-01-01T00:00:00Z"}]}"#;
    fs::write(s.path(), raw).unwrap();
    assert!(s.error(&["ls", "--all"]).contains("migrate-v2"));
    assert_eq!(s.todo(&["migrate-v2"])["count"], 1);
    assert_eq!(s.todo(&["show", "aabbcc"])["tags"], json!(["feature"]));
    assert_eq!(s.todo(&["migrate-v2"])["migrated"], false);
    assert_eq!(
        fs::read_to_string(s.root.join("config/todos.v1.json")).unwrap(),
        raw
    );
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
        "add", "broken", "--space", "dev", "--attach", "a.PNG", "--attach", "dev",
    ]);
    assert!(!s.path().exists() && !blob.exists());
    let a = s.todo(&[
        "add", "a", "--space", "dev", "--attach", "a.PNG", "--attach", "copy.png",
    ]);
    assert_eq!(
        a["attachments"],
        json!([{"name":name,"display_name":"a.PNG","path":blob}])
    );
    assert_eq!(fs::read(&blob).unwrap(), b"test");
    #[cfg(unix)]
    assert_eq!(s.todo(&["attach", id(&a), "link.PNG"]), a);
    let b = s.todo(&["add", "b", "--space", "dev"]);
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
    s.todo(&["done", id(&b)]);
    fs::write(dir.join("orphan"), "unused").unwrap();
    assert_eq!(s.todo(&["gc"])["deleted_attachments"], json!(["orphan"]));
    assert!(blob.exists());
    s.todo(&["detach", id(&a), &hash[..8]]);
    assert!(blob.exists());
    s.todo(&["rm", id(&b)]);
    assert!(!blob.exists());
    s.todo(&["attach", id(&a), "copy.png"]);
    s.todo(&["done", id(&a)]);
    s.todo(&["gc"]);
    assert!(blob.exists());
    s.todo(&["rm", id(&a)]);
    assert!(!blob.exists());
}

#[test]
fn legacy_import_maps_duplicates_and_drops_only_invalid_edges() {
    let s = Sandbox::setup();

    let old = s.todo(&["add", "Same   title", "--repo", "dev-harness"]);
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
    let first = s.todo(&["add", "shared", "--space", "dev"]);
    let barrier = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                barrier.wait();
                s.todo(&["add", "concurrent", "--space", "dev"]);
                s.todo(&["note", id(&first), "new", "note"]);
            });
        }
    });
    assert_eq!(s.titles(&["ls", "--all"]).len(), 9);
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
    s.todo(&["add", "same file", "--space", "dev"]);
    let before = fs::read(s.path()).unwrap();
    s.error(&["import", "config/./todos.json", "--space", "alt"]);
    assert_eq!(fs::read(s.path()).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn only_implicit_scopes_require_a_working_directory() {
    let s = Sandbox::setup();
    s.create("work");
    let task = s.todo(&["add", "survives", "--space", "dev"]);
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
    run(
        &[
            "claim",
            id(&task),
            "--workspace",
            "work",
            "--session",
            "one",
        ],
        0,
    );
    for args in [
        &["ls", "-w"][..],
        &["add", "here", "--workspace"],
        &["claim", id(&task)],
        &["add", "explicit", "--space", "dev", "--claim"],
        &["move", id(&task), "-w"],
    ] {
        let message = run(args, 1);
        assert!(
            message.contains("current folder no longer exists"),
            "{args:?}: {message}"
        );
        assert!(!message.contains("os error"), "{message}");
    }
    run(&["done", id(&task)], 0);
    assert_eq!(s.todo(&["ls", "--all"]), json!([]));
}

#[test]
fn legacy_import_rejects_centralized_copies_but_accepts_author_metadata() {
    let s = Sandbox::setup();
    s.todo(&["add", "centralized", "--space", "dev"]);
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

#[test]
fn shared_repo_names_need_space_on_every_verb_and_claims_stay_local() {
    let mut s = Sandbox::setup();
    let work = s.create("work");
    let registry = s.root.join("config/registry.json");
    let mut doc: Value = serde_json::from_slice(&fs::read(&registry).unwrap()).unwrap();
    for space in ["dev", "alt"] {
        let repo = doc["spaces"][space]["harness"].as_str().unwrap().to_owned();
        doc["repos"][repo]["aliases"] = json!(["common"]);
    }
    fs::write(registry, doc.to_string()).unwrap();
    s.cd(work["path"].as_str().unwrap());
    for args in [
        &["ls", "--repo", "common"][..],
        &["ready", "--repo", "common"],
        &["add", "x", "--repo", "common"],
    ] {
        assert!(s.error(args).contains("ambiguous repo"));
    }
    let task = s.todo(&[
        "add", "owned", "--repo", "common", "--space", "dev", "--claim",
    ]);
    assert_eq!(task["claimed_by"]["workspace"], id(&work));
    let moved = s.todo(&["move", id(&task), "--space", "alt", "--repo", "common"]);
    assert_eq!(moved["repo"], doc["spaces"]["alt"]["harness"]);
    assert!(moved["claimed_by"].is_null());
    s.error(&["claim", id(&task), "--force"]);
    assert_eq!(
        s.titles(&["ready", "--repo", "common", "--space", "alt"]),
        ["owned"]
    );
    fs::write(
        s.cwd.join("input.json"),
        r#"{"version":1,"items":[{"id":"one","kind":"bug","title":"imported"}]}"#,
    )
    .unwrap();
    let imported = s.todo(&["import", "input.json", "--space", "dev", "--repo", "common"]);
    assert_eq!(imported["added"][0]["tags"], json!(["bug"]));
    assert_eq!(
        s.titles(&["ls", "--repo", "common", "--space", "dev"]),
        ["imported"]
    );
}

#[test]
fn workspace_short_flag_only_consumes_a_reference_on_lists() {
    let mut s = Sandbox::setup();
    let work = s.create("work");
    s.create("papers");
    s.cd(work["path"].as_str().unwrap());
    let task = s.todo(&["add", "-w", "two", "words"]);
    s.todo(&["add", "elsewhere", "--workspace", "papers"]);
    for verb in ["ls", "ready"] {
        assert_eq!(s.titles(&[verb, "-w"]), ["two words"]);
        assert_eq!(s.titles(&[verb, "-w", "papers"]), ["elsewhere"]);
        s.run("todo", &[verb, "--all", "-w", "papers"], 2);
        s.run("todo", &[verb, "--repo", "dev-harness", "-w"], 2);
    }
    s.todo(&["move", "-w", id(&task)]);
    fs::write(
        s.cwd.join("input.json"),
        r#"{"version":1,"items":[{"id":"one","kind":"bug","title":"third"}]}"#,
    )
    .unwrap();
    let imported = s.todo(&["import", "-w", "input.json"]);
    assert_eq!(imported["added"][0]["workspace"], id(&work));
}

#[test]
fn workspace_add_records_the_caller_unless_claiming_for_the_destination() {
    let mut s = Sandbox::setup();
    let work = s.create("work");
    let papers = s.create("papers");
    s.cd(work["path"].as_str().unwrap());
    let add = |title: &str, flags: &[&str]| {
        let out = s
            .command("todo", &["add", title, "--workspace", "papers", "--json"])
            .env("CCM_SESSION_ID", "one")
            .args(flags)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let filed = add("x", &[]);
    assert_eq!(filed["workspace"], id(&papers));
    assert_eq!(
        filed["updated_by"],
        json!({"workspace":id(&work),"session":"one"})
    );
    let claimed = add("y", &["--claim", "--session", "two"]);
    assert_eq!(claimed["claimed_by"]["workspace"], id(&papers));
    assert_eq!(claimed["claimed_by"]["session"], "two");
    assert_eq!(
        claimed["updated_by"],
        json!({"workspace":id(&papers),"session":"two"})
    );
}

#[test]
fn nested_todos_show_direct_relations_and_move_as_a_unit() {
    let s = Sandbox::setup();
    let w = s.create("work");
    let root = s.todo(&["add", "Release", "--workspace", "work"]);
    let branch = s.todo(&[
        "add",
        "Prepare",
        "build",
        "--parent",
        &id(&root)[..4],
        "--claim",
        "--session",
        "ci",
    ]);
    assert_eq!(branch["parent"], id(&root));
    assert_eq!(branch["claimed_by"]["workspace"], id(&w));
    let first = s.todo(&["add", "Compile", "--parent", id(&branch)]);
    let last = s.todo(&[
        "add",
        "Test",
        "--parent",
        id(&branch),
        "--workspace",
        "work",
    ]);
    for args in [
        &["--space", "dev"][..],
        &["--repo", "dev-harness"],
        &["--space", "alt"],
    ] {
        let mut add = vec!["add", "Conflict", "--parent", id(&branch)];
        add.extend(args);
        assert!(s.error(&add).contains("--parent"));
    }
    let usage = s.run("todo", &["reparent", "--help"], 0);
    assert!(
        usage.contains("<REF> (<PARENT-REF> | --root)"),
        "show the moved todo before its destination: {usage}"
    );
    s.run("todo", &["reparent", id(&branch)], 2);
    s.run("todo", &["reparent", id(&branch), id(&root), "--root"], 2);
    for parent in [&root, &last] {
        assert!(s
            .error(&["reparent", id(&root), id(parent)])
            .contains("cycle"));
    }
    s.todo(&["block", id(&branch), id(&last)]);
    s.todo(&["done", id(&first)]);
    s.todo(&["done", id(&branch)]);
    let open = s.todo(&["ls", "--workspace", "work"]);
    assert_eq!(open[0]["children"], json!([id(&branch)]));
    assert_eq!(open[1]["parent"], id(&branch));
    assert_eq!(open[1]["state"], "ready");
    assert!(s
        .run("todo", &["ls", "--all"], 0)
        .contains(&format!("[under:{}]", id(&branch))));
    let show = s.run("todo", &["show", id(&branch)], 0);
    assert!(
        show.contains(&format!("Parent: [{}] Release", id(&root))),
        "{show}"
    );
    assert!(
        show.contains(&format!(
            "Sub-todos:\n  [{}] [done] Compile\n  [{}] [open] Test",
            id(&first),
            id(&last)
        )),
        "{show}"
    );
    let err = s.error(&["rm", id(&branch)]);
    assert!(err.contains(id(&first)) && err.contains(id(&last)));
    s.todo(&["reopen", id(&first)]);
    let target = s.todo(&["add", "Package", "--space", "alt"]);
    s.todo(&[
        "reparent",
        id(&branch),
        &format!("[{}]", id(&target).to_uppercase()),
    ]);
    assert_eq!(s.todo(&["show", id(&first)])["space"], "alt");
    let moved = s.todo(&["move", id(&branch), "--repo", "dev-harness"]);
    assert!(moved["parent"].is_null());
    assert_eq!(moved["children"], json!([id(&first), id(&last)]));
    assert_eq!(moved["blocked_by"], json!([id(&last)]));
    assert_eq!(s.todo(&["show", id(&last)])["repo"], moved["repo"]);
    for (child, flag) in [(&first, "--root"), (&last, "--none")] {
        let detached = s.todo(&["reparent", id(child), flag]);
        assert!(detached["parent"].is_null());
        assert_eq!(detached["repo"], moved["repo"]);
    }
    s.todo(&["rm", id(&branch)]);
    assert!(s.todo(&["show", id(&root)])["children"]
        .as_array()
        .unwrap()
        .is_empty());
}
