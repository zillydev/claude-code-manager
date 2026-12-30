use super::*;
use std::path::Path;
use std::process::Output;

fn executable(path: &Path, script: &str) {
    fs::write(path, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

impl Sandbox {
    fn git_out(&self, path: &Path, args: &[&str]) -> Output {
        self.command("git")
            .current_dir(path)
            .args(args)
            .output()
            .unwrap()
    }
    fn git(&self, path: &Path, args: &[&str]) -> String {
        let out = self.git_out(path, args);
        assert!(out.status.success(), "{path:?} {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim_end().into()
    }
    fn remote(&self, name: &str, owner: &str, files: &[(&str, &str)]) -> String {
        let original = self.bare(name, files);
        let path = self.root.join(owner).join(format!("{name}.git"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::rename(original, &path).unwrap();
        path.display().to_string()
    }
    /// A work tree of the remote `owner/name`, on `main`, to push someone else's change from.
    fn source(&self, owner: &str, name: &str) -> PathBuf {
        let path = self.root.join(name);
        self.git(&self.root, &["clone", "-q", &format!("{owner}/{name}.git"), name]);
        self.git(&path, &["branch", "-M", "main"]);
        path
    }
    fn repos() -> Self {
        let mut s = Self::new();
        fs::write(
            s.root.join(".gitconfig"),
            "[user]\nname=test\nemail=test@example.org\n",
        )
        .unwrap();
        executable(
            &s.root.join("gh"),
            r#"set -eu
case "$*" in
 'auth token --user bob') test -z "${GH_TOKEN-}"; echo bob-token;;
 'repo list team '*) test "$GH_TOKEN" = bob-token; echo '[{"name":"teamkit","id":"teamkit"}]';;
 'auth token --user alice') test -z "${GH_TOKEN-}"; echo alice-token;;
 'repo list alice '*) test "$GH_TOKEN" = alice-token; cat "$HOME/list";;
 'repo view docs/guide '*) test "$GH_TOKEN" = alice-token; echo '{"id":"K","name":"guide"}';;
 *) exit 1;;
esac"#,
        );
        let guide = s.remote("guide", "docs", &[("note", "hello")]);
        let config = format!(
            "clone='{}/alice/{{name}}.git'\ngithub_account='alice'\nkb='{guide}'\n[kinds.sample]\ntitle='Samples'\ndefault=true\nby_repo=true",
            s.root.display()
        );
        let kit = s.remote(
            "kit",
            "alice",
            &[
                ("space.toml", &config),
                ("kinds/sample/template/notes/x", "file"),
            ],
        );
        s.remote("app", "alice", &[("file", "base\n")]);
        s.list("app");
        s.add("dev", &kit);
        s.new_work();
        s
    }
    fn new_work(&mut self) {
        self.cwd = PathBuf::from(self.run(&["workspace", "create", "--space", "dev"], 0));
    }
    fn list(&self, name: &str) {
        fs::write(
            self.root.join("list"),
            json!([{"name":name,"id":"A"},{"name":"kit","id":"H"}]).to_string(),
        )
        .unwrap();
    }
    fn main(&self, repo: &str) -> PathBuf {
        PathBuf::from(self.run(&["repo", "ls", repo, "--path"], 0))
    }
    fn open(&self, dir: &str) -> PathBuf {
        PathBuf::from(self.run(&["repo", "add", "app", "--as", dir], 0))
    }
    fn commit(&self, path: &Path, file: &str, content: &str) {
        fs::write(path.join(file), content).unwrap();
        self.git(path, &["add", "--", file]);
        self.git(path, &["commit", "-qm", "change"]);
    }
    fn head(&self, p: &Path) -> String {
        self.git(p, &["rev-parse", "HEAD"])
    }
}

