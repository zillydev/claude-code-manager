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
fn sync_repairs_a_stale_manifest_only_when_the_copy_matches_staged_output() {
    let s = Sandbox::new();
    s.add("dev", &s.harness("kit", "one"));
    let workspace = s.make_workspace("dev");
    let id = workspace.file_name().unwrap().to_str().unwrap();
    let state = s.root.join(format!("config/delivery/{id}.json"));
    let skills = ".agents/skills";
    let read = || serde_json::from_slice::<Value>(&fs::read(&state).unwrap()).unwrap();
    let expected = read();
    assert!(expected[skills]["hash"].is_string());
    let mut stale = expected.clone();
    stale[skills] = json!("interrupted");
    let interrupt = || fs::write(&state, stale.to_string()).unwrap();
    let inode = workspace.join(skills).metadata().unwrap().ino();
    interrupt();
    s.ok(&["space", "sync"]);
    assert_eq!(read(), expected);
    assert_eq!(workspace.join(skills).metadata().unwrap().ino(), inode);
    interrupt();
    let harness = s.registry()["spaces"]["dev"]["harness"]
        .as_str()
        .unwrap()
        .to_owned();
    fs::write(
        s.root
            .join(format!("dev/repos/{harness}/skills/helper/SKILL.md")),
        "two",
    )
    .unwrap();
    assert!(s
        .error(&["space", "sync"])
        .contains("unmanaged or modified"));
    assert_eq!(workspace.join(skills).metadata().unwrap().ino(), inode);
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
    fs::create_dir_all(file.parent().unwrap()).unwrap();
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
fn concurrent_spaces_keep_client_layers_local_and_swap_complete_skills() {
    let s = Sandbox::new();
    let a = s.add("north", &s.harness("first", "alpha"));
    s.add("south", &s.harness("second", "beta"));
    let north = s.make_workspace("north");
    let south = s.make_workspace("south");
    let rule = north.join(".agents/skills/helper/SKILL.md");
    let mut session = fs::File::open(&rule).unwrap();
    assert_eq!(
        fs::read_to_string(north.join("AGENTS.md")).unwrap(),
        "workspace notes"
    );
    let space = s.root.join("north");
    assert!(space.join(".claude/skills").is_symlink());
    assert!(!space.join(".agents/skills").is_symlink());
    assert!(!north.join(".claude/skills").is_symlink());
    assert!(!north.join(".agents/skills").is_symlink());
    assert_eq!(fs::read_to_string(&rule).unwrap(), "alpha");
    assert_eq!(
        fs::read_to_string(space.join(".claude/skills/helper/SKILL.md")).unwrap(),
        "alpha"
    );
    assert!(!north.join(".agents/plugins").exists());
    assert!(!north.join(".claude").exists());
    let main = s
        .root
        .join("north/repos")
        .join(a["harness"].as_str().unwrap());
    fs::write(main.join("rules.md"), "gamma").unwrap();
    fs::write(main.join("skills/helper/SKILL.md"), "gamma").unwrap();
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
    assert!(fs::read_to_string(space.join("AGENTS.md"))
        .unwrap()
        .contains("gamma"));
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
    let file = conflict.join(".agents/skills/user.txt");
    fs::write(&file, "mine").unwrap();
    let own = s.root.join("dev/AGENTS.md");
    fs::write(&own, "mine").unwrap();
    let main = s
        .root
        .join("dev/repos")
        .join(space["harness"].as_str().unwrap());
    fs::write(main.join("skills/helper/SKILL.md"), "fresh").unwrap();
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
        fs::read_to_string(good.join(".agents/skills/helper/SKILL.md"))
            .unwrap()
            .contains("fresh")
    );
}

