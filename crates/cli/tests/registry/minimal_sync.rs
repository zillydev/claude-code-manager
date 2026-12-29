use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::MetadataExt;
use std::time::SystemTime;

type Tree = BTreeMap<PathBuf, (u64, u32, SystemTime, Vec<u8>)>;

fn collect(root: &Path, dir: &Path, tree: &mut Tree) {
    for entry in fs::read_dir(dir).unwrap() {
        let p = entry.unwrap().path();
        let meta = p.symlink_metadata().unwrap();
        if meta.is_dir() {
            collect(root, &p, tree);
        } else {
            let data = if meta.is_symlink() {
                fs::read_link(&p)
                    .unwrap()
                    .into_os_string()
                    .into_encoded_bytes()
            } else {
                fs::read(&p).unwrap()
            };
            tree.insert(
                p.strip_prefix(root).unwrap().to_owned(),
                (meta.ino(), meta.mode(), meta.modified().unwrap(), data),
            );
        }
    }
}

impl Sandbox {
    pub(crate) fn guidance(&self) -> Tree {
        let mut tree = Tree::new();
        for dir in [".agents", ".claude"] {
            collect(&self.root, &self.cwd.join(dir), &mut tree);
        }
        collect(&self.root, &self.root.join("config/delivery"), &mut tree);
        tree
    }

    fn check_scripts(&self) {
        let mut found = BTreeSet::new();
        for file in [
            self.root.join(".claude/settings.json"),
            self.root.join(".gemini/config/hooks.json"),
            self.root.join(".codex/hooks.json"),
            self.cwd.join(".claude/settings.json"),
            self.cwd.join(".agents/plugins/dev/hooks.json"),
        ] {
            let doc: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            if file.ends_with(".gemini/config/hooks.json") {
                assert_eq!(
                    doc["ccm-context"]["SessionStart"],
                    json!([{"type":"command","command":"ccm hook session-start agy"}]),
                    "Agy rejects the entire hooks file unless SessionStart lists commands directly"
                );
            }
            let mut commands = vec![];
            commands_in(&doc, &mut commands);
            assert!(
                !commands.is_empty(),
                "missing commands in {}",
                file.display()
            );
            for cmd in commands {
                for script in scripts_in(cmd, &self.root) {
                    assert!(
                        script.is_file() && !script.is_symlink(),
                        "{cmd}: {script:?}"
                    );
                    assert_ne!(
                        script.metadata().unwrap().mode() & 0o100,
                        0,
                        "publish executable hook scripts before registering them: {script:?}"
                    );
                    found.insert(script);
                }
            }
        }
        let mut expected = BTreeSet::new();
        for home in [".claude", ".gemini/config", ".codex"] {
            for file in ["ccm-guard.sh", "ccm-roots.sh"] {
                expected.insert(self.root.join(home).join(file));
            }
        }
        for dir in [".agents", ".claude"] {
            expected.insert(self.cwd.join(dir).join("ccm-guard.sh"));
        }
        assert_eq!(found, expected);
    }
}

fn commands_in<'a>(value: &'a Value, commands: &mut Vec<&'a str>) {
    match value {
        Value::Array(list) => list.iter().for_each(|v| commands_in(v, commands)),
        Value::Object(map) => {
            if let Some(cmd) = map.get("command") {
                commands.push(cmd.as_str().unwrap());
            }
            for v in map.values() {
                commands_in(v, commands);
            }
        }
        _ => (),
    }
}

fn scripts_in(cmd: &str, home: &Path) -> Vec<PathBuf> {
    if !cmd.contains(".sh") {
        return vec![];
    }
    if let Some(path) = cmd.strip_prefix("/bin/sh '") {
        return vec![PathBuf::from(
            path.split_once("' 2>").unwrap().0.replace("'\\''", "'"),
        )];
    }
    let binding = cmd
        .split_once("d=")
        .unwrap()
        .1
        .split_once(';')
        .unwrap()
        .0
        .trim_matches('"');
    let dir = match binding {
        "${CODEX_HOME:-$HOME/.codex}" => home.join(".codex"),
        "${CLAUDE_CONFIG_DIR:-$HOME/.claude}" => home.join(".claude"),
        "${CCM_AGY_HOME:-$HOME}/.gemini/config" => home.join(".gemini/config"),
        _ => panic!("unknown script directory in {cmd}"),
    };
    cmd.split([' ', '"', ';'])
        .filter(|word| word.ends_with(".sh"))
        .map(|word| dir.join(word.strip_prefix("$d/").unwrap_or(word)))
        .collect()
}

