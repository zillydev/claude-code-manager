use super::*;

const PLAIN: &str = "clone='owner/{name}'\ngithub_account='tester'";
const TYPED: &str = "clone='owner/{name}'\ngithub_account='tester'\n[kinds.zed]\ntitle='Zeds'\nby_repo=true\n[kinds.alpha]\ntitle='Alphas'\ndefault=true";

/// Space `dev` and the main copy of its harness, `kit`.
fn space(files: &[(&str, &str)]) -> (Sandbox, PathBuf) {
    let mut s = Sandbox::new();
    let files = [&[("rules.md", "shared guidance")], files].concat();
    let kit = s.bare("kit", &files);
    s.add("dev", &kit);
    s.cwd = s.root.join("dev");
    let harness = s.registry()["spaces"]["dev"]["harness"].clone();
    let main = s.root.join("dev/repos").join(harness.as_str().unwrap());
    (s, main)
}

fn plain() -> Sandbox {
    space(&[("space.toml", PLAIN)]).0
}

fn legacy() -> (Sandbox, PathBuf) {
    space(&[
        ("space.toml", TYPED),
        ("kinds/alpha/template/AGENTS.md", "# {{NAME}}\n## Answer\n"),
        ("kinds/alpha/rules.md", "alpha guidance"),
        ("automation-kind", "gone\n"),
    ])
}

fn path(row: &Value) -> PathBuf {
    PathBuf::from(row["path"].as_str().unwrap())
}

/// What `client`'s startup hook tells a session for `event`.
fn told(s: &Sandbox, client: &str, event: Value) -> Option<String> {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = s
        .cli()
        .args(["hook", "session-start", client])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(event.to_string().as_bytes()).unwrap();
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let reply: Value = serde_json::from_slice(&out.stdout).ok()?;
    let text = match client {
        "agy" => &reply["injectSteps"][0]["systemMessage"]["systemMessage"],
        _ => &reply["hookSpecificOutput"]["additionalContext"],
    };
    Some(text.as_str().unwrap().into())
}

#[test]
fn a_workspace_made_in_a_repo_stays_linked_to_it() {
    let mut s = plain();
    let create = |args: &[&str]| s.ok(&[&["workspace", "create", "--repo", "kit"], args].concat());
    let kit = s.registry()["spaces"]["dev"]["harness"].clone();
    let row = create(&["--name", "Topic", "--alias", "work"]);
    assert_eq!(
        (&row["name"], &row["aliases"], &row["linked_repo"]),
        (&json!("Topic"), &json!(["work"]), &kit)
    );
    assert_eq!(row["repos"][0]["repo"], kit);
    assert!(row.get("kind").is_none(), "{row}");
    assert!(path(&row).join("worktrees/kit/space.toml").is_file());
    assert_eq!(s.ok(&["workspace", "create"])["linked_repo"], Value::Null);

    // A duplicate label is refused before any workspace or checkout is made.
    let made = || fs::read_dir(s.root.join("dev/w")).unwrap().count();
    let before = made();
    let taken = s.error(&["workspace", "create", "--repo", "kit", "--name", "WORK"]);
    assert!(taken.contains("already in use"), "{taken}");
    assert_eq!(made(), before);

    // Neither closing its worktree nor opening it again moves the link.
    s.cwd = path(&row);
    let linked = || s.ok(&["workspace", "get"])["linked_repo"].clone();
    s.ok(&["repo", "rm", "kit"]);
    assert_eq!(linked(), kit);
    s.ok(&["workspace", "unlink"]);
    s.ok(&["repo", "add", "kit"]);
    assert_eq!(linked(), Value::Null);
}

