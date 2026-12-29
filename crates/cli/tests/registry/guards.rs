use super::*;
use std::{
    io::Write,
    os::unix::fs::symlink,
    path::Path,
    process::{Output, Stdio},
};

const CLIENTS: [&str; 3] = ["claude", "codex", "agy"];

fn input(client: &str, cwd: &Path, cmd: &str) -> Value {
    if client == "agy" {
        json!({"cwd":cwd,"toolCall":{"name":"run_command","args":{"CommandLine":cmd}}})
    } else {
        json!({"cwd":cwd,"tool_name":"Bash","tool_input":{"command":cmd}})
    }
}
fn edit(client: &str, cwd: &Path, path: &Path) -> Value {
    match client {
        "claude" => {
            json!({"cwd":cwd,"tool_name":"Edit","tool_input":{"file_path":path,"new_string":"example"}})
        }
        "codex" => {
            json!({"cwd":cwd,"tool_name":"apply_patch","tool_input":{"command":format!("*** Begin Patch\n*** Update File: notes\n*** Move to: {}\n*** End Patch",path.display())}})
        }
        _ => json!({"cwd":cwd,"toolCall":{"name":"write_to_file","args":{"TargetFile":path}}}),
    }
}

fn check(cmd: &mut Command, payload: &Value) -> Output {
    check_bytes(cmd, payload.to_string().as_bytes())
}

fn check_bytes(cmd: &mut Command, payload: &[u8]) -> Output {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(payload).unwrap();
    child.wait_with_output().unwrap()
}
fn reason(client: &str, out: Output) -> String {
    assert!(out.stderr.is_empty(), "{out:?}");
    assert!(out.status.success(), "{out:?}");
    let result: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{out:?}"));
    if client == "agy" {
        assert_eq!(result["decision"], "deny");
        result["reason"].as_str().unwrap().into()
    } else {
        let body = &result["hookSpecificOutput"];
        assert_eq!(body["hookEventName"], "PreToolUse");
        assert_eq!(body["permissionDecision"], "deny");
        body["permissionDecisionReason"].as_str().unwrap().into()
    }
}

fn guarded() -> Sandbox {
    let mut s = Sandbox::new();
    let kit = s.bare(
        "kit",
        &[
            (
                "space.toml",
                "clone='owner/{name}'\ngithub_account='user'\nprotected_files=['~/.private-demo']\n[kinds.sample]\ntitle='Samples'\ndefault=true\nby_repo=true",
            ),
            ("kinds/sample/template/AGENTS.md", "workspace"),
        ],
    );
    s.add("dev", &kit);
    s.cwd = s.run(&["workspace", "create", "--space", "dev"], 0).into();
    s
}

impl Sandbox {
    fn delivered(&self, client: &str) -> String {
        let (path, pointer) = match client {
            "claude" => (
                self.root.join(".claude/settings.json"),
                "/hooks/PreToolUse/0/hooks/0/command",
            ),
            "codex" => (
                self.root.join(".codex/hooks.json"),
                "/hooks/PreToolUse/0/hooks/0/command",
            ),
            _ => (
                self.root.join(".gemini/config/hooks.json"),
                "/ccm-guards/PreToolUse/0/hooks/0/command",
            ),
        };
        let settings: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        settings.pointer(pointer).unwrap().as_str().unwrap().into()
    }
    fn hook(&self, client: &str, event: Value) -> Output {
        check(
            self.command("/bin/sh")
                .args(["-c", &self.delivered(client)]),
            &event,
        )
    }
    pub(super) fn refusal(&self, client: &str, event: Value) -> String {
        reason(client, self.hook(client, event))
    }
    pub(super) fn refuse(&self, client: &str, event: Value, why: &str) {
        let refusal = self.refusal(client, event);
        assert!(refusal.contains(why), "{client} {refusal:?} lacks {why}");
    }
}

