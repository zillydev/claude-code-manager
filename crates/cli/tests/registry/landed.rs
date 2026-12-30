use super::*;

const LAND: [&str; 5] = ["repo", "land", "topic", "-m", "ship"];

impl Sandbox {
    /// The id of the repo `name`, registered if it was not yet.
    fn repo_id(&self, name: &str) -> String {
        self.ok(&["repo", "unarchive", name]);
        let reg = self.registry();
        let repos = reg["repos"].as_object().unwrap();
        repos.iter().find(|(_, r)| r["name"] == name).unwrap().0.clone()
    }
    fn stored(&self, id: &str) -> Value {
        self.registry()["workspaces"][id].clone()
    }
    /// The folders `id` lists worktrees at, and the repos it landed.
    fn held(&self, id: &str) -> (Vec<String>, Vec<String>) {
        let w = self.stored(id);
        let texts = |v: &Value, key: Option<&str>| -> Vec<String> {
            let of = |v: &Value| key.map_or(v, |k| &v[k]).as_str().unwrap().to_owned();
            v.as_array().into_iter().flatten().map(of).collect()
        };
        (texts(&w["repos"], Some("dir")), texts(&w["landed_repos"], None))
    }
    fn edit(&self, id: &str, change: impl FnOnce(&mut Value)) {
        let mut reg = self.registry();
        change(&mut reg["workspaces"][id]);
        fs::write(self.root.join("config/registry.json"), reg.to_string()).unwrap();
    }
    fn id(&self) -> String {
        self.cwd.file_name().unwrap().to_str().unwrap().to_owned()
    }
}

fn link(repo: &str, dir: &str) -> Value {
    json!({"repo": repo, "dir": dir, "branch": null})
}

#[test]
fn a_landed_repo_still_finds_the_workspace_and_its_sessions() {
    let s = Sandbox::repos();
    let (id, app) = (s.id(), s.repo_id("app"));
    let session = s.transcript("logs", &s.cwd, 1);
    for _ in 0..2 {
        let work = s.open("topic");
        s.commit(&work, "file", &format!("{:?}", std::time::Instant::now()));
        s.ok(&LAND);
        assert_eq!(s.held(&id), (vec![], vec![app.clone()]), "once, however often it lands");
    }
    assert_eq!(s.selected(&["--repo", "app"]), [session]);
    for args in [
        &["workspace", "ls", "--repo", "app"][..],
        &["workspace", "ls", "app"],
    ] {
        let rows = s.ok(args);
        assert_eq!(rows[0]["id"], json!(id), "{args:?}: {rows}");
        assert_eq!(rows[0]["repo_names"], json!(["app"]));
    }
    assert!(s.run(&["workspace", "get"], 0).contains("Repos   app\n"));
    assert_eq!(s.ok(&["repo", "ls", "app"])["repos"][0]["open"], false);
    assert_eq!(s.ok(&["todo", "add", "seen", "--repo", "app"])["repo"], json!(app));
}

#[test]
fn removing_a_worktree_lands_nothing_and_neither_does_the_knowledge_base() {
    let s = Sandbox::repos();
    s.open("topic");
    s.ok(&["repo", "rm", "topic"]);
    s.ok(&["repo", "add", "kb"]);
    s.ok(&["repo", "rm", "kb"]);
    assert_eq!(s.held(&s.id()), (vec![], vec![]));
    assert!(s.stored(&s.id())["landed_repos"].is_null(), "none is not written");
}