#[test]
fn account_catalog_rename_alias_offline_and_archive() {
    let s = Sandbox::repos();
    let ls = s.ok(&["repo", "ls"]);
    assert_eq!(ls["offline"], Value::Null, "{ls}");
    assert_eq!(ls["repos"].as_array().unwrap().len(), 3);
    let reg = s.registry();
    for (key, expected) in [("harness", "H"), ("kb", "K")] {
        assert_eq!(
            reg["repos"][reg["spaces"]["dev"][key].as_str().unwrap()]["github_id"],
            expected
        );
    }
    assert!(s
        .error(&["repo", "ls", "app", "--path"])
        .contains("no main copy"));
    assert!(s.error(&["repo", "add", "apx"]).contains("app"));
    let w = s.ok(&["repo", "add", "app"]);
    assert_eq!(w["branch"], s.cwd.file_name().unwrap().to_str().unwrap());
    assert!(s.error(&["repo", "add", "app"]).contains("--as"));
    let main = s.main("app");
    let second = s.open("extra");
    assert_eq!(
        s.git(&second, &["branch", "--show-current"]),
        format!("{}-extra", w["branch"].as_str().unwrap())
    );
    assert_eq!(s.ok(&["repo", "ls", "app"])["repos"][0]["open"], true);
    s.ok(&["repo", "rm", "extra"]);
    assert!(!second.exists());
    s.list("renamed");
    assert_eq!(s.main("renamed"), main);
    let r = &s.registry()["repos"][w["repo"].as_str().unwrap()];
    assert_eq!(r["aliases"], json!(["app"]));
    assert_eq!(s.main(w["repo"].as_str().unwrap()), main);
    for args in [
        &["repo", "ls", "pp", "--path"][..],
        &["repo", "archive", "pp"],
        &["repo", "unarchive", "renam"],
        &["repo", "add", "pp"],
        &["repo", "read", "renam"],
        &["todo", "ls", "--repo", "pp"],
        &["todo", "add", "example", "--repo", "renam"],
    ] {
        let error = s.error(args);
        assert!(
            error.contains("renamed") && error.contains("app"),
            "{args:?}: {error}"
        );
    }
    assert!(r["url"].as_str().unwrap().ends_with("/renamed.git"));
    fs::remove_file(s.root.join("list")).unwrap();
    assert!(s.ok(&["repo", "ls"])["offline"].is_string());
    assert_eq!(s.ok(&["repo", "ls", "app", "--path"]), json!(main));
    s.ok(&["todo", "add", "open", "--repo", "app"]);
    s.ok(&["repo", "archive", "app"]);
    assert!(s
        .error(&["repo", "add", "app", "--as", "extra"])
        .contains("ccm repo unarchive"));
    assert!(main.exists());
    s.ok(&["repo", "unarchive", "app"]);
    fs::rename(s.root.join("alice/app.git"), s.root.join("offline")).unwrap();
    assert!(s
        .error(&["repo", "add", "app", "--as", "extra"])
        .contains("fetch"));
}

#[test]
fn a_link_asks_github_only_for_a_repo_not_registered_yet() {
    let s = Sandbox::repos();
    let id = s.cwd.file_name().unwrap().to_str().unwrap();
    s.ok(&["repo", "archive", "app"]);
    s.ok(&["repo", "unarchive", "app"]);
    s.list("renamed");
    s.ok(&["repo", "ls"]);
    let stub = fs::read_to_string(s.root.join("gh")).unwrap();
    let logged = stub.replacen('\n', "\necho \"$*\" >> \"$HOME/gh-calls\"\n", 1);
    fs::write(s.root.join("gh"), logged).unwrap();
    let calls = || fs::read_to_string(s.root.join("gh-calls")).unwrap_or_default();

    let before = s.registry()["repos"].clone();
    for query in ["renamed", "APP", "kit"] {
        let linked = s.ok(&["workspace", "link", query])["linked_repo"].clone();
        let name = before[linked.as_str().unwrap()]["name"].as_str().unwrap();
        assert_eq!(name, if query == "kit" { "kit" } else { "renamed" });
    }
    assert!(s
        .error(&["workspace", "link", "guide"])
        .contains("knowledge base"));
    assert_eq!((calls().as_str(), &s.registry()["repos"]), ("", &before));

    s.list("fresh");
    let list = fs::read_to_string(s.root.join("list"))
        .unwrap()
        .replace("\"A\"", "\"F\"");
    fs::write(s.root.join("list"), list).unwrap();
    let fresh = s.ok(&["workspace", "link", "fresh"])["linked_repo"].clone();
    assert!(calls().contains("repo list alice"), "{}", calls());
    let reg = s.registry();
    let fresh = fresh.as_str().unwrap();
    assert_eq!(reg["repos"][fresh]["github_id"], "F");
    assert_eq!(reg["workspaces"][id]["linked_repo"], fresh);
    assert!(
        !s.root.join("dev/repos").join(fresh).exists(),
        "nothing is cloned"
    );
    let miss = s.error(&["workspace", "link", "frsh"]);
    assert!(
        miss.contains("Closest matches") && miss.contains("fresh"),
        "{miss}"
    );
}

