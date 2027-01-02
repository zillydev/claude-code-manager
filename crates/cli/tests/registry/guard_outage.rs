use super::*;

impl Sandbox {
    fn guard_scripts(&self) -> [PathBuf; 4] {
        [
            self.root.join(".claude/ccm-guard.sh"),
            self.root.join(".codex/ccm-guard.sh"),
            self.root.join(".gemini/config/ccm-guard.sh"),
            self.plugin_const("SCRIPT").into(),
        ]
    }

    /// macOS 26 and older ship no `timeout`, which a newer Mac stands in for by pointing the scripts at a missing one.
    fn remove_timeout(&self) {
        for script in self.guard_scripts() {
            let text = fs::read_to_string(&script).unwrap();
            assert!(text.contains("/usr/bin/timeout"), "{script:?}");
            fs::write(&script, text.replace("/usr/bin/timeout", "/missing")).unwrap();
        }
    }

    fn replace_ccm(&self, body: &str) {
        let bin = self.root.join("ccm");
        fs::remove_file(&bin).unwrap();
        fs::write(&bin, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn a_killed_ccm_leaves_no_shell_diagnostics_in_any_sh() {
    let s = guarded();
    s.replace_ccm("kill -KILL $$");
    let shells = ["/bin/sh", "/bin/dash", "/bin/bash"];
    let mut runs = 0;
    for timeout in [true, false] {
        if !timeout {
            s.remove_timeout();
        }
        for shell in shells.iter().filter(|shell| Path::new(shell).exists()) {
            for script in s.guard_scripts() {
                let out = check(s.command(shell).arg(&script), &json!({"cwd":s.cwd}));
                assert!(
                    out.stderr.is_empty(),
                    "timeout: {timeout} {shell} {script:?} {out:?}"
                );
                runs += 1;
            }
        }
    }
    let log = s.ok(&["hook", "log"]);
    let rows = log["entries"].as_array().unwrap();
    assert_eq!(rows.len(), runs, "{log}");
    for row in rows {
        assert_eq!(row["reason"], "ccm unavailable (status 137)", "{row}");
    }
}

#[test]
fn guards_decide_and_time_out_on_a_system_without_timeout() {
    let s = guarded();
    s.remove_timeout();
    s.allow("pwd");
    for client in CLIENTS {
        let event = input(client, &s.cwd, "cat ~/.private-demo");
        s.refuse(client, event, "Ask the user");
    }
    let unavailable = || {
        std::thread::scope(|scope| {
            for client in CLIENTS {
                let event = input(client, &s.cwd, "pwd");
                let s = &s;
                scope.spawn(move || s.refuse(client, event, "ccm guard unavailable"));
            }
        });
    };
    s.replace_ccm("exec /bin/sleep 30");
    unavailable();
    fs::remove_file(s.root.join("ccm")).unwrap();
    unavailable();
    let log = s.ok(&["hook", "log"]);
    let count = |status: &str| log.to_string().matches(status).count();
    assert_eq!((count("status 124"), count("status 127")), (4, 4), "{log}");
}

#[test]
fn a_users_perl_options_do_not_reach_the_guard() {
    let s = guarded();
    s.remove_timeout();
    for client in CLIENTS {
        let hook = |command: &str| {
            check(
                s.command("/bin/sh")
                    .env("PERL5OPT", "-MNo::Such::Module")
                    .args(["-c", &s.delivered(client)]),
                &input(client, &s.cwd, command),
            )
        };
        let refusal = reason(client, hook("cat ~/.private-demo"));
        assert!(refusal.contains("Ask the user"), "{client} {refusal}");
        let allow = hook("pwd");
        assert!(
            allow.status.success() && allow.stderr.is_empty(),
            "{client} {allow:?}"
        );
        if matches!(client, "agy" | "opencode") {
            let reply: Value = serde_json::from_slice(&allow.stdout).unwrap();
            assert_eq!(reply["decision"], "allow", "{client}");
        } else {
            assert!(allow.stdout.is_empty(), "{client} {allow:?}");
        }
    }
}
