use super::*;
use std::io::{Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Stdio;

impl Sandbox {
    fn harness(&self, name: &str, rules: &str) -> String {
        self.bare(
            name,
            &[
                ("space.toml", "clone='r/{name}'\ngithub_account='user'\n[kinds.sample]\ntitle='Samples'\ndefault=true\nby_repo=true"),
                ("rules.md", rules),
                ("kinds/sample/template/AGENTS.md", "workspace {{NAME}}"),
                ("skills/helper/SKILL.md", rules),
                ("hooks.json", r#"{"client":{}}"#),
                (
                    "settings.json",
                    r#"{"autoMemoryEnabled":true,"language":"English"}"#,
                ),
                (
                    "setup",
                    r#"#!/bin/sh
set -eu
test -f "$CCM_SPACE_ROOT/AGENTS.md"
test -f "$CODEX_HOME/hooks.json"
test -f "$CLAUDE_CODE_MANAGER_CONFIG_DIR/registry.json"
echo "$CCM_SPACE" > "$CCM_SPACE_ROOT/installed"
"#,
                ),
            ],
        )
    }
    pub(super) fn context(&self, cwd: &Path) -> String {
        let mut child = self
            .cli()
            .args(["hook", "codex-session-start"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(json!({"cwd":cwd}).to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{out:?}");
        if out.stdout.is_empty() {
            return String::new();
        }
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["hookSpecificOutput"]["hookEventName"], "SessionStart");
        v["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .into()
    }
    fn make_workspace(&self, space: &str) -> PathBuf {
        self.run(
            &["workspace", "create", "--name", "notes", "--space", space],
            0,
        )
        .into()
    }
}

#[test]
fn sync_repairs_a_stale_manifest_only_when_the_plugin_matches_staged_output() {
    let s = Sandbox::new();
    s.add("dev", &s.harness("kit", "one"));
    let workspace = s.make_workspace("dev");
    let id = workspace.file_name().unwrap().to_str().unwrap();
    let state = s.root.join(format!("config/delivery/{id}.json"));
    let plugin = ".agents/plugins/dev";
    let read = || serde_json::from_slice::<Value>(&fs::read(&state).unwrap()).unwrap();
    let expected = read();
    assert!(expected[plugin]["hash"].is_string());
    let mut stale = expected.clone();
    stale[plugin] = json!("interrupted");
    let interrupt = || fs::write(&state, stale.to_string()).unwrap();
    let inode = workspace.join(plugin).metadata().unwrap().ino();
    interrupt();
    s.ok(&["space", "sync"]);
    assert_eq!(read(), expected);
    assert_eq!(workspace.join(plugin).metadata().unwrap().ino(), inode);
    interrupt();
    let harness = s.registry()["spaces"]["dev"]["harness"]
        .as_str()
        .unwrap()
        .to_owned();
    fs::write(s.root.join(format!("dev/repos/{harness}/rules.md")), "two").unwrap();
    assert!(s
        .error(&["space", "sync"])
        .contains("unmanaged or modified"));
    assert_eq!(workspace.join(plugin).metadata().unwrap().ino(), inode);
}

#[test]
fn setup_runs_after_registration_and_sync_and_failure_leaves_space_registered() {
    let s = Sandbox::new();
    let url = s.harness("first", "alpha");
    s.add("north", &url);
    assert_eq!(
        fs::read_to_string(s.root.join("north/installed")).unwrap(),
        "north\n"
    );
    let bad = s.bare(
        "bad",
        &[
            ("space.toml", "clone='x'\ngithub_account='a'\n[kinds.sample]\ntitle='Samples'\ndefault=true\nby_repo=true"),
            ("kinds/sample/template/file", "text"),
            ("setup", "#!/bin/sh\necho setup-problem >&2\nexit 9"),
        ],
    );
    let error = s.error(&[
        "space",
        "add",
        "south",
        "--root",
        "south",
        "--harness",
        &bad,
    ]);
    assert!(
        error.contains("registered") && error.contains("setup-problem"),
        "{error}"
    );
    assert_eq!(s.ok(&["space", "ls"]).as_array().unwrap().len(), 2);
}

#[test]
fn codex_merges_once_and_refuses_malformed_files() {
    let s = Sandbox::new();
    let file = s.root.join(".codex/hooks.json");
    fs::create_dir(file.parent().unwrap()).unwrap();
    let old = json!({"extra":"kept","hooks":{"Other":[1],"SessionStart":[{"hooks":[{"command":"other"},{"command":"ccm hook codex-session-start","type":"command","additionalContextLimit":25}]}]}});
    fs::write(&file, old.to_string()).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
    s.add("north", &s.harness("first", "alpha"));
    let saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let mut expected = old;
    expected["hooks"]["SessionStart"][0]["hooks"][1]["additionalContextLimit"] = json!(20000);
    assert!(saved["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .contains("ccm-guard.sh"));
    expected["hooks"]["PreToolUse"] = saved["hooks"]["PreToolUse"].clone();
    assert_eq!(saved, expected);
    let metadata = file.metadata().unwrap();
    assert_eq!(metadata.mode() & 0o777, 0o640);
    s.ok(&["space", "sync"]);
    assert_eq!(file.metadata().unwrap().ino(), metadata.ino());
    let mut prior = saved.clone();
    let old = prior["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap();
    let denial = old.rsplit_once(" || echo ").unwrap().1;
    prior["hooks"]["PreToolUse"][0]["hooks"][0]["command"] = json!(format!(
        r#"/bin/sh "${{CODEX_HOME:-$HOME/.codex}}/ccm-guard.sh" 2>/dev/null || echo {denial}"#
    ));
    fs::write(&file, prior.to_string()).unwrap();
    s.ok(&["space", "sync"]);
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&file).unwrap()).unwrap(),
        saved
    );
    let metadata = file.metadata().unwrap();
    s.add("south", &s.harness("other", "beta"));
    assert_eq!(file.metadata().unwrap().ino(), metadata.ino());
    s.ok(&["space", "rm", "south"]);
    assert_eq!(file.metadata().unwrap().ino(), metadata.ino());
    for bad in ["{", "[]", r#"{"hooks":{"SessionStart":1}}"#] {
        fs::write(&file, bad).unwrap();
        assert!(s.error(&["space", "sync", "north"]).contains("hooks.json"));
        assert_eq!(fs::read_to_string(&file).unwrap(), bad);
    }
}

#[test]
fn concurrent_spaces_keep_client_layers_local_and_swap_complete_plugins() {
    let s = Sandbox::new();
    let a = s.add("north", &s.harness("first", "alpha"));
    s.add("south", &s.harness("second", "beta"));
    let north = s.make_workspace("north");
    let south = s.make_workspace("south");
    let plugin = north.join(".agents/plugins/north");
    let rule = plugin.join("rules/AGENTS.md");
    let mut session = fs::File::open(&rule).unwrap();
    assert_eq!(
        fs::read_to_string(north.join("AGENTS.md")).unwrap(),
        "workspace notes"
    );
    for dir in [&north, &s.root.join("north")] {
        assert!(!dir.join("CLAUDE.md").exists());
        assert_eq!(
            fs::read_to_string(dir.join(".agents/skills/helper/SKILL.md")).unwrap(),
            "alpha"
        );
    }
    assert_eq!(
        fs::read_to_string(north.join(".claude/skills/helper/SKILL.md")).unwrap(),
        "alpha"
    );
    assert!(!s.root.join("north/.claude/skills").exists());
    assert_eq!(
        north.join(".claude/skills").canonicalize().unwrap(),
        plugin.join("skills").canonicalize().unwrap()
    );
    assert!(!plugin.join("skills/helper/SKILL.md").is_symlink());
    assert_eq!(
        fs::read_link(north.join(".agents/skills")).unwrap(),
        Path::new("plugins/north/skills")
    );
    let hooks: Value =
        serde_json::from_slice(&fs::read(plugin.join("hooks.json")).unwrap()).unwrap();
    assert_eq!(hooks.as_object().unwrap().len(), 1);
    assert!(hooks["ccm-guards"]["PreToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .contains("ccm-guard.sh"));
    let settings: Value =
        serde_json::from_slice(&fs::read(north.join(".claude/settings.json")).unwrap()).unwrap();
    assert_eq!(settings["autoMemoryEnabled"], false);
    assert!(settings.get("language").is_none());
    assert!(settings["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .contains("ccm-guard.sh"));
    let main = s
        .root
        .join("north/repos")
        .join(a["harness"].as_str().unwrap());
    fs::write(main.join("rules.md"), "gamma").unwrap();
    for name in ["settings.json", "hooks.json"] {
        fs::write(main.join(name), "malformed and unrelated").unwrap();
    }
    fs::remove_dir_all(s.root.join(".codex")).unwrap();
    let children = ["north", "south"].map(|name| {
        s.cli()
            .args(["space", "sync", name, "--json"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    });
    for child in children {
        assert!(child.wait_with_output().unwrap().status.success());
    }
    let hooks = fs::read_to_string(s.root.join(".codex/hooks.json")).unwrap();
    assert_eq!(hooks.matches("ccm hook codex-session-start").count(), 1);
    let mut old = String::new();
    session.read_to_string(&mut old).unwrap();
    assert!(old.contains("alpha") && !old.contains("gamma"));
    let current = fs::read_to_string(rule).unwrap();
    assert!(current.contains("gamma") && !current.contains("beta"));
    assert_eq!(
        current,
        fs::read_to_string(s.root.join("north/AGENTS.md")).unwrap()
    );
    assert!(s.context(&south).contains("beta") && !s.context(&south).contains("gamma"));
    assert!(s.context(&north).contains("gamma"));
    assert!(s.context(&main).is_empty() && s.context(&s.root).is_empty());
}

#[test]
fn missing_folders_and_foreign_files_are_preserved_without_stopping_other_updates() {
    let s = Sandbox::new();
    let space = s.add("dev", &s.harness("first", "old"));
    let missing = s.make_workspace("dev");
    let conflict = s.make_workspace("dev");
    let good = s.make_workspace("dev");
    fs::remove_dir_all(&missing).unwrap();
    let file = conflict.join(".agents/plugins/dev/user.txt");
    fs::write(&file, "mine").unwrap();
    let own = s.root.join("dev/AGENTS.md");
    fs::write(&own, "mine").unwrap();
    let main = s
        .root
        .join("dev/repos")
        .join(space["harness"].as_str().unwrap());
    fs::write(main.join("rules.md"), "fresh").unwrap();
    let err = s.error(&["space", "sync"]);
    assert!(
        err.contains("missing") && err.contains("preserving"),
        "{err}"
    );
    assert!(!missing.exists());
    for path in [own, file] {
        assert_eq!(fs::read_to_string(path).unwrap(), "mine");
    }
    assert!(
        fs::read_to_string(good.join(".agents/plugins/dev/rules/AGENTS.md"))
            .unwrap()
            .contains("fresh")
    );
}

#[test]
fn workspace_copies_follow_add_rm_and_restore_and_skip_escaping_sources() {
    let mut s = Sandbox::setup();
    s.cwd = s.make_workspace("dev");
    let repo = PathBuf::from(s.run(&["repo", "add", "kit"], 0));
    let rule = s.cwd.join(".agents/rules/kit.md");
    fs::write(repo.join("CLAUDE.md"), "fallback").unwrap();
    s.ok(&["space", "sync"]);
    assert!(!rule.is_symlink());
    assert!(fs::read_to_string(&rule)
        .unwrap()
        .contains("worktrees/kit/CLAUDE.md"));
    assert!(s.context(&repo).contains("fallback"));
    fs::write(repo.join("AGENTS.md"), "preferred").unwrap();
    s.ok(&["space", "sync"]);
    assert!(!rule.is_symlink());
    assert!(fs::read_to_string(&rule)
        .unwrap()
        .contains("worktrees/kit/AGENTS.md"));
    assert!(!s.context(&repo).contains("fallback"));
    fs::remove_file(repo.join("AGENTS.md")).unwrap();
    std::os::unix::fs::symlink(s.root.join("dev/AGENTS.md"), repo.join("AGENTS.md")).unwrap();
    assert!(!s.context(&repo).contains("<!-- worktrees/kit/AGENTS.md"));
    fs::remove_file(repo.join("AGENTS.md")).unwrap();
    fs::remove_file(repo.join("CLAUDE.md")).unwrap();
    s.ok(&["repo", "rm", "kit"]);
    assert!(!rule.exists());
}

#[test]
fn foreign_worktree_rule_is_preserved_and_other_rules_still_sync() {
    let s = Sandbox::new();
    s.add("dev", &s.harness("first", "alpha"));
    let w = s.make_workspace("dev");
    for dir in ["one", "two"] {
        let repo = w.join("worktrees").join(dir);
        fs::create_dir_all(&repo).unwrap();
        fs::write(repo.join("AGENTS.md"), dir).unwrap();
    }
    let rules = w.join(".agents/rules");
    fs::create_dir_all(&rules).unwrap();
    fs::write(rules.join("one.md"), "own").unwrap();
    assert!(s.error(&["space", "sync"]).contains("one.md"));
    assert_eq!(fs::read_to_string(rules.join("one.md")).unwrap(), "own");
    assert!(fs::read_to_string(rules.join("two.md"))
        .unwrap()
        .ends_with("two"));
}

#[test]
fn the_binary_instructions_match_the_contract_and_failed_creation_leaves_no_delivery_records() {
    let s = Sandbox::new();
    let info = s.add("dev", &s.harness("first", "alpha"));
    let doc = include_str!("../../../../docs/specs/2026-12-23-harness-kb-guards.md");
    let instructions = doc
        .split_once("```markdown\n")
        .unwrap()
        .1
        .split_once("```")
        .unwrap()
        .0;
    let types = include_str!("../../../../docs/specs/2026-12-25-workspace-types.md");
    let [bullet, listed] = ["- **Type:**", "- **Repo it is listed under:**"]
        .map(|start| types.lines().find(|line| line.starts_with(start)).unwrap());
    let finding = include_str!("../../../../docs/specs/2026-12-25-finding-work.md");
    let existing = finding
        .lines()
        .find(|line| line.starts_with("- **Existing work:**"))
        .unwrap();
    let instructions = instructions.replace(
        "- **Find a repo:**",
        &format!("{bullet}\n{listed}\n{existing}\n- **Find a repo:**"),
    );
    assert!(fs::read_to_string(s.root.join("dev/AGENTS.md"))
        .unwrap()
        .starts_with(&instructions));
    let collision = s
        .root
        .join("dev/repos")
        .join(info["harness"].as_str().unwrap())
        .join("kinds/sample/template/.claude/settings.json");
    fs::create_dir_all(collision.parent().unwrap()).unwrap();
    fs::write(&collision, "mine").unwrap();
    let records = || {
        fs::read_dir(s.root.join("config/delivery"))
            .unwrap()
            .count()
    };
    let before = records();
    assert!(s
        .error(&["workspace", "create", "--space", "dev"])
        .contains("preserving"));
    assert_eq!(records(), before);
    assert_eq!(fs::read_to_string(collision).unwrap(), "mine");
    assert_eq!(s.ok(&["workspace", "ls"]), json!([]));
}

#[test]
fn doctor_reports_stale_copies_and_workspace_operations_refresh_them() {
    let mut s = Sandbox::new();
    s.add("dev", &s.harness("first", "alpha"));
    s.cwd = s.make_workspace("dev");
    let work = PathBuf::from(s.run(&["repo", "add", "first"], 0));
    let source = work.join("AGENTS.md");
    let rule = s.cwd.join(".agents/rules/first.md");
    fs::write(
        &source,
        "---\ntrigger: manual\ndescription: Preserve me\n---\nOriginal",
    )
    .unwrap();
    s.ok(&["space", "sync"]);
    let before = fs::read_to_string(&rule).unwrap();
    assert!(before.starts_with("---\ntrigger: always_on\ndescription: Preserve me\n---\n"));
    assert!(before.contains("source wins"));
    fs::write(&source, "Changed").unwrap();
    let err = s.error(&["space", "doctor"]);
    assert!(
        err.contains(".agents/rules/first.md") && err.contains("ccm space sync"),
        "{err}"
    );
    assert_eq!(before, fs::read_to_string(&rule).unwrap());
    s.ok(&["repo", "ls"]);
    assert!(fs::read_to_string(&rule).unwrap().ends_with("Changed"));
    fs::write(&source, "From session start").unwrap();
    assert!(s.context(&work).contains("From session start"));
    assert!(fs::read_to_string(&rule)
        .unwrap()
        .ends_with("From session start"));
    fs::write(&source, "From pre-tool").unwrap();
    let mut child = s
        .cli()
        .args(["hook", "pre-tool-use", "claude"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(
            json!({"tool_name":"Bash","cwd":s.cwd,"tool_input":{"command":"git status"}})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
    assert!(child.wait().unwrap().success());
    assert!(fs::read_to_string(&rule)
        .unwrap()
        .ends_with("From pre-tool"));
    s.ok(&["space", "doctor"]);
}

#[test]
fn doctor_ignores_umask_but_checks_generated_content_and_executability() {
    let s = Sandbox::new();
    s.add("dev", &s.harness("kit", "one"));
    let workspace = s.make_workspace("dev");
    let settings = workspace.join(".claude/settings.json");
    let plugin = workspace.join(".agents/plugins/dev");
    fs::remove_file(&settings).unwrap();
    fs::remove_dir_all(&plugin).unwrap();
    for (mask, op) in [("077", "sync"), ("022", "doctor")] {
        let out = s
            .command("/bin/sh")
            .args([
                "-c",
                r#"umask "$1" && exec "$2" space "$3""#,
                "sh",
                mask,
                env!("CARGO_BIN_EXE_ccm"),
                op,
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{op}: {out:?}");
    }
    assert_eq!(settings.metadata().unwrap().mode() & 0o777, 0o600);
    fs::set_permissions(&settings, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(plugin.join("rules/AGENTS.md"), "edited").unwrap();
    let message = s.error(&["space", "doctor"]);
    assert!(
        message.contains("settings.json") && message.contains("plugins/dev"),
        "{message}"
    );
}

#[test]
fn setup_and_doctor_distinguish_hook_trust_from_unavailable_status() {
    let s = Sandbox::new();
    let bin = s.root.join("codex");
    fs::write(&bin, r#"#!/usr/bin/python3
import json,sys,os
for line in sys.stdin:
    if json.loads(line)["method"]=="hooks/list":
        mode=open(os.path.expanduser("~/mode")).read()
        if mode=="broken": sys.exit(1)
        hooks=[]
        for name,groups in json.load(open(os.environ["CODEX_HOME"]+"/hooks.json"))["hooks"].items():
            event=name[0].lower()+name[1:]
            status=mode[len(event):] if mode.startswith(event) else "trusted"
            if status!="missing":
                hooks.append(dict(eventName=event,source="user",command=groups[0]["hooks"][0]["command"],enabled=status!="disabled",trustStatus=status))
        print(json.dumps(dict(id=2,result=dict(data=[dict(hooks=hooks)]))),flush=True)
"#).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    let mode = |state: &str| fs::write(s.root.join("mode"), state).unwrap();
    let approve = |msg: &str| {
        for phrase in ["Review hooks", "/hooks", "press t"] {
            assert!(msg.contains(phrase), "{msg}");
        }
    };
    mode("preToolUseuntrusted");
    let harness = s.harness("kit", "rules");
    for args in [
        &[
            "space",
            "add",
            "dev",
            "--root",
            "dev",
            "--harness",
            &harness,
        ][..],
        &["space", "sync"],
    ] {
        let out = s.cli().args(args).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        approve(&String::from_utf8(out.stderr).unwrap());
    }
    for event in ["sessionStart", "preToolUse"] {
        for state in ["disabled", "untrusted", "modified", "missing"] {
            mode(&format!("{event}{state}"));
            let msg = s.error(&["space", "doctor"]);
            assert!(msg.contains(event) && msg.contains(state), "{msg}");
            approve(&msg);
        }
    }
    mode("trusted");
    assert_eq!(s.run(&["space", "doctor"], 0), "dev: ok");
    mode("broken");
    assert!(s
        .run(&["space", "doctor"], 0)
        .contains("cannot read Codex hook status"));
    fs::remove_file(bin).unwrap();
    assert_eq!(s.run(&["space", "doctor"], 0), "dev: ok");
}

#[test]
fn sync_omits_duplicate_space_claude_skills_and_cleans_stale_managed_link() {
    let s = Sandbox::new();
    let space = s.add("dev", &s.harness("kit", "alpha"));
    let workspace = s.make_workspace("dev");
    let harness = space["harness"].as_str().unwrap();
    let space_claude_skills = s.root.join("dev/.claude/skills");
    assert!(!space_claude_skills.exists());
    assert!(s.root.join("dev/.agents/skills/helper/SKILL.md").is_file());
    assert_eq!(
        workspace.join(".claude/skills").canonicalize().unwrap(),
        workspace.join(".agents/plugins/dev/skills").canonicalize().unwrap()
    );
    // Simulate a pre-fix synced space that had a managed <space>/.claude/skills link.
    fs::create_dir_all(space_claude_skills.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(
        format!("../repos/{harness}/skills"),
        &space_claude_skills,
    )
    .unwrap();
    let state_path = s.root.join(format!("config/delivery/{harness}.json"));
    let mut manifest: Value = serde_json::from_slice(&fs::read(&state_path).unwrap()).unwrap();
    manifest[".claude/skills"] = manifest[".agents/skills"].clone();
    fs::write(&state_path, manifest.to_string()).unwrap();
    assert!(s.error(&["space", "doctor"]).contains("stale generated output"));
    s.ok(&["space", "sync"]);
    assert!(!space_claude_skills.exists());
    assert!(s.root.join("dev/.agents/skills/helper/SKILL.md").is_file());
    assert_eq!(s.run(&["space", "doctor"], 0), "dev: ok");
}