#[test]
fn removing_a_folder_above_a_main_copy_or_store_is_refused() {
    let s = guarded();
    let space = s.root.join("dev");
    symlink(&space, s.cwd.join("link")).unwrap();
    for client in CLIENTS {
        for (cmd, why) in [
            (format!("rm -rf {}/repos", space.display()), "main copy of kit"),
            (format!("cd {} && rm -rf repos/", space.display()), "main copy of kit"),
            (format!("mv {} /tmp/away", space.display()), "main copy of kit"),
            ("rm -rf link/".into(), "main copy of kit"),
            (format!("rm -rf {}/repos/*", space.display()), "main copy of kit"),
            (format!("cd {} && rm -rf r*", space.display()), "main copy of kit"),
            (format!("rm -rf {}/{{w,repos}}", space.display()), "main copy of kit"),
            (format!("find {} -name x -delete", space.display()), "main copy of kit"),
            (format!("find -L {} -delete", space.display()), "main copy of kit"),
            (format!("mv {}/repos{{,.bak}}", space.display()), "main copy of kit"),
            (format!("rm {}/config/*", s.root.display()), "registry.json"),
            (format!("rm -rf {}/config", s.root.display()), "registry.json"),
        ] {
            s.refuse(client, input(client, &s.cwd, &cmd), why);
        }
        for cmd in [
            "rm link".into(),
            "rm -rf scratch".into(),
            "rm -rf scratch/* && find . -name '*.pyc' -delete".into(),
            format!("rm {}/*.tmp", space.display()),
            format!("cd {} && rm -f *; rm -rf [0-9]*", space.display()),
            format!("mv -t {} notes", space.display()),
            format!("mv notes {}/", space.display()),
            format!("mkdir -p {}/repos", space.display()),
            format!("ls {}/repos", space.display()),
        ] {
            let out = s.hook(client, input(client, &s.cwd, &cmd));
            let text = String::from_utf8(out.stdout).unwrap();
            assert!(!text.contains("deny"), "{client} {cmd}: {text}");
        }
    }
}

#[test]
fn a_linked_config_folder_is_protected_with_its_link() {
    let s = guarded();
    let real = s.root.join("dotfiles");
    fs::rename(s.root.join("config"), &real).unwrap();
    symlink(&real, s.root.join("config")).unwrap();
    for path in ["config", "config/", "dotfiles"] {
        let cmd = format!("rm -rf {}/{path}", s.root.display());
        s.refuse("claude", input("claude", &s.cwd, &cmd), "registry.json");
    }
}

#[test]
fn every_client_enforces_all_boundaries_without_logging_protected_input() {
    let s = guarded();
    let main = s
        .root
        .join("dev/repos")
        .join(s.registry()["spaces"]["dev"]["harness"].as_str().unwrap());
    let read = s.cwd.join("read/kit@abcd");
    fs::create_dir_all(&read).unwrap();
    fs::write(main.join("space.toml"), "broken working file").unwrap();
    symlink(&main, s.cwd.join("shortcut")).unwrap();
    for client in CLIENTS {
        for (path, hint) in [
            (PathBuf::from("shortcut/new/file"), "ccm repo add kit"),
            (read.join("file"), "ccm space doctor"),
            (s.root.join("config/registry.json"), "ccm workspace"),
            (s.root.join("config/todos.json"), "ccm todo"),
            (PathBuf::from("/tmp/.private-demo"), "Ask the user"),
        ] {
            s.refuse(client, edit(client, &s.cwd, &path), hint);
        }
        s.refuse(
            client,
            input(client, &s.cwd, "env -C read codex exec hi"),
            "workspace root",
        );
        s.refuse(
            client,
            input(client, &s.cwd, "cat ~/.private-demo secret-contents"),
            "Ask the user",
        );
        s.refuse(
            client,
            input(client, &s.cwd, "echo danger > read/kit@abcd/new"),
            "read-only",
        );
        let out = s.hook(client, input(client, &s.cwd, "grep claude file"));
        assert!(out.status.success(), "{client} {out:?}");
        match client {
            "codex" => assert!(out.stdout.is_empty(), "{out:?}"),
            "agy" => assert_eq!(
                serde_json::from_slice::<Value>(&out.stdout).unwrap()["decision"],
                "allow"
            ),
            "claude" => assert!(out.stdout.is_empty(), "{out:?}"),
            _ => unreachable!(),
        }
    }
    let log = s.ok(&["hook", "log", "--days", "1"]);
    assert_eq!(
        log["counts"],
        json!({"main-edit":3,"read-edit":6,"store-edit":6,"protected-file":6,"agent-cwd":3})
    );
    assert_eq!(log["entries"].as_array().unwrap().len(), 24);
    let text = fs::read_to_string(s.root.join("config/hooks.jsonl")).unwrap();
    assert!(!text.contains("private-demo") && !text.contains("secret-contents"));
    fs::write(main.join(".git/MERGE_HEAD"), "merging").unwrap();
    let out = s.hook("claude", edit("claude", &s.cwd, &main.join("file")));
    assert!(out.status.success() && out.stdout.is_empty(), "{out:?}");
    fs::remove_file(main.join(".git/MERGE_HEAD")).unwrap();
    let id = s.cwd.file_name().unwrap().to_str().unwrap();
    fs::remove_dir_all(&read).unwrap();
    s.ok(&["workspace", "archive", id]);
    s.refuse(
        "claude",
        input("claude", &s.cwd, "claude"),
        &format!("ccm workspace unarchive {id}"),
    );
}