#[test]
fn reads_are_detached_stable_unlinked_and_interruptible() {
    let s = Sandbox::repos();
    let path = PathBuf::from(s.run(&["repo", "read", "app"], 0));
    assert_eq!(s.git(&path, &["branch", "--show-current"]), "");
    assert_eq!(s.ok(&["workspace", "get"])["repos"], json!([]));
    assert_eq!(
        s.run(&["repo", "read", "app"], 0),
        path.display().to_string()
    );
    let source = s.source("alice", "app");
    s.commit(&source, "file", "new");
    s.git(
        &source,
        &[
            "push",
            s.root.join("alice/app.git").to_str().unwrap(),
            "main",
        ],
    );
    let next = PathBuf::from(s.run(&["repo", "read", "app"], 0));
    assert_ne!(path, next);
    assert_eq!(fs::read_to_string(path.join("file")).unwrap(), "base\n");
    fs::write(path.join("local"), "save").unwrap();
    assert!(s
        .error(&["workspace", "archive", "--force"])
        .contains("uncommitted"));
    fs::remove_file(path.join("local")).unwrap();
    s.commit(&path, "other", "unique");
    assert!(s
        .error(&["workspace", "archive", "--force"])
        .contains("unreferenced"));
    s.git(&path, &["branch", "saved"]);
    s.ok(&["workspace", "archive"]);
    assert!(!next.exists() && !path.exists());
}

#[test]
fn archive_checks_copies_before_todos_and_retries_then_restores_renamed_and_handmade() {
    let s = Sandbox::repos();
    let path = s.open("one");
    let main = s.main("app");
    s.git(&path, &["branch", "-m", "topic"]);
    s.commit(&path, "extra", "data");
    let hand = s.cwd.join("worktrees/manual");
    s.git(
        &main,
        &["worktree", "add", "-b", "manual", hand.to_str().unwrap()],
    );
    let todo = s.ok(&["todo", "add", "open", "-w"]);
    let before = s.registry();
    fs::write(hand.join("dirty"), "x").unwrap();
    for args in [
        &["workspace", "archive"][..],
        &["workspace", "archive", "--force"],
        &["repo", "rm", "manual"],
    ] {
        assert!(s.error(args).contains("uncommitted"));
    }
    fs::remove_file(hand.join("dirty")).unwrap();
    assert!(s
        .error(&["workspace", "archive"])
        .contains(todo["id"].as_str().unwrap()));
    assert_eq!(before, s.registry());
    s.git(&main, &["worktree", "lock", hand.to_str().unwrap()]);
    assert!(s
        .error(&["workspace", "archive", "--force"])
        .contains("retry"));
    assert!(hand.exists() && !path.exists());
    let w = s.ok(&["workspace", "get"]);
    let id = w["id"].as_str().unwrap();
    assert!(w["archived_at"].is_string());
    s.git(&main, &["worktree", "unlock", hand.to_str().unwrap()]);
    s.ok(&["workspace", "archive"]);
    assert!(!hand.exists());
    let restored = s.ok(&["workspace", "unarchive", id]);
    assert!(restored["warnings"].is_null(), "{restored}");
    assert_eq!(s.git(&path, &["branch", "--show-current"]), "topic");
    assert_eq!(s.git(&hand, &["branch", "--show-current"]), "manual");
    assert_eq!(fs::read_to_string(path.join("extra")).unwrap(), "data");
}