#[test]
fn landing_one_exact_trees_scripts_and_idempotent_sync() {
    for skills in [false, true] {
        let mut s = Sandbox::new();
        let mut files = vec![
            ("space.toml","clone='owner/{name}'\ngithub_account='test'\n[kinds.sample]\ntitle='Samples'\ndefault=true"),
            ("rules.md","space"), ("kinds/sample/rules.md","type"),
            ("kinds/sample/template/AGENTS.md","personal notes"),
        ];
        if skills {
            files.push(("skills/example/SKILL.md", "content"));
        }
        let kit = s.add("dev", &s.bare("kit", &files));
        let root = s.root.join("dev");
        let harness = kit["harness"].as_str().unwrap();
        s.cwd = s.run(&["workspace", "create", "--space", "dev"], 0).into();
        for enabled in [true, false].into_iter().filter(|on| skills || !on) {
            if skills && !enabled {
                fs::remove_dir_all(root.join("repos").join(harness).join("skills")).unwrap();
                s.ok(&["space", "sync"]);
            }
            let outputs = || {
                let mut tree = s.guidance();
                for entry in fs::read_dir(&root).unwrap() {
                    let p = entry.unwrap().path();
                    if p.ends_with("repos") || p.ends_with("w") {
                        continue;
                    }
                    if p.is_dir() && !p.is_symlink() {
                        collect(&s.root, &p, &mut tree);
                    } else {
                        let meta = p.symlink_metadata().unwrap();
                        tree.insert(
                            p.strip_prefix(&s.root).unwrap().to_owned(),
                            (
                                meta.ino(),
                                meta.mode(),
                                meta.modified().unwrap(),
                                fs::read(&p).unwrap(),
                            ),
                        );
                    }
                }
                for dir in [".claude", ".codex", ".gemini/config"] {
                    collect(&s.root, &s.root.join(dir), &mut tree);
                }
                tree
            };
            let mut workspace = Tree::new();
            collect(&s.cwd, &s.cwd, &mut workspace);
            let mut expected = vec![
                "AGENTS.md",
                ".claude/settings.json",
                ".claude/ccm-guard.sh",
                ".agents/ccm-guard.sh",
                ".agents/plugins/dev/plugin.json",
                ".agents/plugins/dev/hooks.json",
            ];
            let mut space = vec!["dev/AGENTS.md", "dev/.ccm-space"];
            if enabled {
                expected.push(".agents/skills/example/SKILL.md");
                space.push("dev/.claude/skills");
                assert_eq!(
                    fs::read_link(root.join(".claude/skills")).unwrap(),
                    PathBuf::from(format!("../repos/{harness}/skills"))
                );
                assert!(s
                    .cwd
                    .join(".agents/skills")
                    .symlink_metadata()
                    .unwrap()
                    .is_dir());
                assert_eq!(
                    fs::read(s.cwd.join(".agents/skills/example/SKILL.md")).unwrap(),
                    b"content"
                );
            }
            for absent in [
                root.join(".agents/skills"),
                s.cwd.join(".claude/skills"),
                s.cwd.join(".agents/rules"),
                s.cwd.join(".claude/rules"),
            ] {
                assert!(
                    absent.symlink_metadata().is_err(),
                    "unexpected path {absent:?}"
                );
            }
            if !enabled {
                for absent in [root.join(".claude/skills"), s.cwd.join(".agents/skills")] {
                    assert!(
                        absent.symlink_metadata().is_err(),
                        "stale skills {absent:?}"
                    );
                }
            }
            assert_eq!(fs::read(root.join(".ccm-space")).unwrap(), b"");
            assert_eq!(
                workspace.keys().cloned().collect::<BTreeSet<_>>(),
                expected.into_iter().map(PathBuf::from).collect()
            );
            let before = outputs();
            assert_eq!(
                before
                    .keys()
                    .filter(|p| p.starts_with("dev") && !p.starts_with("dev/w"))
                    .cloned()
                    .collect::<BTreeSet<_>>(),
                space.into_iter().map(PathBuf::from).collect()
            );
            s.check_scripts();
            s.ok(&["space", "sync"]);
            let mut second_workspace = Tree::new();
            collect(&s.cwd, &s.cwd, &mut second_workspace);
            assert_eq!(workspace, second_workspace);
            assert_eq!(
                before,
                outputs(),
                "a second sync must preserve bytes, mode, inode and modification time"
            );
            s.ok(&["space", "doctor"]);
        }
    }
}