#[test]
fn global_codex_hook_checks_all_protected_files_but_scopes_launches_to_the_session() {
    let s = guarded();
    let outside = s.root.join("developer");
    fs::create_dir(&outside).unwrap();
    let call = |folder: &Path, tool: &Path, command: &str| {
        check(
            s.command("/bin/sh")
                .current_dir(folder)
                .args(["-c", &s.delivered("codex")]),
            &input("codex", tool, command),
        )
    };
    let deny = call(&outside, &outside, "cat ~/.private-demo");
    assert!(reason("codex", deny).contains("Ask the user"));
    let allow = call(&outside, &s.cwd, "cd read && codex");
    assert!(
        allow.status.success() && allow.stdout.is_empty(),
        "{allow:?}"
    );
    assert!(reason("codex", call(&s.cwd, &outside, "claude")).contains("workspace ls"));
    let other = s.root.join("other's [kit]");
    s.ok(&[
        "space",
        "add",
        "second",
        "--root",
        other.to_str().unwrap(),
        "--harness",
        s.root.join("kit.git").to_str().unwrap(),
    ]);
    let settings = s.delivered("codex");
    fs::remove_file(s.root.join(".codex/ccm-guard.sh")).unwrap();
    for folder in [&other, &s.cwd] {
        assert!(reason("codex", call(folder, &outside, "pwd")).contains("terminal"));
    }
    for folder in [&outside, &s.root] {
        let out = call(folder, &s.cwd, "pwd");
        assert!(out.status.success() && out.stdout.is_empty(), "{out:?}");
    }
    fs::remove_file(s.root.join(".codex/ccm-roots.sh")).unwrap();
    assert!(reason("codex", call(&s.cwd, &outside, "pwd")).contains("terminal"));
    s.ok(&["space", "sync"]);
    assert_eq!(settings, s.delivered("codex"));
    fs::remove_file(s.root.join("ccm")).unwrap();
    assert!(reason("codex", call(&other, &outside, "pwd")).contains("terminal"));
    assert!(reason("codex", call(&s.cwd, &outside, "pwd")).contains("terminal"));
    for folder in [&outside, &s.root] {
        let allow = call(folder, &s.cwd, "pwd");
        assert!(
            allow.status.success() && allow.stdout.is_empty(),
            "{allow:?}"
        );
    }
    s.ok(&["space", "rm", "second"]);
    let allow = call(&other, &other, "pwd");
    assert!(
        allow.status.success() && allow.stdout.is_empty(),
        "{allow:?}"
    );
}