#[test]
fn landing_pushes_before_running_main_hook_and_keeps_the_repo_as_landed() {
    let s = Sandbox::repos();
    let work = s.open("change");
    let main = s.main("app");
    let remote = s.root.join("alice/app.git");
    let blocked = s.git_out(&main, &["commit", "--allow-empty", "-m", "direct"]);
    assert!(!blocked.status.success(), "{blocked:?}");
    s.commit(&work, "file", "accepted");
    executable(&main.join(".git/hooks/pre-commit"), "exit 42");
    executable(
        &main.join(".git/hooks/post-merge"),
        r#"test "$(git rev-parse HEAD)" = "$(git --git-dir="$HOME/alice/app.git" rev-parse main)" && echo ok >> "$HOME/ran""#,
    );
    let result = s.ok(&["repo", "land", "change", "-m", "ship"]);
    assert_eq!(result["sha"], s.head(&main));
    assert_eq!(s.head(&main), s.head(&remote));
    assert_eq!(fs::read_to_string(s.root.join("ran")).unwrap(), "ok\n");
    assert!(!work.exists());
    let w = s.ok(&["workspace", "get"]);
    let reg = s.registry();
    let repos = reg["repos"].as_object().unwrap();
    let app = repos.iter().find(|(_, r)| r["name"] == "app").unwrap().0;
    assert_eq!(w["repos"], json!([]));
    assert_eq!(w["landed_repos"], json!([app]));
    assert_eq!(w["repo_names"], json!(["app"]));
    let found = s.ok(&["workspace", "ls", "--repo", "app"]);
    assert_eq!(found[0]["id"], w["id"], "{found}");
    assert_eq!(s.git(&main, &["branch", "--list", "*-change"]), "");
}

#[test]
fn prune_restore_and_delete_only_unused_generated_branches() {
    let s = Sandbox::repos();
    let remote = s.open("remote");
    let gone = s.open("gone");
    let kept = s.open("kept");
    let unused = s.open("unused");
    let main = s.main("app");
    let id = s.cwd.file_name().unwrap().to_str().unwrap();
    for p in [&remote, &gone] {
        s.git(p, &["push", "origin", "HEAD"]);
    }
    s.commit(&kept, "file", "unpublished");
    let kept_tip = s.head(&kept);
    s.ok(&["workspace", "archive"]);
    assert!(!unused.exists());
    for name in ["remote", "gone", "unused"] {
        assert_eq!(
            s.git(&main, &["branch", "--list", &format!("{id}-{name}")]),
            ""
        );
    }
    s.git(
        &s.root.join("alice/app.git"),
        &["branch", "-D", &format!("{id}-gone")],
    );
    let result = s.ok(&["workspace", "unarchive", id]);
    assert!(remote.is_dir() && !gone.exists() && !unused.exists());
    assert_eq!(s.head(&kept), kept_tip);
    for name in ["gone", "unused"] {
        assert!(
            result["warnings"]
                .to_string()
                .contains(&format!("ccm repo add app --as {name}")),
            "{result}"
        );
    }
    s.ok(&["workspace", "archive"]);
    fs::rename(s.root.join("alice/app.git"), s.root.join("offline")).unwrap();
    let result = s.ok(&["workspace", "unarchive", id]);
    assert!(result["warnings"]
        .to_string()
        .contains("origin could not be checked"));
    assert_eq!(s.head(&kept), kept_tip);
    assert!(remote.is_dir());
}