#[test]
fn link_and_unlink_take_a_reference_or_the_workspace_they_run_in() {
    let mut s = plain();
    let kit = s.registry()["spaces"]["dev"]["harness"].clone();
    let row = s.ok(&["workspace", "create", "--name", "Topic"]);
    let id = row["id"].as_str().unwrap();
    let get = |s: &Sandbox| s.run(&["workspace", "get", id], 0);
    assert!(get(&s).contains("\nLinked  -\nRepos   -\n"), "{}", get(&s));
    assert!(!get(&s).contains("Type"), "{}", get(&s));

    let linked = s.ok(&["workspace", "link", "kit", "topic"]);
    assert_eq!((&linked["id"], &linked["linked_repo"]), (&row["id"], &kit));
    assert!(
        get(&s).contains("\nLinked  kit\nRepos   -\n"),
        "{}",
        get(&s)
    );
    let shown = s.ok(&["workspace", "get", id]);
    assert_eq!(
        (&shown["linked_repo"], &shown["linked_repo_name"]),
        (&kit, &json!("kit"))
    );
    for find in [&["--repo", "kit"][..], &["ki"]] {
        let found = s.ok(&[&["workspace", "ls"], find].concat());
        assert_eq!(found, json!([shown]), "{find:?}");
    }
    let table = s.run(&["workspace", "ls"], 0);
    let columns: Vec<_> = table.lines().next().unwrap().split_whitespace().collect();
    assert_eq!(columns, ["NAME", "REPOS", "SESSIONS", "LAST"]);

    s.cwd = path(&row).join("notes");
    assert_eq!(s.ok(&["workspace", "unlink"])["linked_repo"], Value::Null);
    assert!(s.run(&["workspace", "link", "kit"], 0).starts_with(id));
    assert_eq!(s.registry()["workspaces"][id]["linked_repo"], kit);
}

#[test]
fn every_client_is_told_the_automation_rules_from_an_automations_first_session() {
    let mut s = plain();
    let ordinary = path(&s.ok(&["workspace", "create"]));
    let automation = path(&s.ok(&["automation", "init"]));
    let instructions = |w: &Path| -> Vec<String> {
        let config = fs::read(w.join(".opencode/opencode.json")).unwrap();
        let config: Value = serde_json::from_slice(&config).unwrap();
        let files: Vec<PathBuf> = serde_json::from_value(config["instructions"].clone()).unwrap();
        assert_eq!(files[0], s.root.join("dev/AGENTS.md"));
        let texts = files.iter().map(|f| fs::read_to_string(f).unwrap());
        texts.skip(1).collect()
    };
    let rules = instructions(&automation);
    assert!(rules.len() == 1 && rules[0].starts_with("# Automations\n"));
    assert_eq!(instructions(&ordinary), [] as [&str; 0]);

    let startup = |w: &Path| json!({"cwd":w, "source":"startup"});
    assert_eq!(told(&s, "claude", startup(&automation)).unwrap(), rules[0]);
    assert_eq!(told(&s, "claude", startup(&ordinary)), None);
    assert_eq!(s.context(&automation), rules[0]);
    assert_eq!(s.context(&ordinary), "");
    let agy = |w: &Path| told(&s, "agy", json!({"workspacePaths":[w]})).unwrap();
    assert!(agy(&automation).ends_with(&rules[0]) && agy(&automation).contains("shared guidance"));
    assert!(!agy(&ordinary).contains("# Automations"));

    s.ok(&["space", "doctor"]);
    s.cwd = automation.clone();
    s.ok(&["workspace", "archive"]);
    fs::write(automation.join(".opencode/ccm-automation.md"), "mine").unwrap();
    s.cwd = s.root.clone();
    let reference = automation.to_str().unwrap();
    let back = s.ok(&["workspace", "unarchive", reference]);
    assert!(back["warnings"][0].as_str().unwrap().contains("preserv"));
    fs::remove_file(automation.join(".opencode/ccm-automation.md")).unwrap();
    s.ok(&["space", "sync"]);
    assert_eq!(instructions(&automation), rules);
}