fn guard_error(s: &Sandbox, client: &str, payload: &[u8], cause: &str) {
    let out = check_bytes(
        s.cli().args(["hook", "pre-tool-use", client, "--json"]),
        payload,
    );
    assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
    let err = String::from_utf8(out.stderr).unwrap();
    let log = fs::read_to_string(s.root.join("config/hooks.jsonl")).unwrap();
    let last: Value = serde_json::from_str(log.lines().last().unwrap()).unwrap();
    assert_eq!(last["rule"], "guard-error");
    assert_eq!(last["client"], client);
    for message in [err.as_str(), last["reason"].as_str().unwrap()] {
        assert!(
            message.contains(cause) && message.contains("ccm space doctor"),
            "{message}"
        );
        assert!(!message.contains("payload-secret"), "{message}");
    }
}

#[test]
fn guard_failures_defer_to_the_wrapper_without_printing_a_decision() {
    let s = guarded();
    for client in CLIENTS {
        guard_error(&s, client, br#"{"payload-secret":"#, "event");
        guard_error(
            &s,
            client,
            br#"{"cwd":"/","command":"payload-secret"}"#,
            "tool name",
        );
    }
    let event = input("agy", &s.cwd, "echo payload-secret").to_string();
    let main = s
        .root
        .join("dev/repos")
        .join(s.registry()["spaces"]["dev"]["harness"].as_str().unwrap());
    fs::rename(main.join(".git/HEAD"), main.join(".git/saved")).unwrap();
    guard_error(&s, "agy", event.as_bytes(), "committed space.toml for dev");
    let registry = s.root.join("config/registry.json");
    fs::remove_file(&registry).unwrap();
    guard_error(&s, "agy", event.as_bytes(), "registry.json");
    fs::write(registry, "{").unwrap();
    guard_error(&s, "agy", event.as_bytes(), "registry.json");
}

#[test]
fn outside_sessions_skip_only_launch_checks_for_every_client() {
    let s = guarded();
    let outside = &s.root;
    let main = s
        .root
        .join("dev/repos")
        .join(s.registry()["spaces"]["dev"]["harness"].as_str().unwrap());
    for client in CLIENTS {
        let call = |event: Value| {
            check(
                s.cli()
                    .current_dir(outside)
                    .args(["hook", "pre-tool-use", client, "--json"]),
                &event,
            )
        };
        let allow = call(input(client, outside, "codex"));
        assert!(
            allow.status.success() && allow.stderr.is_empty(),
            "{allow:?}"
        );
        if client == "agy" {
            assert_eq!(
                serde_json::from_slice::<Value>(&allow.stdout).unwrap()["decision"],
                "allow"
            );
        } else {
            assert!(allow.stdout.is_empty());
        }
        for (path, hint) in [
            (main.join("file"), "main copy"),
            (s.cwd.join("read/app/file"), "read-only"),
            (s.root.join("config/registry.json"), "ccm workspace"),
            (s.root.join(".private-demo"), "Ask the user"),
        ] {
            assert!(reason(client, call(edit(client, outside, &path))).contains(hint));
        }
        assert!(reason(
            client,
            call(input(client, outside, "codex; rm -rf dev/repos"))
        )
        .contains("main copy"));
    }
}

#[test]
fn launch_scope_and_effective_tool_directory_are_independent() {
    let s = guarded();
    let claude = |project: &Path, event: Value| {
        check(
            s.cli().env("CLAUDE_PROJECT_DIR", project).args([
                "hook",
                "pre-tool-use",
                "claude",
                "--json",
            ]),
            &event,
        )
    };
    assert!(
        reason("claude", claude(&s.cwd, input("claude", &s.root, "codex")))
            .contains("workspace ls")
    );
    let allow = claude(&s.root, input("claude", &s.cwd, "cd read && codex"));
    assert!(
        allow.status.success() && allow.stdout.is_empty(),
        "{allow:?}"
    );
    let event = json!({"cwd":s.root,"tool_name":"Edit","tool_input":{"cwd":"config","file_path":"registry.json"}});
    assert!(reason("claude", claude(&s.cwd, event)).contains("ccm workspace"));
    let agy = |event: Value| {
        check(
            s.cli()
                .current_dir(&s.root)
                .args(["hook", "pre-tool-use", "agy", "--json"]),
            &event,
        )
    };
    let event = json!({"cwd":s.cwd,"toolCall":{"name":"run_command","args":{"cwd":s.root,"CommandLine":"codex"}}});
    assert!(reason("agy", agy(event)).contains("workspace ls"));
    guard_error(
        &s,
        "agy",
        br#"{"toolCall":{"name":"run_command","args":{"cwd":"/","CommandLine":"pwd"}}}"#,
        "cwd",
    );
}

#[test]
fn missing_scripts_give_native_recovery_without_shell_diagnostics() {
    let s = guarded();
    for (client, script) in [
        ("claude", s.root.join(".claude/ccm-guard.sh")),
        ("agy", s.root.join(".gemini/config/ccm-guard.sh")),
        ("codex", s.root.join(".codex/ccm-guard.sh")),
    ] {
        let command = s.delivered(client);
        assert_eq!(command.lines().count(), 1);
        assert!(command.contains("ccm-guard.sh") && !command.contains("timeout"));
        fs::remove_file(&script).unwrap();
        let text = reason(client, s.hook(client, input(client, &s.cwd, "pwd")));
        assert!(text.contains("ccm space sync"), "{text}");
        let roots = script.with_file_name("ccm-roots.sh");
        fs::remove_file(&roots).unwrap();
        let text = reason(client, s.hook(client, input(client, &s.cwd, "pwd")));
        assert!(text.contains("ccm space sync"), "{text}");
        s.ok(&["space", "sync"]);
        assert!(script.is_file());
    }
}

#[test]
fn delivered_commands_translate_broken_registry_missing_crash_and_timeout_into_native_refusals() {
    let s = guarded();
    fs::write(s.root.join("config/registry.json"), "{").unwrap();
    for client in CLIENTS {
        s.refuse(client, input(client, &s.cwd, "pwd"), "terminal");
    }
    let bin = s.root.join("ccm");
    fs::remove_file(&bin).unwrap();
    for mode in ["missing", "kill -KILL $$", "exec /bin/sleep 30"] {
        if mode != "missing" {
            fs::write(&bin, format!("#!/bin/sh\n{mode}\n")).unwrap();
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let out = check(
                    s.command("/bin/sh")
                        .current_dir(&s.root)
                        .args(["-c", &s.delivered("codex")]),
                    &input("codex", &s.cwd, "pwd"),
                );
                assert!(out.status.success() && out.stdout.is_empty(), "{out:?}");
            });
            for client in CLIENTS {
                let s = &s;
                scope.spawn(move || {
                    let text = reason(client, s.hook(client, input(client, &s.cwd, "pwd")));
                    assert!(
                        text.contains("terminal") && text.contains("ccm space doctor"),
                        "{text}"
                    );
                });
            }
        });
    }
    let log = s.ok(&["hook", "log"]);
    // One bad registry per client and four calls for each unavailable binary.
    assert_eq!(log["counts"]["guard-error"], 15, "{log}");
}