#[test]
fn archive_records_only_worktrees_a_branch_can_restore() {
    let s = Sandbox::repos();
    let (id, app, kit) = (s.id(), s.repo_id("app"), s.repo_id("kit"));
    let kb = s.registry()["spaces"]["dev"]["kb"].as_str().unwrap().to_owned();
    s.open("kept");
    let detached = s.open("detached");
    s.git(&detached, &["checkout", "-q", "--detach"]);
    s.edit(&id, |w| {
        let repos = w["repos"].as_array_mut().unwrap();
        repos.extend([link(&kit, "gone"), link(&kb, "kb")]);
    });
    s.ok(&["workspace", "archive"]);
    let w = s.stored(&id);
    assert_eq!(
        w["repos"],
        json!([{"repo": app, "dir": "kept", "branch": format!("{id}-kept")}])
    );
    let (_, mut landed) = s.held(&id);
    landed.sort_unstable();
    let mut done = [app, kit];
    done.sort_unstable();
    assert_eq!(landed, done, "the knowledge base aside");
    s.ok(&["workspace", "archive"]);
    assert_eq!(s.stored(&id), w, "a retry changes nothing");
}

#[test]
fn unarchive_lists_only_the_worktrees_it_reopened() {
    let s = Sandbox::repos();
    let (id, app, kit) = (s.id(), s.repo_id("app"), s.repo_id("kit"));
    for dir in ["open", "taken"] {
        let work = s.open(dir);
        s.git(&work, &["branch", "-m", dir]);
        s.commit(&work, dir, dir);
    }
    let main = s.main("app");
    s.ok(&["workspace", "archive"]);
    s.git(&main, &["switch", "-q", "taken"]);
    s.edit(&id, |w| w["repos"].as_array_mut().unwrap().push(link(&kit, "legacy")));
    let restored = s.ok(&["workspace", "unarchive", &id]);
    let warnings = restored["warnings"].as_array().unwrap();
    assert!(
        warnings.len() == 1 && warnings[0].as_str().unwrap().contains("ccm repo add app --as 'taken' --branch 'taken'"),
        "{restored}"
    );
    assert_eq!(restored["repos"], json!([link(&app, "open")]));
    assert_eq!(s.held(&id), (vec!["open".into()], vec![kit.clone()]));

    // With no branch left to reopen, its repo stays only as landed.
    s.git(&main, &["switch", "-q", "main"]);
    s.ok(&["workspace", "archive"]);
    s.git(&main, &["branch", "-D", "open"]);
    s.ok(&["workspace", "unarchive", &id]);
    assert_eq!(s.held(&id), (vec![], vec![kit, app]));
}

#[test]
fn a_restore_that_failed_half_way_keeps_every_worktree_for_the_retry() {
    let s = Sandbox::repos();
    let (id, app) = (s.id(), s.repo_id("app"));
    for dir in ["first", "gone", "second"] {
        let work = s.open(dir);
        s.git(&work, &["branch", "-m", dir]);
        s.commit(&work, dir, dir);
    }
    let main = s.main("app");
    let (first, second) = (s.cwd.join("worktrees/first"), s.cwd.join("worktrees/second"));
    s.ok(&["workspace", "archive"]);
    s.git(&main, &["branch", "-D", "gone"]);
    let git = s.root.join("git");
    let refuse = r#"case " $* " in *" worktree move "*"/worktrees/second "*) echo busy >&2; exit 1;; esac
exec /usr/bin/git "$@""#;
    executable(&git, refuse);
    let error = s.error(&["workspace", "unarchive", &id]);
    assert!(error.contains("retry") && error.contains("second"), "{error}");
    assert!(first.is_dir() && !second.exists());
    let all = ["first", "gone", "second"].map(str::to_owned);
    let (mut dirs, landed) = s.held(&id);
    dirs.sort_unstable();
    assert_eq!((dirs, landed), (all.to_vec(), vec![]), "none is settled yet");

    // Neither check takes the entries the retry needs for stale ones.
    let before = s.registry();
    let report = s.error(&["space", "doctor"]);
    assert!(report.contains("unfinished restore") && !report.contains("gone from disk"), "{report}");
    assert!(s.error(&["space", "sync"]).contains("workspace unarchive"));
    assert_eq!(s.registry(), before);

    // A worktree the first try opened stays, whatever branch it is on by now.
    s.git(&first, &["switch", "-q", "-c", "moved-on"]);
    fs::remove_file(git).unwrap();
    s.ok(&["workspace", "unarchive", &id]);
    let (mut dirs, landed) = s.held(&id);
    dirs.sort_unstable();
    assert_eq!((dirs, landed), (vec!["first".into(), "second".into()], vec![app]));
    assert_eq!(s.git(&first, &["branch", "--show-current"]), "moved-on");
    assert_eq!(s.git(&second, &["branch", "--show-current"]), "second");
    assert!(!s.root.join(format!("dev/w/{id}.restore.json")).exists());
}