#[test]
fn a_session_in_a_checkout_is_pointed_to_the_workspace_file_only_once_there_is_one() {
    let s = plain();
    let w = path(&s.ok(&["workspace", "create"]));
    let checkout = w.join("worktrees/example");
    fs::create_dir_all(checkout.join(".git")).unwrap();
    fs::write(checkout.join("CLAUDE.md"), "private-repo-text").unwrap();
    let subagent = || {
        let event = json!({"cwd":checkout, "hook_event_name":"SubagentStart"});
        told(&s, "claude", event).unwrap()
    };
    let shared = s.root.join("dev/AGENTS.md");
    let own = w.join("AGENTS.md");
    let checks = |body: &str, there: bool| {
        assert!(body.contains(shared.to_str().unwrap()), "{body}");
        assert_eq!(body.contains(own.to_str().unwrap()), there, "{body}");
        assert!(!body.contains("private-repo-text"));
    };
    for body in [subagent(), s.context(&checkout)] {
        checks(&body, false);
    }
    fs::write(&own, "## Context\n").unwrap();
    for body in [subagent(), s.context(&checkout)] {
        checks(&body, true);
    }
    assert!(subagent().contains("worktrees/example/CLAUDE.md"));
}

#[test]
fn an_unreadable_automations_store_leaves_a_session_its_space_and_checkout_pointers() {
    let s = plain();
    let w = path(&s.ok(&["workspace", "create", "--repo", "kit"]));
    let checkout = w.join("worktrees/kit");
    fs::write(checkout.join("AGENTS.md"), "").unwrap();
    let store = s.root.join("config/automations/automations.json");
    fs::create_dir_all(store.parent().unwrap()).unwrap();
    fs::write(&store, "{").unwrap();
    let body = told(&s, "claude", json!({"cwd":checkout, "source":"startup"})).unwrap();
    assert!(body.contains("Read `worktrees/kit/AGENTS.md`"), "{body}");
    let shared = s.root.join("dev/AGENTS.md");
    assert!(body.contains(shared.to_str().unwrap()), "{body}");
    // Sync never guesses, or it would take a real automation's rules away.
    assert!(s.error(&["space", "sync"]).contains("automations.json"));
}

#[test]
fn startup_context_respects_native_discovery_and_client_limits() {
    let s = plain();
    let w = path(&s.ok(&["automation", "init"]));
    for client in ["codex", "claude"] {
        assert!(told(&s, client, json!({"cwd":w, "source":"resume"})).is_none());
    }
    let rules = s.context(&w);
    for source in ["startup", "clear", "compact"] {
        let text = told(&s, "claude", json!({"cwd":w, "source":source}));
        assert_eq!(text.as_ref(), Some(&rules));
    }
    fs::remove_file(s.cwd.join(".ccm-space")).unwrap();
    assert!(s.context(&w).contains("shared guidance"));
    for n in 0..32 {
        let name = format!("repo{n}-{}", "x".repeat(200));
        let repo = w.join("worktrees").join(name);
        fs::create_dir_all(&repo).unwrap();
        fs::write(repo.join("AGENTS.md"), "").unwrap();
    }
    let text = told(&s, "claude", json!({"cwd":w, "source":"clear"})).unwrap();
    assert!(text.chars().count() <= 9000 && text.starts_with(&rules));
    let generic = "Read the instruction file in each `worktrees/<dir>` before changing that repo.";
    assert!(text.ends_with(generic));
    let skills = format!("worktrees/repo0-{}/.agents/skills/run", "x".repeat(200));
    fs::create_dir_all(w.join(skills)).unwrap();
    let text = told(&s, "claude", json!({"cwd":w, "source":"clear"})).unwrap();
    assert!(text.chars().count() <= 9000);
    assert!(text.ends_with(&format!(
        "{generic} Its skills are in `.agents/skills/` or `.claude/skills/` there."
    )));
}

#[test]
fn a_harness_that_still_has_types_works_and_doctor_names_what_to_remove() {
    let (mut s, main) = legacy();
    let row = s.ok(&["workspace", "create", "--name", "Topic", "--repo", "kit"]);
    let w = path(&row);
    assert!(w.join("notes").is_dir() && w.join("scratch").is_dir());
    assert!(!w.join("AGENTS.md").exists() && row.get("kind").is_none());
    assert!(row["linked_repo"].is_string());
    let made = s.ok(&["automation", "init"]);
    assert!(s.context(&path(&made)).starts_with("# Automations\n"));
    assert_eq!(s.context(&w), "");
    s.ok(&["space", "sync"]);
    assert!(s.registry()["spaces"]["dev"].get("kinds").is_none());

    let notes = s.ok(&["space", "doctor"]);
    let warning = notes.as_array().unwrap().last().unwrap();
    let warning = warning.as_str().unwrap();
    assert!(
        warning.contains("still has [kinds] in space.toml, kinds, automation-kind")
            && warning.contains("ccm repo add kit"),
        "{warning}"
    );
    s.cwd = w.join("worktrees/kit");
    let event = json!({"cwd":s.cwd,"tool_name":"Bash","tool_input":{"command":"ls"}});
    let hook = s.root.join("hook.json");
    fs::write(&hook, event.to_string()).unwrap();
    let out = s
        .cli()
        .args(["hook", "pre-tool-use", "claude"])
        .stdin(fs::File::open(hook).unwrap())
        .output()
        .unwrap();
    assert!(out.status.success() && out.stdout.is_empty(), "{out:?}");
    assert!(main.join("kinds").is_dir());
}