#[test]
fn effective_working_directory_patch_paths_and_non_edit_paths() {
    let s = guarded();
    s.refuse("agy",json!({"cwd":s.cwd,"toolCall":{"name":"run_command","args":{"CommandLine":"codex","Cwd":s.root}}}),"workspace ls");
    s.refuse("codex",json!({"cwd":s.root,"workspace_cwd":s.cwd,"tool_input":{"command":"cat ~/.private-demo"},"tool_name":"Bash"}),"Ask the user");
    for prefix in ["Add File", "Update File", "Delete File", "Move to"] {
        let event = json!({"cwd":s.cwd,"tool_name":"apply_patch","tool_input":{"command":format!("*** {prefix}: read/x@1/a")}});
        s.refuse("codex", event, "read-only");
    }
    for tool in ["Read", "Grep"] {
        s.refuse(
            "claude",
            json!({"cwd":s.cwd,"tool_name":tool,"tool_input":{"file_path":".private-demo"}}),
            "Ask the user",
        );
    }
    let event = json!({"cwd":s.cwd,"tool_name":"Write","tool_input":{"file_path":"notes.md","content":"example: cat ~/.private-demo"}});
    let out = s.hook("claude", event);
    assert!(out.status.success() && out.stdout.is_empty(), "{out:?}");
}