#[test]
fn repo_pointers_use_safe_files_in_directory_order_without_reading_bodies() {
    use std::os::unix::fs::symlink;
    let s = Sandbox::new();
    s.add("dev", &s.harness("first", "alpha"));
    let w = s.make_workspace("dev");
    let base = w.join("worktrees");
    let app = base.join("z");
    let other = base.join("a\n\tcopy");
    fs::create_dir_all(app.join(".claude")).unwrap();
    fs::create_dir(&other).unwrap();
    fs::write(other.join("AGENTS.md"), "private body").unwrap();
    fs::write(app.join(".claude/CLAUDE.md"), [0xff]).unwrap();
    symlink(&other, base.join("alias")).unwrap();
    symlink(other.join("AGENTS.md"), app.join("AGENTS.md")).unwrap();
    symlink(w.join("AGENTS.md"), app.join("CLAUDE.md")).unwrap();
    let context = s.context(&app);
    assert!(!context.contains("private body"));
    let pointers: Vec<_> = context
        .lines()
        .filter(|l| l.starts_with("Read `worktrees/"))
        .collect();
    assert_eq!(
        pointers,
        [
            r"Read `worktrees/a\n\tcopy/AGENTS.md` before changing this repo.",
            "Read `worktrees/z/.claude/CLAUDE.md` before changing this repo.",
        ]
    );
    fs::remove_file(app.join("CLAUDE.md")).unwrap();
    fs::write(app.join("CLAUDE.md"), "fallback").unwrap();
    assert!(s.context(&w).contains("worktrees/z/CLAUDE.md"));
    fs::remove_file(app.join("AGENTS.md")).unwrap();
    symlink("CLAUDE.md", app.join("AGENTS.md")).unwrap();
    let context = s.context(&w);
    assert!(context.contains("worktrees/z/AGENTS.md"));
    assert!(!context.contains("worktrees/z/CLAUDE.md"));
    assert!(!w.join(".agents/rules").exists());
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
    let type_link = types
        .lines()
        .find(|line| line.starts_with("- **Type & repo link:**"))
        .unwrap();
    let instructions = instructions.replace(
        "- **Find a repo:**",
        &format!("{type_link}\n- **Find a repo:**"),
    );
    assert!(fs::read_to_string(s.root.join("dev/AGENTS.md"))
        .unwrap()
        .starts_with(&instructions));
    let collision = s
        .root
        .join("dev/repos")
        .join(info["harness"].as_str().unwrap())
        .join("kinds/sample/template/.agents/skills/helper/SKILL.md");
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
fn session_and_tool_hooks_leave_repo_guidance_untouched() {
    let mut s = Sandbox::new();
    s.add("dev", &s.harness("first", "alpha"));
    s.cwd = s.make_workspace("dev");
    let work = PathBuf::from(s.run(&["repo", "add", "first"], 0));
    fs::write(work.join("AGENTS.md"), "From session start").unwrap();
    assert!(!s.context(&work).contains("From session start"));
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
    assert!(!s.cwd.join(".agents/rules").exists());
    s.ok(&["space", "doctor"]);
}

#[test]
fn doctor_checks_the_platform_json_extractor_on_the_hook_path() {
    let s = Sandbox::new();
    s.add("dev", &s.harness("kit", "rules"));
    std::os::unix::fs::symlink("/usr/bin/git", s.root.join("git")).unwrap();
    let out = s
        .cli()
        .env("PATH", &s.root)
        .args(["space", "doctor"])
        .output()
        .unwrap();
    if cfg!(target_os = "macos") {
        assert!(out.status.success(), "plutil has an absolute path: {out:?}");
    } else {
        assert!(!out.status.success(), "doctor must detect missing python3");
        let error = String::from_utf8(out.stderr).unwrap();
        assert!(
            error.contains("python3") && error.contains("PATH"),
            "{error}"
        );
    }
}

#[test]
fn doctor_ignores_umask_but_checks_generated_content_and_executability() {
    let s = Sandbox::new();
    s.add("dev", &s.harness("kit", "one"));
    let workspace = s.make_workspace("dev");
    let marker = s.root.join("dev/.ccm-space");
    let skills = workspace.join(".agents/skills");
    fs::remove_file(&marker).unwrap();
    fs::remove_dir_all(&skills).unwrap();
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
    assert_eq!(marker.metadata().unwrap().mode() & 0o777, 0o600);
    fs::set_permissions(&marker, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(skills.join("helper/SKILL.md"), "edited").unwrap();
    let message = s.error(&["space", "doctor"]);
    assert!(
        message.contains(".ccm-space") && message.contains(".agents/skills"),
        "{message}"
    );
}

#[test]
fn opencode_files_are_repaired_and_rewritten_only_when_they_change() {
    let mut s = Sandbox::new();
    s.add("dev", &s.harness("kit", "one"));
    s.cwd = s.make_workspace("dev");
    let own = [".opencode/ccm-guard.sh", ".opencode/plugins/ccm-guard.js"].map(|f| s.cwd.join(f));
    // OpenCode reloads its plugins at any change under `plugins`, a staging folder's included.
    let plugins = s.cwd.join(".opencode/plugins");
    let stamp = || {
        let meta = plugins.metadata().unwrap();
        let inodes = own.each_ref().map(|f| f.metadata().unwrap().ino());
        (meta.mtime(), meta.mtime_nsec(), inodes)
    };
    let before = stamp();
    s.ok(&["space", "sync"]);
    s.ok(&["repo", "add", "kit"]);
    assert_eq!(stamp(), before);
    for file in &own {
        fs::remove_file(file).unwrap();
        let err = s.error(&["space", "doctor"]);
        assert!(err.contains(file.to_str().unwrap()), "{err}");
        s.ok(&["space", "sync"]);
        s.ok(&["space", "doctor"]);
        fs::write(file, "mine").unwrap();
        let err = s.error(&["space", "sync"]);
        assert!(
            err.contains(file.to_str().unwrap()) && err.contains("preserving"),
            "{err}"
        );
        assert_eq!(fs::read_to_string(file).unwrap(), "mine");
        fs::remove_file(file).unwrap();
        s.ok(&["space", "sync"]);
    }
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
fn sync_removes_the_owned_space_agents_link_and_reconciles_dropped_skills() {
    let s = Sandbox::new();
    let space = s.add("dev", &s.harness("kit", "alpha"));
    let workspace = s.make_workspace("dev");
    let harness = space["harness"].as_str().unwrap();
    let root = s.root.join("dev");
    let link = root.join(".claude/skills");
    let stale = root.join(".agents/skills");
    assert_eq!(
        fs::read_link(&link).unwrap(),
        PathBuf::from(format!("../repos/{harness}/skills"))
    );
    assert!(!stale.is_symlink());
    assert!(workspace.join(".agents/skills/helper/SKILL.md").is_file());
    fs::create_dir_all(stale.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(fs::read_link(&link).unwrap(), &stale).unwrap();
    let state = s.root.join(format!("config/delivery/{harness}.json"));
    let mut manifest: Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
    manifest[".agents/skills"] = manifest[".claude/skills"].clone();
    fs::write(&state, manifest.to_string()).unwrap();
    assert!(s
        .error(&["space", "doctor"])
        .contains("stale generated output"));
    s.ok(&["space", "sync"]);
    assert!(!stale.is_symlink());
    assert!(link.is_symlink());
    fs::remove_dir_all(root.join(format!("repos/{harness}/skills"))).unwrap();
    s.ok(&["space", "sync"]);
    assert!(!link.is_symlink());
    assert!(!workspace.join(".agents/skills").exists());
    assert_eq!(s.run(&["space", "doctor"], 0), "dev: ok");
}