#[test]
fn a_harness_commit_may_keep_or_drop_its_types_but_never_add_any() {
    let (s, _) = legacy();
    let work = path(&s.ok(&["workspace", "create", "--repo", "kit"])).join("worktrees/kit");
    let commit = |changes: &[(&str, Option<&str>)]| {
        for (file, text) in changes {
            let file = work.join(file);
            match text {
                Some(text) => {
                    fs::create_dir_all(file.parent().unwrap()).unwrap();
                    fs::write(file, text).unwrap();
                }
                None if file.is_dir() => fs::remove_dir_all(file).unwrap(),
                None => fs::remove_file(file).unwrap(),
            }
        }
        let git = |args: &[&str]| {
            let mut cmd = s.command("git");
            let user = ["-c", "user.name=t", "-c", "user.email=t@example.org"];
            cmd.current_dir(&work).args(user).args(args);
            cmd.output().unwrap()
        };
        assert!(git(&["add", "-A"]).status.success());
        let out = git(&["commit", "-qm", "change"]);
        let said = String::from_utf8(out.stderr).unwrap();
        if !out.status.success() {
            assert!(git(&["reset", "-q", "--hard"]).status.success());
        }
        (out.status.success(), said)
    };
    let (ok, said) = commit(&[("rules.md", Some("changed"))]);
    let left = "Warning: ccm ignores [kinds] in space.toml, kinds, automation-kind";
    assert!(ok && said.contains(left), "{said}");
    let (ok, said) = commit(&[("template/AGENTS.md", Some("new"))]);
    assert!(!ok && said.contains("remove template:"), "{said}");
    let (ok, said) = commit(&[("space.toml", Some(PLAIN)), ("kinds", None)]);
    assert!(ok && said.contains("ignores automation-kind."), "{said}");
    let (ok, said) = commit(&[("automation-kind", None)]);
    assert!(ok && said.is_empty(), "{said}");
    for (file, text, name) in [
        ("space.toml", TYPED, "[kinds] in space.toml"),
        ("kinds/a/rules.md", "", "kinds"),
        ("automation-kind", "a", "automation-kind"),
        ("space.toml", "other=1", "invalid space.toml"),
    ] {
        let (ok, said) = commit(&[(file, Some(text))]);
        assert!(!ok && said.contains(name), "{file}: {said}");
    }
}

#[test]
fn rules_delivered_for_a_type_are_pruned_unless_somebody_edited_them() {
    use claude_code_manager_core::registry::testkit::record_outputs;
    let s = plain();
    for edited in [false, true] {
        let row = s.ok(&["workspace", "create"]);
        let (w, id) = (path(&row), row["id"].as_str().unwrap());
        let state = s.root.join(format!("config/delivery/{id}.json"));
        let rule = w.join(".claude/rules/alpha.md");
        fs::create_dir_all(rule.parent().unwrap()).unwrap();
        fs::write(&rule, "alpha guidance").unwrap();
        record_outputs(&w, &state, &[".claude/rules/alpha.md"]).unwrap();
        if edited {
            fs::write(&rule, "mine").unwrap();
            assert!(s.error(&["space", "sync"]).contains("preserving modified"));
            assert_eq!(fs::read_to_string(&rule).unwrap(), "mine");
        } else {
            s.ok(&["space", "sync"]);
            assert!(!w.join(".claude").exists());
        }
    }
}
