//! One session walked through every live verb by the real binary, with the exit code each outcome leaves.

use claude_code_manager_orch::protocol::{Response, SendAction, State, Wake};

use crate::{stderr, stdout, Env};

fn report(response: Response) -> claude_code_manager_orch::protocol::WaitReport {
    match response {
        Response::Waited(report) => report,
        other => panic!("not a wait report: {other:?}"),
    }
}

fn assert_read(env: &Env, command: &str, id: &str, turn: usize, reply: &str) {
    assert_eq!(command, format!("ccm session read {id} --from {turn}"));
    let args: Vec<_> = command.split_whitespace().skip(1).collect();
    let read = env.run(&args);
    assert_eq!(read.status.code(), Some(0), "{}", stderr(&read));
    assert!(
        stdout(&read).contains(reply),
        "{command}: {}",
        stdout(&read)
    );
}

#[test]
fn spawn_wait_send_answer_stop_and_close_leave_their_exit_codes() {
    let env = Env::sandboxed();
    let spawn = env.run(&[
        "session",
        "spawn",
        "--provider",
        "claude",
        "--model",
        "stand-in",
        "--effort",
        "high",
        "hello",
    ]);
    assert_eq!(spawn.status.code(), Some(0), "{}", stderr(&spawn));
    let id = stdout(&spawn).trim().to_owned();
    assert_eq!(id.len(), 36, "spawn prints the session id alone: {id:?}");
    assert!(stderr(&spawn).contains(&format!("next: ccm session wait {id}")));

    let waited = env.run(&["session", "wait", &id, "--json"]);
    assert_eq!(waited.status.code(), Some(0), "{}", stderr(&waited));
    let json: serde_json::Value = serde_json::from_slice(&waited.stdout).unwrap();
    let session = &json["sessions"][0];
    assert_eq!(session["state"], "idle");
    assert_eq!(session["wake"], "done");
    assert_read(
        &env,
        session["read"].as_str().unwrap(),
        &id,
        1,
        "echo: hello",
    );
    assert!(
        session.get("reply").is_none() && session.get("truncated").is_none(),
        "wait must omit both preview fields, even when a reply is available: {json}"
    );

    let sent = env.run_with_stdin(&["session", "send", &id, "-"], "from stdin\n");
    assert_eq!(
        (sent.status.code(), stdout(&sent).trim()),
        (Some(0), format!("{id}: started a turn").as_str())
    );
    let waited = env.run(&["session", "wait", &id]);
    assert_eq!(waited.status.code(), Some(0));
    let human = stdout(&waited);
    let command = human
        .strip_prefix(&format!("{id} · claude · idle — turn done\n  read: "))
        .unwrap()
        .trim_end();
    assert_read(&env, command, &id, 3, "echo: from stdin");

    std::fs::write(env.path("ask.txt"), "ask").unwrap();
    let (_, sent) = env.json(&[
        "session",
        "send",
        &id,
        "--file",
        &env.path("ask.txt").display().to_string(),
    ]);
    assert_eq!(
        sent,
        Response::Sent {
            session: id.clone(),
            action: SendAction::Started
        }
    );
    let (code, waited) = env.json(&["session", "wait", &id]);
    let card = report(waited).sessions[0].card.clone().unwrap();
    assert!(
        code == 2 && card.request.ends_with("-perm-1") && card.kind == "permission",
        "{card:?}"
    );
    let stale = env.run(&["session", "answer", &id, "perm-1", "--allow"]);
    assert_eq!(stale.status.code(), Some(1));
    assert!(stderr(&stale).contains("stale"), "{}", stderr(&stale));
    let (code, answered) = env.json(&["session", "answer", &id, &card.request, "--allow"]);
    assert_eq!(
        (code, answered),
        (
            0,
            Response::Answered {
                session: id.clone(),
                request: card.request.clone()
            }
        )
    );
    let (code, waited) = env.json(&["session", "wait", &id]);
    let r = report(waited);
    assert_eq!((code, r.sessions[0].wake), (0, Wake::Done));
    assert_read(&env, &r.sessions[0].read, &id, 5, "allowed");

    env.run(&["session", "send", &id, "hang"]);
    let (code, waited) = env.json(&["session", "wait", &id, "--timeout", "300ms"]);
    assert_eq!(
        (code, report(waited).sessions[0].wake),
        (124, Wake::Timeout)
    );
    let (code, stopped) = env.json(&["session", "stop", &id]);
    assert!(
        code == 0 && matches!(stopped, Response::Stopped { .. }),
        "{stopped:?}"
    );
    let (code, waited) = env.json(&["session", "wait", &id]);
    assert_eq!(
        (code, report(waited).sessions[0].wake),
        (0, Wake::Done),
        "a stopped turn is done"
    );

    env.run(&["session", "send", &id, "crash"]);
    let (code, waited) = env.json(&["session", "wait", &id]);
    let r = report(waited);
    assert_eq!(
        (code, r.sessions[0].wake, r.sessions[0].state),
        (3, Wake::HostDied, State::Failed)
    );

    let resumed = env.run(&["session", "send", &id, "again"]);
    assert_eq!(
        stdout(&resumed).trim(),
        format!("{id}: resumed the session from its file and started a turn")
    );
    assert_eq!(env.json(&["session", "wait", &id]).0, 0);
    let listing = stdout(&env.run(&["session", "ls"]));
    assert!(
        listing.contains(&id) && listing.contains("idle") && listing.contains("stand-in/high"),
        "{listing}"
    );
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        let (_, Response::Listing(live)) = env.json(&["session", "ls"]) else {
            panic!("expected the live session listing");
        };
        assert!(
            live.worker_bytes > 0 && live.sessions[0].rss_bytes == Some(live.worker_bytes),
            "the only warm session's group must account for all worker memory: {live:?}"
        );
    }
    let (code, closed) = env.json(&["session", "close", "--all"]);
    assert_eq!(
        (code, closed),
        (
            0,
            Response::Closed {
                sessions: vec![id.clone()]
            }
        )
    );
    let (_, listing) = env.json(&["session", "ls"]);
    assert!(matches!(listing, Response::Listing(l) if l.sessions[0].state == State::Cold));
}

#[test]
fn a_model_the_cli_does_not_list_fails_the_spawn() {
    let env = Env::sandboxed();
    let spawn = env.run(&[
        "session",
        "spawn",
        "--provider",
        "claude",
        "--model",
        "gpt-9",
        "hi",
    ]);
    assert_eq!(spawn.status.code(), Some(1));
    assert!(
        stderr(&spawn).contains("model gpt-9 is not one this CLI lists: stand-in"),
        "{}",
        stderr(&spawn)
    );
    assert!(stdout(&spawn).is_empty(), "no id for a refused spawn");
}

/// Settings name the binary, so the lookup never falls back to an installed CLI (`/opt/homebrew/bin`, `~/.local/bin`).
#[test]
fn a_cli_the_settings_name_but_that_is_not_there_fails_the_spawn_with_why() {
    let env = Env::sandboxed();
    std::fs::create_dir_all(env.path("config")).unwrap();
    let settings =
        serde_json::json!({ "sessions": { "codex": { "binaryPath": "/nonexistent/codex" } } });
    std::fs::write(env.path("config/config.json"), settings.to_string()).unwrap();
    let spawn = env.run(&["session", "spawn", "--provider", "codex", "hi"]);
    assert_eq!(spawn.status.code(), Some(1), "{}", stdout(&spawn));
    assert!(
        stderr(&spawn).contains("/nonexistent/codex is not an executable file")
            && !stderr(&spawn).contains("Settings"),
        "{}",
        stderr(&spawn)
    );
}