#[test]
fn doctor_reports_stale_worktrees_and_sync_keeps_their_repos_as_landed() {
    let mut s = Sandbox::repos();
    let (app, kit) = (s.repo_id("app"), s.repo_id("kit"));
    let kb = s.registry()["spaces"]["dev"]["kb"].as_str().unwrap().to_owned();
    let archived = s.id();
    s.ok(&["workspace", "archive"]);
    s.new_work();
    let active = s.id();
    s.open("open");
    s.ok(&["space", "sync"]);
    let healthy = fs::read(s.root.join("config/registry.json")).unwrap();
    // The fixture's harness and knowledge base give doctor other things to say.
    let quiet = |s: &Sandbox| !s.error(&["space", "doctor"]).contains("lists worktrees");
    assert!(quiet(&s));
    let modified = |s: &Sandbox| {
        let file = s.root.join("config/registry.json");
        fs::metadata(file).unwrap().modified().unwrap()
    };
    let written = modified(&s);
    s.ok(&["space", "sync"]);
    assert_eq!(modified(&s), written, "nothing to move writes nothing");
    assert_eq!(fs::read(s.root.join("config/registry.json")).unwrap(), healthy);

    s.edit(&active, |w| {
        let repos = w["repos"].as_array_mut().unwrap();
        repos.extend([link(&app, "one"), link(&app, "two"), link(&kb, "kb")]);
    });
    s.edit(&archived, |w| {
        w["repos"] = json!([
            link(&kit, "old"),
            {"repo": app, "dir": "restorable", "branch": "topic"}
        ]);
    });
    let report = s.error(&["space", "doctor"]);
    for line in [
        format!("workspace {active} lists worktrees that are gone from disk: one, two, kb. Run ccm space sync dev"),
        format!("workspace {archived} lists worktrees with no branch to restore: old. Run ccm space sync dev"),
    ] {
        assert!(report.contains(&line), "{line}\n{report}");
    }
    s.ok(&["space", "sync", "dev"]);
    assert_eq!(s.held(&active), (vec!["open".into()], vec![app]));
    assert_eq!(s.held(&archived), (vec!["restorable".into()], vec![kit]));
    assert!(quiet(&s));

    // A missing workspace folder says nothing about its worktrees.
    let away = s.root.join("away");
    fs::rename(&s.cwd, &away).unwrap();
    let cwd = std::mem::replace(&mut s.cwd, s.root.clone());
    s.cli().args(["space", "sync"]).output().unwrap();
    assert_eq!(s.held(&active).0, ["open"]);
    fs::rename(away, cwd).unwrap();
}

#[test]
fn sync_leaves_a_workspace_it_cannot_look_into_as_it_is() {
    for case in ["missing", "redirected", "dangling"] {
        let mut s = Sandbox::repos();
        let (id, app) = (s.id(), s.repo_id("app"));
        let away = s.root.join("away");
        let worktrees = s.cwd.join("worktrees");
        if case == "missing" {
            s.ok(&["workspace", "archive"]);
            s.edit(&id, |w| w["repos"] = json!([link(&app, "old")]));
            fs::rename(&s.cwd, &away).unwrap();
            s.cwd = s.root.clone();
        } else {
            s.open("topic");
            fs::rename(&worktrees, &away).unwrap();
            let to = if case == "dangling" { "nowhere" } else { "empty" };
            fs::create_dir(s.root.join("empty")).unwrap();
            std::os::unix::fs::symlink(s.root.join(to), &worktrees).unwrap();
        }
        let file = s.root.join("config/registry.json");
        let before = fs::read(&file).unwrap();
        let out = s.cli().args(["space", "sync", "dev"]).output().unwrap();
        assert_eq!(out.status.success(), case != "redirected", "{case}: {out:?}");
        assert_eq!(fs::read(&file).unwrap(), before, "{case}");
        let report = s.cli().args(["space", "doctor"]).current_dir(&s.root).output().unwrap();
        let report = String::from_utf8(report.stderr).unwrap();
        assert!(!report.contains("lists worktrees"), "{case}: {report}");
        let why = if case == "missing" { "missing workspace" } else { "redirected" };
        assert!(report.contains(why), "{case}: {report}");
    }
}