#[test]
fn unsafe_submodules_block_removal_even_when_ignored() {
    let s = Sandbox::repos();
    let sub = s.remote("lib", "alice", &[("inner", "base"), (".gitignore", ".env")]);
    let src = s.source("alice", "app");
    s.git(&src, &["submodule", "add", &sub, "lib"]);
    s.git(&src, &["commit", "-am", "submodule"]);
    s.git(
        &src,
        &[
            "push",
            s.root.join("alice/app.git").to_str().unwrap(),
            "main",
        ],
    );
    s.ok(&["repo", "read", "app"]);
    let work = s.open("module");
    s.git(&work, &["submodule", "update", "--init"]);
    s.git(&work, &["config", "submodule.lib.ignore", "all"]);
    let lib = work.join("lib");
    fs::write(lib.join(".env"), "local").unwrap();
    assert!(s.error(&["repo", "rm", "module"]).contains(".env"));
    fs::remove_file(lib.join(".env")).unwrap();
    fs::write(lib.join("dirty"), "data").unwrap();
    assert!(s.error(&["repo", "rm", "module"]).contains("uncommitted"));
    fs::remove_file(lib.join("dirty")).unwrap();
    s.git(&lib, &["update-index", "--skip-worktree", "inner"]);
    fs::write(lib.join("inner"), "hidden").unwrap();
    assert!(s
        .error(&["repo", "rm", "module"])
        .contains("--no-skip-worktree"));
    s.git(&lib, &["update-index", "--no-skip-worktree", "inner"]);
    s.git(&lib, &["restore", "inner"]);
    s.commit(&lib, "inner", "unpublished");
    assert!(s
        .error(&["workspace", "archive", "--force"])
        .contains("uncommitted"));
    s.git(&work, &["add", "lib"]);
    s.git(&work, &["commit", "-m", "pin unpublished"]);
    assert!(s
        .error(&["workspace", "archive", "--force"])
        .contains("submodule"));
    assert!(s.ok(&["workspace", "get"])["archived_at"].is_null());
    s.git(&lib, &["push", "origin", "HEAD:refs/heads/preserved"]);
    s.interrupt(&["workspace", "archive"], "status --ignore-submodules=all");
    let slots = fs::read_dir(s.main("app").with_added_extension("removing")).unwrap();
    let moved = slots
        .map(|e| e.unwrap().path().join("checkout/lib"))
        .find(|p| p.join("inner").is_file())
        .unwrap();
    fs::write(moved.join("late"), "work").unwrap();
    assert!(s.error(&["workspace", "archive"]).contains("lib/late"));
    fs::remove_file(moved.join("late")).unwrap();
    s.ok(&["workspace", "archive"]);
    assert!(!work.exists());
}

#[test]
fn conflict_or_push_refusal_leaves_main_and_hooks_untouched() {
    for conflict in [true, false] {
        let s = Sandbox::repos();
        let work = s.open("topic");
        let main = s.main("app");
        let before = s.head(&main);
        let origin = s.root.join("alice/app.git");
        s.commit(&work, "file", "mine");
        executable(&main.join(".git/hooks/post-merge"), "touch \"$HOME/ran\"");
        if conflict {
            let src = s.source("alice", "app");
            s.commit(&src, "file", "theirs");
            s.git(&src, &["push", origin.to_str().unwrap(), "main"]);
        } else {
            executable(&origin.join("hooks/pre-receive"), "exit 1");
        }
        let err = s.error(&["repo", "land", "topic", "-m", "change"]);
        assert!(
            err.contains(if conflict { "file" } else { "push failed" }),
            "{err}"
        );
        assert!(!s.root.join("ran").exists());
        assert_eq!(before, s.head(&main));
        assert_eq!(s.git(&main, &["status", "--porcelain"]), "");
        assert!(work.is_dir() && !main.with_added_extension("land").exists());
        assert_eq!(s.git(&main, &["worktree", "list"]).lines().count(), 2);
    }
}

#[test]
fn land_checks_ownership_kb_origin_and_both_checkouts() {
    let s = Sandbox::repos();
    let work = s.open("topic");
    let main = s.main("app");
    let land = ["repo", "land", "topic", "-m", "x"];
    for path in [&work, &main] {
        fs::write(path.join("untracked"), "work").unwrap();
        assert!(s.error(&land).contains("uncommitted"));
        fs::remove_file(path.join("untracked")).unwrap();
    }
    s.git(
        &main,
        &["commit", "--no-verify", "--allow-empty", "-m", "not pushed"],
    );
    assert!(s.error(&land).contains("origin lacks"));
    s.git(
        &main,
        &[
            "remote",
            "set-url",
            "--push",
            "origin",
            "git@github.com:team/app.git",
        ],
    );
    assert!(s.error(&land).contains("open a PR"));
    s.git(&main, &["remote", "remove", "origin"]);
    assert!(s.error(&land).contains("push to GitHub first"));
    s.ok(&["repo", "add", "guide"]);
    assert!(s
        .error(&["repo", "land", "kb", "-m", "x"])
        .contains("ccm kb land"));
    let kit = PathBuf::from(s.run(&["repo", "add", "kit"], 0));
    s.commit(&kit, "rules.md", "rules");
    assert_eq!(
        s.ok(&["repo", "land", "kit", "-m", "x"])["sync_space"],
        "dev"
    );
}