#[test]
fn main_copy_git_writes_and_agy_search_and_workflow_protected_files_are_refused() {
    let s = guarded();
    let main = s
        .root
        .join("dev/repos")
        .join(s.registry()["spaces"]["dev"]["harness"].as_str().unwrap());
    for sub in [
        "commit --no-verify -m bypass",
        "add space.toml",
        "pull",
        "revert HEAD",
        "am patch",
        "stash",
        "stash pop",
    ] {
        let cmd = format!("git -C {} {sub}", main.display());
        for client in CLIENTS {
            s.refuse(client, input(client, &s.cwd, &cmd), "ccm repo add kit");
        }
    }
    for sub in ["stash list", "stash show"] {
        let cmd = format!("git -C {} {sub}", main.display());
        let out = s.hook("claude", input("claude", &s.cwd, &cmd));
        assert!(out.status.success() && out.stdout.is_empty(), "{sub}: {out:?}");
    }
    fs::write(main.join(".git/MERGE_HEAD"), "merging").unwrap();
    let out = s.hook(
        "claude",
        input(
            "claude",
            &s.cwd,
            &format!("git -C {} commit --no-edit", main.display()),
        ),
    );
    assert!(out.status.success() && out.stdout.is_empty(), "{out:?}");
    fs::remove_file(main.join(".git/MERGE_HEAD")).unwrap();

    for event in [
        json!({"cwd":s.cwd,"toolCall":{"name":"grep_search","args":{"SearchPath":s.root.join(".private-demo"),"Query":"token"}}}),
        json!({"cwd":s.cwd,"toolCall":{"name":"grep_search","args":{"SearchPath":s.cwd,"Query":".private-demo"}}}),
        json!({"cwd":s.cwd,"toolCall":{"name":"find_by_name","args":{"SearchDirectory":"~/.private-demo","Pattern":"*"}}}),
        json!({"cwd":s.cwd,"toolCall":{"name":"run_workflow","args":{"ScriptPath":s.root.join(".private-demo")}}}),
        json!({"cwd":s.cwd,"toolCall":{"name":"run_workflow","args":{"Script":"open('/tmp/.private-demo').read()"}}}),
    ] {
        s.refuse("agy", event, "Ask the user");
    }
    for event in [
        json!({"cwd":s.cwd,"toolCall":{"name":"grep_search","args":{"SearchPath":s.cwd,"Query":"fn main"}}}),
        json!({"cwd":s.cwd,"toolCall":{"name":"find_by_name","args":{"SearchDirectory":s.cwd,"Pattern":"*.rs"}}}),
        json!({"cwd":s.cwd,"toolCall":{"name":"run_workflow","args":{"ScriptPath":s.cwd.join("flow.py")}}}),
        json!({"cwd":s.cwd,"toolCall":{"name":"run_workflow","args":{"Script":"print('ok')"}}}),
    ] {
        let out = s.hook("agy", event);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            serde_json::from_slice::<Value>(&out.stdout).unwrap()["decision"],
            "allow"
        );
    }
}

#[test]
fn unreadable_committed_protection_rules_report_the_space_for_every_client() {
    let s = guarded();
    let main = s
        .root
        .join("dev/repos")
        .join(s.registry()["spaces"]["dev"]["harness"].as_str().unwrap());
    fs::write(main.join("space.toml"), "protected_files = [").unwrap();
    let commit = s
        .command("git")
        .current_dir(main)
        .args([
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.org",
            "commit",
            "--no-verify",
            "-qm",
            "invalid config",
            "--",
            "space.toml",
        ])
        .output()
        .unwrap();
    assert!(commit.status.success(), "{commit:?}");
    for client in CLIENTS {
        for event in [
            input(client, &s.cwd, "cat ~/.private-demo"),
            edit(client, &s.cwd, &s.cwd.join("notes")),
        ] {
            guard_error(
                &s,
                client,
                event.to_string().as_bytes(),
                "committed space.toml for dev",
            );
        }
    }
    assert_eq!(s.ok(&["hook", "log"])["counts"]["guard-error"], 6);
}

#[path = "guard_matrix.rs"]
mod matrix;