#[test]
fn a_repo_whose_vacant_entry_is_reused_stays_landed() {
    let s = Sandbox::repos();
    let (id, kit) = (s.id(), s.repo_id("kit"));
    let kb = s.registry()["spaces"]["dev"]["kb"].as_str().unwrap().to_owned();
    s.edit(&id, |w| w["repos"] = json!([link(&kit, "topic"), link(&kb, "notes")]));
    s.open("topic");
    s.open("notes");
    for dir in ["topic", "notes"] {
        s.ok(&["repo", "rm", dir]);
    }
    assert_eq!(s.held(&id), (vec![], vec![kit]), "neither the new repo nor the knowledge base");
    assert_eq!(s.ok(&["workspace", "ls", "--repo", "kit"])[0]["id"], json!(id));
}

#[test]
fn archive_keeps_a_repo_whose_entry_another_repos_worktree_replaced() {
    let s = Sandbox::repos();
    let (id, app, kit) = (s.id(), s.repo_id("app"), s.repo_id("kit"));
    s.open("topic");
    s.edit(&id, |w| w["repos"] = json!([link(&kit, "topic")]));
    s.ok(&["workspace", "archive"]);
    assert_eq!(s.stored(&id)["repos"][0]["repo"], json!(app));
    assert_eq!(s.held(&id), (vec!["topic".into()], vec![kit]));
}

#[test]
fn an_existing_branch_opens_by_name_from_here_or_origin_and_is_listed() {
    let s = Sandbox::repos();
    let (id, app) = (s.id(), s.repo_id("app"));
    let work = s.open("made");
    s.git(&work, &["branch", "-m", "topic"]);
    s.commit(&work, "own", "mine");
    let tip = s.head(&work);
    let add = ["repo", "add", "app", "--as", "back", "--branch", "topic"];
    let error = s.error(&add);
    assert!(error.contains(work.to_str().unwrap()) && error.contains("run this command again"), "{error}");
    s.git(&work, &["push", "-q", "origin", "topic"]);
    s.ok(&["repo", "rm", "made"]);
    assert_eq!(s.held(&id), (vec![], vec![]));

    let opened = s.ok(&add);
    assert_eq!((&opened["branch"], &opened["sha"]), (&json!("topic"), &json!(tip)));
    assert_eq!(s.held(&id), (vec!["back".into()], vec![]));
    assert_eq!(s.ok(&add)["path"], opened["path"], "open already, it is only listed");
    s.ok(&["repo", "rm", "back"]);

    // Gone from the main copy, it comes from origin, and offline from what is here.
    s.git(&s.main("app"), &["branch", "-D", "topic"]);
    s.ok(&add);
    s.ok(&["repo", "rm", "back"]);
    fs::rename(s.root.join("alice/app.git"), s.root.join("offline")).unwrap();
    let offline = s.ok(&add);
    assert!(offline["warnings"][0].as_str().unwrap().contains("using local refs"), "{offline}");
    assert_eq!(s.stored(&id)["repos"], json!([link(&app, "back")]));
    let error = s.error(&["repo", "add", "app", "--as", "x", "--branch", "never"]);
    assert!(error.contains("no branch never"), "{error}");
    assert_eq!(s.held(&id).0, ["back"]);
}
