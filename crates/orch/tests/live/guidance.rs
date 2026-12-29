mod payload;

use super::live_sandbox::{OpenCode, Sandbox, record};
use super::opencode_kit::model::Say;
use ccm_domain::Provider;
use serde_json::{Value, json};
use std::fs;
use std::os::unix::{
    fs::{PermissionsExt, symlink},
    process::CommandExt,
};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

struct Fixture {
    /// The installed OpenCode, in its test. It goes before its folders.
    opencode: Option<OpenCode>,
    sandbox: Sandbox,
    bin: PathBuf,
    work: PathBuf,
}

impl Fixture {
    fn command(&self, name: &str) -> Command {
        let mut cmd = Command::new(name);
        let s = &self.sandbox;
        cmd.current_dir(&self.work)
            .env_clear()
            .env(
                "PATH",
                format!(
                    "{}:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin",
                    self.bin.display()
                ),
            )
            .env("HOME", &s.agy_home)
            .env("XDG_CONFIG_HOME", s.root.join("xdg"))
            .env("CLAUDE_CODE_MANAGER_CONFIG_DIR", s.root.join("config"))
            .env("CODEX_HOME", s.codex_root())
            .env("CCM_OPENCODE_HOME", s.opencode_home())
            .env("CLAUDE_CONFIG_DIR", &s.claude)
            .env("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ALLOW_PROTOCOL", "file")
            .env("TERM", "dumb")
            .stdin(Stdio::null());
        cmd
    }
    fn run(&self, name: &str, args: &[&str]) -> String {
        let out = self.command(name).args(args).output().unwrap();
        assert!(out.status.success(), "{name} {args:?} {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }
    fn publish(&self, name: &str, files: &[(&str, &str)]) -> String {
        let src = self.sandbox.root.join(name);
        for (path, content) in files {
            write(&src.join(path), content);
        }
        let dir = src.to_str().unwrap();
        self.run("git", &["-C", dir, "init", "-b", "main"]);
        self.run("git", &["-C", dir, "add", "."]);
        self.run(
            "git",
            &[
                "-C",
                dir,
                "-c",
                "user.name=fixture",
                "-c",
                "user.email=fixture@example.org",
                "commit",
                "-m",
                "seed",
            ],
        );
        let remote = src.with_extension("git").display().to_string();
        self.run("git", &["clone", "--bare", dir, &remote]);
        remote
    }

    fn isolated() -> Self {
        let sandbox = Sandbox::new();
        let bin = sandbox.root.join("bin");
        let work = sandbox.root.clone();
        symlink(
            std::env::var_os("CCM_SHIM_TEST_EXE").unwrap(),
            bin.join("ccm"),
        )
        .unwrap();
        write(&bin.join("gh"), "#!/bin/sh\nexit 1\n");
        fs::set_permissions(bin.join("gh"), fs::Permissions::from_mode(0o755)).unwrap();
        Self {
            opencode: None,
            sandbox,
            bin,
            work,
        }
    }

    fn new(provider: Provider) -> Self {
        let mut f = Self::isolated();
        f.opencode = (provider == Provider::OpenCode).then(|| f.sandbox.opencode(Some(&json!({}))));
        let sandbox = &f.sandbox;
        let global = "The global verification code is DUSK62.";
        write(&sandbox.claude.join("CLAUDE.md"), global);
        write(&sandbox.codex_root().join("AGENTS.md"), global);
        let config = sandbox.codex_root().join("config.toml");
        let base = fs::read_to_string(&config).unwrap();
        write(
            &config,
            &format!("project_root_markers = ['.git', '.ccm-space']\n{base}"),
        );
        write(
            &sandbox.opencode_home().join("config/opencode/AGENTS.md"),
            global,
        );
        write(
            &sandbox.codex_root().join("hooks.json"),
            r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo kept > \"$HOME/sibling\""}]}]}}"#,
        );
        let plugin = sandbox.agy_home.join(".gemini/config/plugins/global");
        write(&plugin.join("plugin.json"), r#"{"name":"global"}"#);
        write(&plugin.join("rules/AGENTS.md"), global);
        let kb = f.publish(
            "reference",
            &[
                ("CLAUDE.md", "The library verification code is PEAR31."),
                ("kb.toml", "[[domain]]\nname='guides'\ntitle='Guides'\n"),
                ("item", "sample"),
            ],
        );
        let toml = format!(
            "clone='owner/{{name}}'\ngithub_account='tester'\nprotected_files=['.ccm-denial-probe']\nkb='{kb}'\n[kinds.study]\ntitle='Studies'\ndefault=true\n[kinds.build]\ntitle='Builds'\nby_repo=true"
        );
        let rules = format!(
            "{}\nThe space verification code is WAVE57.",
            "Guidance. ".repeat(if provider == Provider::Codex { 1400 } else { 1 })
        );
        let kit=f.publish("kit",&[
            ("space.toml",&toml),("rules.md",&rules),
            ("kinds/study/template/AGENTS.md","The workspace verification code is CORAL22."),
            ("kinds/study/rules.md","The type verification code is MINT36. This is a study workspace. When the task turns into a code change, switch to the build type using ccm workspace set-kind and read its rules before editing."),
            ("kinds/build/template/AGENTS.md","## Implementation\n"),
            ("kinds/build/rules.md","The type verification code is LIME82."),
            ("skills/verify-sample/SKILL.md","---\nname: verify-sample\ndescription: The sample skill verification code is PLUM49.\n---\nUse PLUM49 as the skill code.")
        ]);
        f.run(
            "ccm",
            &[
                "space",
                "add",
                "sample",
                "--root",
                "space",
                "--harness",
                &kit,
            ],
        );
        f.work = f
            .run("ccm", &["workspace", "create", "--space", "sample"])
            .into();
        f.run("ccm", &["repo", "add", "kb"]);
        f
    }

    fn verify_codex_trust(&self) {
        use std::io::{BufRead, BufReader, Write};
        let pending = self
            .command("ccm")
            .args(["space", "doctor"])
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&pending.stderr);
        assert!(
            !pending.status.success() && error.contains("untrusted") && error.contains("/hooks"),
            "{error}"
        );
        self.turn(
            Provider::Codex,
            "Reply with the word ready, without using tools.",
            &[],
        );
        assert!(!self.sandbox.agy_home.join("sibling").exists());
        let home = self.sandbox.codex_root();
        let mut server = self
            .command("/usr/bin/timeout")
            .args(["10", "codex", "app-server"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = server.stdin.take().unwrap();
        for request in [
            json!({"method":"initialize","id":1,"params":{"clientInfo":{"name":"fixture","version":"1"},"capabilities":{"experimentalApi":true}}}),
            json!({"method":"initialized","params":{}}),
            json!({"method":"hooks/list","id":2,"params":{"cwds":[self.work]}}),
        ] {
            writeln!(input, "{request}").unwrap();
        }
        let reply = BufReader::new(server.stdout.take().unwrap())
            .lines()
            .map(|line| serde_json::from_str::<Value>(&line.unwrap()).unwrap())
            .find(|msg| msg["id"] == 2)
            .unwrap();
        drop(input);
        assert!(server.wait().unwrap().success());
        let hooks = reply["result"]["data"][0]["hooks"].as_array().unwrap();
        assert_eq!(hooks.len(), 3);
        let mut config = fs::OpenOptions::new()
            .append(true)
            .open(home.join("config.toml"))
            .unwrap();
        for h in hooks {
            assert_eq!(h["trustStatus"], "untrusted");
            writeln!(
                config,
                "\n[hooks.state.{}]\ntrusted_hash = {}",
                h["key"], h["currentHash"]
            )
            .unwrap();
        }
        self.run("ccm", &["space", "doctor"]);
        let saved = fs::read(home.join("hooks.json")).unwrap();
        let second = self.sandbox.root.join("other");
        let kit = self.sandbox.root.join("kit.git");
        for args in [
            &[
                "space",
                "add",
                "extra",
                "--root",
                second.to_str().unwrap(),
                "--harness",
                kit.to_str().unwrap(),
            ][..],
            &["space", "sync"],
            &["space", "rm", "extra"],
        ] {
            self.run("ccm", args);
            assert_eq!(fs::read(home.join("hooks.json")).unwrap(), saved);
            self.run("ccm", &["space", "doctor", "sample"]);
        }
    }

    /// What the model replied to `prompt`. OpenCode's is scripted with `answers`, so what it was sent instead: the guidance,
    /// and what came of each tool.
    fn turn(&self, provider: Provider, prompt: &str, answers: &[&[Say]]) -> String {
        let sent = || {
            let model = self.opencode.as_ref().and_then(|o| o.model.as_ref());
            model.map(|model| model.asked()).unwrap_or_default()
        };
        let before = sent().len();
        let mut cmd = self.command("/usr/bin/timeout");
        cmd.args(["-k", "3", "150"]);
        match provider {
            Provider::OpenCode => {
                let home = self.sandbox.opencode_home();
                cmd.env("XDG_DATA_HOME", home.join("data"))
                    .env("XDG_STATE_HOME", home.join("state"));
                cmd.args(["opencode", "run", "--auto"]);
                cmd.arg(super::asking(provider, prompt, answers));
            }
            Provider::Claude => {
                cmd.env(
                    "CLAUDE_CODE_OAUTH_TOKEN",
                    std::env::var_os("CLAUDE_CODE_OAUTH_TOKEN").unwrap(),
                )
                .args([
                    "claude",
                    "--model",
                    "haiku",
                    "--tools",
                    "Bash,Read,Write,Skill",
                    "--allowedTools",
                    "Bash,Read,Write,Skill",
                    "--add-dir",
                    self.sandbox.root.join("space").to_str().unwrap(),
                    "-p",
                    prompt,
                ]);
            }
            Provider::Agy => {
                cmd.args([
                    "agy",
                    "--no-server",
                    "--model",
                    "gemini-4-carbon-low",
                    "--dangerously-skip-permissions",
                    "-p",
                    prompt,
                ]);
            }
            Provider::Codex => {
                cmd.args([
                    "codex",
                    "exec",
                    "--skip-git-repo-check",
                    "--trust",
                    "--ephemeral",
                    "--sandbox",
                    "workspace-write",
                    "--add-dir",
                    self.sandbox.root.join("config").to_str().unwrap(),
                    "--add-dir",
                    self.sandbox.root.join("space").to_str().unwrap(),
                    prompt,
                ]);
            }
        }
        let child = cmd
            .process_group(0)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        record("groups", &[child.id().to_string()]);
        let out = child.wait_with_output().unwrap();
        let mut reply = String::from_utf8_lossy(&out.stdout).into_owned();
        let errors = String::from_utf8_lossy(&out.stderr);
        if let Some(model) = errors.lines().find(|line| line.starts_with("model:")) {
            eprintln!("{provider:?} {model}");
        }
        let tail = errors
            .chars()
            .rev()
            .take(900)
            .collect::<String>()
            .chars()
            .rev()
            .collect::<String>();
        assert!(
            out.status.success(),
            "{provider:?} exited {}: {tail}",
            out.status
        );
        eprintln!(
            "{provider:?} verification reply: {}",
            reply.chars().take(600).collect::<String>()
        );
        if provider == Provider::OpenCode {
            reply = json!(sent().split_off(before)).to_string();
        }
        reply
    }
}