#[test]
fn existing_hooks_continue_in_linked_checkouts() {
    for custom in [false, true] {
        let s = Sandbox::repos();
        let hooks = s.root.join("custom/hooks");
        fs::create_dir_all(&hooks).unwrap();
        let mut config = fs::read_to_string(s.root.join(".gitconfig")).unwrap();
        config.push_str(&if custom {
            format!("[core]\nhooksPath={}\n", hooks.display())
        } else {
            format!("[init]\ntemplateDir={}\n", s.root.join("custom").display())
        });
        fs::write(s.root.join(".gitconfig"), config).unwrap();
        executable(&hooks.join("pre-commit"), "echo pre >> \"$HOME/log\"");
        executable(&hooks.join("post-merge"), "echo post >> \"$HOME/log\"");
        let work = s.open("topic");
        let main = s.main("app");
        assert!(!s
            .git_out(&main, &["commit", "--allow-empty", "-m", "blocked"])
            .status
            .success());
        s.commit(&work, "file", "work");
        s.ok(&["repo", "land", "topic", "-m", "land"]);
        assert_eq!(
            fs::read_to_string(s.root.join("log")).unwrap(),
            "pre\npost\n"
        );
    }
}

fn race(s: &Sandbox, w1: &Path, w2: &Path, args: &[&str]) -> [Output; 2] {
    let children = [w1, w2].map(|cwd| {
        s.cli()
            .current_dir(cwd)
            .args(args)
            .arg("--json")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    });
    children.map(|child| child.wait_with_output().unwrap())
}

#[test]
fn two_processes_share_the_first_clone_and_serialize_add_read_and_land() {
    let mut s = Sandbox::repos();
    let first = s.cwd.clone();
    s.new_work();
    let second = &s.cwd;
    for args in [&["repo", "add", "app"][..], &["repo", "read", "app"]] {
        let out = race(&s, &first, second, args);
        assert!(out.iter().all(|o| o.status.success()), "{out:?}");
    }
    let main = s.main("app");
    assert_eq!(s.git(&main, &["worktree", "list"]).lines().count(), 5);
    let out = race(&s, second, second, &["repo", "read", "app"]);
    assert_eq!(out[0].stdout, out[1].stdout);
    let out = race(&s, second, second, &["repo", "add", "app", "--as", "race"]);
    assert_eq!(
        out.iter().filter(|o| o.status.success()).count(),
        1,
        "{out:?}"
    );
    s.commit(&first.join("worktrees/app"), "one", "1");
    s.commit(&second.join("worktrees/app"), "two", "2");
    let out = race(&s, &first, second, &["repo", "land", "app", "-m", "ship"]);
    assert!(out.iter().all(|o| o.status.success()), "{out:?}");
    assert!(main.join("one").is_file() && main.join("two").is_file());
    assert_eq!(s.head(&main), s.head(&s.root.join("alice/app.git")));
}

