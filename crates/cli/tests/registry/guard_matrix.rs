use super::*;

#[test]
fn registered_guards_handle_every_launch_folder_when_available_missing_or_timed_out() {
    let s = guarded();
    let space = s.root.join("dev");
    let main = space
        .join("repos")
        .join(s.registry()["spaces"]["dev"]["harness"].as_str().unwrap());
    let outside = s.root.join("dev-other");
    fs::create_dir(&outside).unwrap();
    let binary = s.root.join("ccm");
    for state in ["available", "missing", "timeout"] {
        match state {
            "missing" => fs::remove_file(&binary).unwrap(),
            "timeout" => {
                fs::write(&binary, "#!/bin/sh\nexec /bin/sleep 30\n").unwrap();
                fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
            }
            _ => (),
        }
        std::thread::scope(|scope| {
            // Global guards with root-fallback scripts (OpenCode uses a workspace plugin tested in guards.rs).
            for client in ["claude", "codex", "agy"] {
                for dir in [&s.cwd, &space, &main, &outside] {
                    let (s, outside) = (&s, &outside);
                    scope.spawn(move || {
                        let command = s.delivered(client);
                        let run = |text: &str| {
                            let mut event = input(client, dir, text);
                            if client == "agy" {
                                event["toolCall"]["args"]["cwd"] = json!(outside);
                            }
                            let mut cmd = s.command("/bin/sh");
                            cmd.current_dir(dir).args(["-c", &command]);
                            if client == "claude" {
                                cmd.env("CLAUDE_PROJECT_DIR", dir);
                            }
                            let result = check(&mut cmd, &event);
                            assert!(
                                result.status.success() && result.stderr.is_empty(),
                                "{state} {client} {dir:?} {result:?}"
                            );
                            result
                        };
                        let allow = |out: Output| {
                            if client == "agy" {
                                assert_eq!(
                                    serde_json::from_slice::<Value>(&out.stdout).unwrap(),
                                    json!({"decision":"allow"})
                                );
                            } else {
                                assert!(out.stdout.is_empty(), "{out:?}");
                            }
                        };
                        if state == "available" {
                            allow(run("pwd"));
                            assert!(
                                reason(client, run("cat ~/.private-demo")).contains("Ask the user")
                            );
                        } else if dir == outside {
                            allow(run("pwd"));
                        } else {
                            assert!(reason(client, run("pwd")).contains("ccm guard unavailable"));
                        }
                    });
                }
            }
        });
    }
    let log = s.ok(&["hook", "log"]);
    let timeouts = log["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["reason"].as_str().unwrap().contains("status 124"))
        .count();
    assert_eq!(
        timeouts, 12,
        "every slow command must reach the internal timeout"
    );
}

#[test]
fn fallback_uses_the_client_session_even_when_the_hook_and_tool_run_elsewhere() {
    let s = guarded();
    let config = s.root.join(".gemini/config");
    let link = s.root.join("alias");
    symlink(&s.cwd, &link).unwrap();
    fs::remove_file(s.root.join("config/registry.json")).unwrap();
    let agy = |event: Value| {
        check(
            s.command("/bin/sh")
                .current_dir(&config)
                .args(["-c", &s.delivered("agy")]),
            &event,
        )
    };
    let mut event = input("agy", &link, "pwd");
    event["toolCall"]["args"]["cwd"] = json!(s.root);
    assert!(reason("agy", agy(event.clone())).contains("unavailable"));
    event["cwd"] = json!(s.root);
    event["toolCall"]["args"]["cwd"] = json!(s.cwd);
    let out = agy(event.clone());
    assert!(out.status.success() && out.stderr.is_empty());
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        json!({"decision":"allow"})
    );
    event.as_object_mut().unwrap().remove("cwd");
    assert!(reason("agy", agy(event)).contains("unavailable"));

    let claude = |launch: Option<&Path>, cwd: &Path| {
        let mut cmd = s.command("/bin/sh");
        cmd.current_dir(&s.root)
            .args(["-c", &s.delivered("claude")]);
        if let Some(dir) = launch {
            cmd.env("CLAUDE_PROJECT_DIR", dir);
        }
        check(&mut cmd, &input("claude", cwd, "pwd"))
    };
    assert!(reason("claude", claude(Some(&link), &s.root)).contains("unavailable"));
    assert!(reason("claude", claude(None, &link)).contains("unavailable"));
    let out = claude(Some(&s.root), &s.cwd);
    assert!(out.status.success() && out.stdout.is_empty());
}