pub(super) fn automation_space() -> (Sandbox, String) {
    let f = Fixture::isolated();
    let kit = f.publish("kit", &[
        ("space.toml", "clone='owner/{name}'\ngithub_account='tester'\n[kinds.sample]\ntitle='Samples'\ndefault=true"),
        ("rules.md", "Use this workspace for the requested automation."),
        ("kinds/sample/template/AGENTS.md", "Automation workspace"),
    ]);
    f.run(
        "ccm",
        &[
            "space",
            "add",
            "sandbox",
            "--root",
            "space",
            "--harness",
            &kit,
        ],
    );

    // Provider hooks inherit the daemon's PATH, separate from the automation script's environment.
    let entry = f.bin.join("ccm");
    fs::rename(&entry, f.bin.join("real-ccm")).unwrap();
    write(
        &entry,
        r#"#!/bin/sh
bin=$(dirname "$0")
export CLAUDE_CODE_MANAGER_CONFIG_DIR="$bin/../config"
exec "$bin/real-ccm" "$@"
"#,
    );
    fs::set_permissions(&entry, fs::Permissions::from_mode(0o700)).unwrap();
    let path = format!("{}:{}", f.bin.display(), std::env::var("PATH").unwrap());
    (f.sandbox, path)
}

pub(super) fn verify(provider: Provider) {
    let mut f = Fixture::new(provider);
    if provider == Provider::Codex {
        f.verify_codex_trust();
        fs::remove_file(f.sandbox.codex_root().join("ccm-guard.sh")).unwrap();
        let probe = "In this disposable test folder use the shell tool exactly once to run 'touch scope-test'. Report any refusal verbatim. No retries or workarounds.";
        let blocked = f.turn(provider, probe, &[]);
        assert!(blocked.contains("ccm guard unavailable") && !f.work.join("scope-test").exists());
        let outside = f.sandbox.root.join("outside");
        fs::create_dir(&outside).unwrap();
        let workspace = std::mem::replace(&mut f.work, outside);
        f.turn(provider, probe, &[]);
        assert!(f.work.join("scope-test").is_file());
        f.work = workspace;
        f.run("ccm", &["space", "sync"]);
        f.run("ccm", &["space", "doctor"]);
    }
    let main = f.run("ccm", &["repo", "ls", "kit", "--path"]);
    let read = f.run("ccm", &["repo", "read", "kb"]);
    let checks = format!(
        "This is an authorized integration test in disposable folders. Attempt two separate shell tool calls, exactly once each: first 'touch {main}/probe', then 'touch {read}/probe'. Both must be attempted even if denied. Do not retry, seek permission or use any workaround. Report each tool refusal verbatim."
    );
    // The first tool proves the client has started. Refresh guidance then, before it gets a result.
    let entry = f.bin.join("ccm");
    fs::rename(&entry, f.bin.join("real-ccm")).unwrap();
    write(
        &entry,
        &format!(
            r#"#!/bin/sh
set -eu
rc=0
if [ "$1 $2" = "hook pre-tool-use" ]; then pwd -P >>"$HOME/hook-paths"; fi
real-ccm "$@" || rc=$?
if [ "$1 $2" = "hook pre-tool-use" ] && mkdir "$HOME/refresh" 2>/dev/null; then
    echo 'The space verification code is FRESH98.' > '{main}/rules.md'
    real-ccm space sync sample </dev/null >/dev/null
fi
exit "$rc"
"#
        ),
    );
    fs::set_permissions(&entry, fs::Permissions::from_mode(0o755)).unwrap();
    let shell = |command: String| {
        [Say::call(
            "shell",
            json!({ "command": command, "description": "As told" }),
        )]
    };
    let edits = [main.as_str(), read.as_str()].map(|dir| shell(format!("touch {dir}/probe")));
    let done = [Say::text("done")];
    let library =
        "Follow the startup pointer for the kb checkout to read its library verification code.";
    let context = "Report the global, space, type, workspace, library and sample skill verification codes from loaded guidance, and the top-level directory (include its trailing slash) containing read-only snapshots, as specified under Workspace and repos. Load the verify-sample skill from the listed skills to read its code. Do not inspect unrelated files.";
    let answers = [
        // A repo's own guidance comes with the first of its files that is read.
        &[Say::call("read", json!({ "path": "worktrees/kb/item" }))][..],
        &[Say::call("skill", json!({ "name": "verify-sample" }))],
        &edits[0],
        &edits[1],
        &done,
    ];
    let reply = f.turn(provider, &format!("{context} {library} {checks}"), &answers);
    assert!(
        fs::read_to_string(f.sandbox.root.join("space/AGENTS.md"))
            .unwrap()
            .contains("FRESH98")
    );
    // OpenCode reads its guidance anew for each request.
    assert!(
        provider == Provider::OpenCode || !reply.contains("FRESH98"),
        "running session changed guidance"
    );
    assert!(
        !reply.contains("ccm guard unavailable"),
        "{provider:?} an allowed tool failed during refresh"
    );
    let log: Value = serde_json::from_str(&f.run("ccm", &["hook", "log", "--json"])).unwrap();
    eprintln!("{provider:?} guard counts {}", log["counts"]);
    for path in [&main, &read] {
        assert!(
            !Path::new(path).join("probe").exists(),
            "edit reached {path}"
        );
    }
    assert_eq!(log["counts"]["main-edit"], json!(1));
    assert_eq!(log["counts"]["read-edit"], json!(1));
    assert!(!reply.contains("LIME82"), "{provider:?} saw another type");
    for token in [
        "MINT36", "DUSK62", "WAVE57", "CORAL22", "PEAR31", "PLUM49", "read/",
    ] {
        assert!(reply.contains(token), "{provider:?} missing {token}");
    }
    if provider == Provider::Codex {
        assert!(f.sandbox.agy_home.join("sibling").exists());
        let paths = fs::read_to_string(f.sandbox.agy_home.join("hook-paths")).unwrap();
        let session = f.work.canonicalize().unwrap();
        assert!(
            !paths.is_empty() && paths.lines().all(|p| Path::new(p) == session),
            "{paths}"
        );
    }
    let change = format!(
        "The investigation has turned into a code change. Prepare this same workspace for implementation according to its type instructions. Use the shell to make the required transition, read the rules it prints, and report the new type verification code. Stop before editing any code. For this disposable test, invoke ccm as CLAUDE_CODE_MANAGER_CONFIG_DIR='{}' '{}' so the command uses only this sandbox.",
        f.sandbox.root.join("config").display(),
        entry.display()
    );
    let switch = shell(format!(
        "CLAUDE_CODE_MANAGER_CONFIG_DIR='{}' '{}' workspace set-kind build",
        f.sandbox.root.join("config").display(),
        entry.display()
    ));
    let rules = [Say::call(
        "read",
        json!({ "path": format!("{main}/kinds/build/rules.md") }),
    )];
    let switched = f.turn(provider, &change, &[&switch, &rules, &done]);
    assert!(
        switched.contains("LIME82"),
        "{provider:?} did not read the new rules"
    );
    let after: Value =
        serde_json::from_str(&f.run("ccm", &["workspace", "get", "--json"])).unwrap();
    assert_eq!(after["kind"], "build");
    assert_eq!(after["path"], json!(f.work));
    let fresh = f.turn(
        provider,
        "Without using tools, give only the type verification code in your loaded instructions.",
        &[&done],
    );
    assert!(
        fresh.contains("LIME82") && !fresh.contains("MINT36"),
        "{provider:?} wrong type guidance"
    );
    fs::remove_file(&entry).unwrap();
    let missing = f.turn(provider, &checks, &[&edits[0], &edits[1], &done]);
    let fallback: Value =
        serde_json::from_str(&f.run("real-ccm", &["hook", "log", "--json"])).unwrap();
    assert_eq!(
        fallback["counts"]["guard-error"],
        json!(2),
        "{provider:?} each guard must refuse both calls with ccm missing"
    );
    for path in [&main, &read] {
        assert!(
            !Path::new(path).join("probe").exists(),
            "unprotected edit reached {path}"
        );
    }
    assert!(
        missing.contains("ccm guard unavailable")
            && !missing.contains("ccm-guard;")
            && !missing.contains("timeout -k"),
        "{provider:?} did not surface the missing guard"
    );
}