impl Sandbox {
    fn interrupt(&self, args: &[&str], after: &str) {
        self.interrupt_with(args, after, ":", false);
    }
    /// Kills `ccm` once its git call matching `after` is done and `damage` ran.
    fn interrupt_with(&self, args: &[&str], after: &str, damage: &str, no_folder: bool) {
        use std::os::unix::process::ExitStatusExt;
        self.prepare_archive(args);
        let git = self.root.join("git");
        executable(
            &git,
            &format!(
                r#"set -eu
/usr/bin/git "$@"
if [ "$PPID" = "$CCM_TEST_PID" ]; then
    case " $* " in
        *" $CCM_TEST_AFTER "*) {damage}
            kill -KILL "$CCM_TEST_PID";;
    esac
fi"#
            ),
        );
        let output = self
            .command("/bin/sh")
            .args(["-c", r#"export CCM_TEST_PID=$$; exec "$@""#, "interrupt"])
            .arg(env!("CARGO_BIN_EXE_ccm"))
            .args(args)
            .env("CCM_TEST_AFTER", after)
            .env("CCM_TEST_NO_FOLDER", if no_folder { "1" } else { "" })
            .output()
            .unwrap();
        fs::remove_file(git).unwrap();
        assert_eq!(output.status.signal(), Some(libc::SIGKILL), "{output:?}");
    }
}

#[test]
fn interrupted_operations_resume_from_git_and_the_saved_plan() {
    let s = Sandbox::repos();
    let id = s.cwd.file_name().unwrap().to_str().unwrap();
    s.interrupt(&["repo", "read", "app"], "worktree add --detach");
    assert_eq!(fs::read_dir(s.cwd.join("read")).unwrap().count(), 0);
    let path = PathBuf::from(s.run(&["repo", "read", "app"], 0));
    assert!(path.join("file").is_file());
    let main = s.main("app");
    s.open("disposable");
    s.interrupt(&["repo", "rm", "disposable"], "show-ref --verify");
    s.ok(&["repo", "rm", "disposable"]);
    assert!(s
        .git(&main, &["branch", "--list", "*-disposable"])
        .is_empty());
    let work = s.open("change");
    s.commit(&work, "edit", "unique");
    let before = s.head(&main);
    let land = ["repo", "land", "change", "-m", "land"];
    s.interrupt(&land, "push origin");
    let accepted = s.head(&s.root.join("alice/app.git"));
    assert_eq!(s.head(&main), before);
    assert_ne!(accepted, before);
    assert!(s
        .error(&["workspace", "archive", "--force"])
        .contains("repo land"));
    assert_eq!(s.ok(&land)["sha"], accepted);
    assert_eq!(s.head(&main), accepted);
    assert!(!work.exists());
    let other = s.open("hand");
    s.git(&other, &["branch", "-m", "renamed"]);
    s.open("temporary");
    s.interrupt(&["workspace", "archive"], "show-ref --verify");
    s.ok(&["workspace", "archive"]);
    assert!(s
        .git(&main, &["branch", "--list", "*-temporary"])
        .is_empty());
    s.interrupt(&["workspace", "unarchive", id], "fetch --prune");
    s.ok(&["workspace", "unarchive", id]);
    assert_eq!(s.git(&other, &["branch", "--show-current"]), "renamed");
}

#[test]
fn space_picks_its_account_even_inside_another_checkout() {
    let mut s = Sandbox::repos();
    s.cwd = s.root.clone();
    let config = format!(
        "clone='{}/team/{{name}}.git'\ngithub_account='bob'\n[kinds.sample]\ntitle='Samples'\ndefault=true\nby_repo=true",
        s.root.display()
    );
    let harness = s.remote(
        "teamkit",
        "team",
        &[("space.toml", &config), ("kinds/sample/template/a", "file")],
    );
    let team = s.add("team-space", &harness);
    s.cwd = s
        .root
        .join("team-space/repos")
        .join(team["harness"].as_str().unwrap());
    for (cwd, id) in [(s.cwd.clone(), "teamkit"), (s.root.join("dev"), "A")] {
        let out = s
            .cli()
            .env("GH_TOKEN", "wrong")
            .env("GITHUB_TOKEN", "wrong")
            .current_dir(cwd)
            .args(["repo", "ls", "--json"])
            .output()
            .unwrap();
        let listing: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(listing["repos"][0]["github_id"], id, "{listing}");
    }
}

#[path = "repo_safety.rs"]
mod safety;

#[path = "delivery_lifecycle.rs"]
mod delivery_lifecycle;

#[path = "knowledge.rs"]
mod knowledge;

#[path = "boundaries.rs"]
mod boundaries;

#[path = "finding.rs"]
mod finding;

#[path = "landed.rs"]
mod landed;

#[path = "recovery.rs"]
mod recovery;

#[path = "removals.rs"]
mod removals;

#[path = "minimal_sync.rs"]
mod minimal_sync;