#[test]
fn repo_commands_and_session_hooks_never_reconcile_workspaces() {
    use std::io::Write;
    use std::process::Stdio;
    let s = Sandbox::repos();
    let harness = s.main("kit");
    fs::create_dir_all(harness.join("skills/sample")).unwrap();
    let source = harness.join("skills/sample/SKILL.md");
    fs::write(&source, "published").unwrap();
    s.ok(&["space", "sync"]);
    fs::write(source, "awaiting sync").unwrap();
    let before = s.guidance();
    let run = |args: &[&str]| {
        s.ok(args);
        assert_eq!(s.guidance(), before, "unexpected delivery on {args:?}");
    };
    run(&["repo", "add", "app"]);
    let work = s.cwd.join("worktrees/app");
    fs::write(work.join("AGENTS.md"), "checkout").unwrap();
    for args in [
        &["repo", "ls"][..],
        &["repo", "read", "app"],
        &["repo", "archive", "app"],
        &["repo", "unarchive", "app"],
    ] {
        run(args);
    }
    assert!(s.context(&s.cwd).contains("worktrees/app/AGENTS.md"));
    assert_eq!(s.guidance(), before);
    let mut hook = s
        .cli()
        .args(["hook", "pre-tool-use", "agy", "--json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let event = json!({"cwd":s.cwd,"toolCall":{"name":"run_command","args":{"CommandLine":"pwd"}}});
    hook.stdin
        .take()
        .unwrap()
        .write_all(event.to_string().as_bytes())
        .unwrap();
    let out = hook.wait_with_output().unwrap();
    assert!(out.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        json!({"decision":"allow"})
    );
    assert_eq!(s.guidance(), before);
    run(&["repo", "add", "app", "--as", "topic"]);
    run(&["repo", "rm", "topic"]);
    s.commit(&work, "AGENTS.md", "checkout");
    run(&["repo", "land", "app", "-m", "instructions"]);
    s.ok(&["space", "sync"]);
    assert_eq!(
        fs::read(s.cwd.join(".agents/skills/sample/SKILL.md")).unwrap(),
        b"awaiting sync"
    );
}

#[test]
fn python_flock_serializes_claude_settings_creation_and_edits() {
    let s = Sandbox::repos();
    let path = s.root.join(".claude/settings.json");
    let script = r#"
import fcntl,json,os,pathlib,subprocess,sys
path=pathlib.Path(sys.argv[1])
with open(str(path)+'.lock','a') as lock:
    fcntl.flock(lock,fcntl.LOCK_EX)
    proc=subprocess.Popen([sys.argv[2],'space','sync'], stdout=subprocess.DEVNULL)
    try:
        try:
            proc.wait(timeout=0.4)
            raise AssertionError('sync must wait for settings.json.lock before reading the overlay')
        except subprocess.TimeoutExpired:
            pass
        data=json.loads(path.read_bytes()) if path.exists() else {}
        data['language']='English'
        data['hooks']={'SessionStart':[{'hooks':[{'command':'unrelated'}]}]}
        path.write_text(json.dumps(data))
        path.chmod(0o640)
    finally:
        fcntl.flock(lock,fcntl.LOCK_UN)
        assert proc.wait(timeout=20)==0
"#;
    for exists in [false, true] {
        if exists {
            fs::write(&path, r#"{"existing":true}"#).unwrap();
        } else {
            fs::remove_file(&path).unwrap();
        }
        let out = s
            .command("python3")
            .args(["-I", "-c", script])
            .arg(&path)
            .arg(env!("CARGO_BIN_EXE_ccm"))
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let doc: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(doc["language"], "English");
        assert_eq!(doc.get("existing").is_some(), exists);
        assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o640);
        assert_eq!(
            doc["hooks"]["SessionStart"][0]["hooks"][0]["command"],
            "unrelated"
        );
        for event in ["SessionStart", "PreToolUse", "SubagentStart"] {
            let mut commands = vec![];
            commands_in(&doc["hooks"][event], &mut commands);
            assert_eq!(
                commands.iter().filter(|cmd| cmd.contains("ccm")).count(),
                1,
                "{event}"
            );
        }
    }
}

#[test]
fn a_global_install_error_stops_sync_and_only_ordinary_commands_restore_hooks() {
    let s = Sandbox::repos();
    let config = s.root.join(".gemini/config/hooks.json");
    let original = fs::read(&config).unwrap();
    let script = s.cwd.join(".claude/ccm-guard.sh");
    fs::remove_file(&script).unwrap();
    fs::write(&config, "{").unwrap();
    let before = s.guidance();
    assert!(s.error(&["space", "sync"]).contains("hooks.json"));
    assert_eq!(s.guidance(), before);
    assert_eq!(fs::read(&config).unwrap(), b"{");
    fs::write(&config, r#"{"keep":{"SessionStart":[]}}"#).unwrap();
    let _ = s.context(&s.cwd);
    s.ok(&["hook", "log"]);
    assert!(s.error(&["space", "doctor"]).contains("hooks.json"));
    assert!(!fs::read_to_string(&config).unwrap().contains("ccm-context"));
    s.ok(&["space", "ls"]);
    let mut restored: Value = serde_json::from_slice(&fs::read(config).unwrap()).unwrap();
    assert_eq!(
        restored.as_object_mut().unwrap().remove("keep"),
        Some(json!({"SessionStart":[]}))
    );
    assert_eq!(
        restored,
        serde_json::from_slice::<Value>(&original).unwrap()
    );
    assert!(!script.exists());
    s.ok(&["space", "sync"]);
    s.check_scripts();
}
