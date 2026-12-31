use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;

use claude_code_manager_orch::clock::{Clock, SystemClock};
use claude_code_manager_orch::journal::Journal;
use claude_code_manager_orch::machine::Entry;
use claude_code_manager_orch::protocol::{Listing, Response, State};
use claude_code_manager_orch::Provider;

use crate::{stderr, stdout, Env};

fn check(env: &Env, flags: &[&str], offline: bool, ids: &[&str], omitted: usize) -> Listing {
    let args = [&["session", "ls"][..], flags].concat();
    let (0, Response::Listing(list)) = env.json(&args) else {
        panic!("expected a listing for {args:?}");
    };
    assert_eq!(list.offline, offline);
    assert_eq!(list.live_only, flags.contains(&"--live"));
    assert!(list.free_disk_bytes.is_some());
    assert_eq!(list.omitted, omitted);
    assert_eq!(
        list.sessions
            .iter()
            .map(|r| r.session.as_str())
            .collect::<Vec<_>>(),
        ids
    );

    let output = env.run(&args);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    let mut lines = text.lines();
    assert!(lines.next().unwrap().ends_with("SESSION"));
    for id in ids {
        assert!(lines.next().unwrap().ends_with(id), "{text}");
    }
    let footer = lines.next().unwrap();
    assert!(
        footer.starts_with(&format!("{} session(s)", ids.len())),
        "{text}"
    );
    assert_eq!(footer.contains("omitted"), omitted > 0);
    if omitted > 0 {
        assert!(footer.contains(&format!("{omitted} omitted")));
    }
    assert!(footer.contains(" free"));
    assert_eq!(footer.contains("daemon not running"), offline);
    assert!(lines.next().is_none());
    list
}

/// The journal in the state dir a daemon would have made.
fn journal(env: &Env) -> Journal {
    let state = env.path("state");
    std::fs::create_dir(&state).unwrap();
    Journal::new(&state)
}

#[test]
fn offline_and_online_ls_prioritize_failures_then_longest_elapsed_before_limiting() {
    let env = Env::sandboxed();
    let j = journal(&env);
    let now = SystemClock::new().now();
    for (id, age, state) in [
        ("alpha", 10, State::Cold),
        ("beta", 40, State::Idle),
        ("zeta", 5, State::Failed),
    ] {
        j.append(
            id,
            now - age,
            Entry::Known {
                provider: Provider::Claude,
                cwd: env.work(),
            },
        )
        .unwrap();
        j.append(id, now - age, Entry::State { state }).unwrap();
    }
    let full = check(&env, &[], true, &["zeta", "beta", "alpha"], 0);
    assert!(full.sessions.iter().all(|r| r.branch.is_none()));
    check(&env, &["--limit", "2"], true, &["zeta", "beta"], 1);
    check(&env, &["--limit", "0"], true, &[], 3);
    check(&env, &["--live"], true, &[], 0);
    assert!(!env.path("run/daemon.sock").exists());

    let (0, Response::Spawned { session: idle, .. }) =
        env.json(&["session", "spawn", "--provider", "claude", "hello"])
    else {
        panic!("idle host")
    };
    assert_eq!(env.json(&["session", "wait", &idle]).0, 0);
    let (
        0,
        Response::Spawned {
            session: asking, ..
        },
    ) = env.json(&["session", "spawn", "--provider", "claude", "ask"])
    else {
        panic!("asking host")
    };
    assert_eq!(env.json(&["session", "wait", &asking]).0, 2);
    check(
        &env,
        &[],
        false,
        &[&asking, "zeta", &idle, "beta", "alpha"],
        0,
    );
    check(&env, &["--live"], false, &[&asking, &idle], 0);
    check(&env, &["--limit", "2"], false, &[&asking, "zeta"], 3);
    check(&env, &["--live", "--limit", "1"], false, &[&asking], 1);
    let empty = check(&env, &["--limit", "0"], false, &[], 5);
    assert!(empty.worker_bytes > 0);
}

#[test]
fn a_listing_keeps_its_columns_whichever_cli_a_row_names() {
    let env = Env::sandboxed();
    let journal = journal(&env);
    let now = SystemClock::new().now();
    for provider in Provider::ALL {
        // OpenCode's ids open with the vendor, which would leave no room for the model.
        let vendor = if provider == Provider::OpenCode {
            "some-long-vendor/"
        } else {
            ""
        };
        let spawned = Entry::Spawned {
            automation: None,
            provider,
            cwd: env.work(),
            model: Some(format!("{vendor}a-model")),
            effort: None,
            parent: None,
        };
        journal
            .append(&format!("of-{}", provider.as_str()), now, spawned)
            .unwrap();
    }
    let text = stdout(&env.run(&["session", "ls"]));
    let head = text.lines().next().unwrap();
    let column = |line: &str, word: &str| line.split_once(word).unwrap().0.chars().count();
    for row in text.lines().filter(|line| line.contains("of-")) {
        assert_eq!(column(row, "a-model"), column(head, "MODEL"), "{text}");
        assert_eq!(column(row, "of-"), column(head, "SESSION"), "{text}");
    }
    assert_eq!(text.matches("of-").count(), 4, "{text}");
}

#[test]
fn invalid_limits_are_usage_errors() {
    let env = Env::sandboxed();
    for value in ["-1", "many", "18446744073709551616"] {
        let out = env.run(&["session", "ls", "--json", "--limit", value]);
        assert_eq!(out.status.code(), Some(64), "{}", stderr(&out));
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn a_compatible_daemon_can_ignore_the_new_ls_fields() {
    let env = Env::sandboxed();
    env.runtime();
    use claude_code_manager_orch::journal::{Index, Live};
    journal(&env)
        .write_index(&Index {
            pid: 0,
            sessions: vec![Live {
                session: "warm".into(),
                state: State::Failed,
                provider: Provider::Claude,
                pgid: None,
            }],
        })
        .unwrap();
    let listener = UnixListener::bind(env.path("run/daemon.sock")).unwrap();
    let daemon = std::thread::spawn(move || {
        for _ in 0..2 {
            drop(listener.accept().unwrap());
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            let request: serde_json::Value = serde_json::from_str(&line).unwrap();
            assert_eq!(
                request["request"],
                serde_json::json!({"op":"ls","live":true,"limit":1})
            );
            let rows = [
                ("dead", "failed"),
                ("warm", "failed"),
                ("active", "running"),
                ("closed", "cold"),
            ]
            .map(|(session, state)| {
                serde_json::json!({
                    "session":session, "provider":"claude", "state":state, "elapsed_ms":10,
                    "background":0, "cwd":"/w"
                })
            });
            let reply = serde_json::json!({"type":"listing", "sessions":rows, "worker_bytes":0, "free_disk_bytes":100});
            writeln!(stream, "{reply}").unwrap();
        }
    });
    check(&env, &["--live", "--limit", "1"], false, &["warm"], 1);
    daemon.join().unwrap();
}

#[test]
fn a_session_of_a_moved_folder_goes_on_in_its_workspace() {
    use claude_code_manager_core::registry::{testkit, RegistryStore};
    let env = Env::sandboxed();
    let store = RegistryStore::new(env.path("config"));
    testkit::space(&store, "dev", &env.path("space")).unwrap();
    let (workspace, w) = store.create("dev", "Moved", &[]).unwrap();
    let old = env.path("old");
    std::fs::create_dir(&old).unwrap();
    let cwd = old.canonicalize().unwrap();
    let (0, Response::Spawned { session, .. }) = env.json(&[
        "session",
        "spawn",
        "--provider",
        "claude",
        "--cwd",
        cwd.to_str().unwrap(),
        "--allow-unregistered",
        "before",
    ]) else {
        panic!("spawn failed")
    };
    assert_eq!(env.json(&["session", "wait", &session]).0, 0);
    assert!(env.run(&["session", "close", &session]).status.success());
    std::fs::rename(&old, env.path("away")).unwrap();
    let send = || {
        let sent = env.run(&["session", "send", &session, "after"]);
        let waited = env.json(&["session", "wait", &session]).0;
        (sent.status.success() && waited == 0, sent)
    };
    assert!(!send().0, "nothing says where the folder went");
    let file = env.path("config/registry.json");
    let mut data: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    data["workspaces"][workspace.to_string()]["former_paths"] = serde_json::json!([cwd]);
    std::fs::write(&file, data.to_string()).unwrap();
    let (went, sent) = send();
    assert!(went, "{sent:?}");
    let [file] = std::fs::read_dir(env.path("claude/projects"))
        .unwrap()
        .map(|dir| dir.unwrap().path().join(format!("{session}.jsonl")))
        .filter(|file| file.is_file())
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let text = std::fs::read_to_string(file).unwrap();
    let last: serde_json::Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
    assert!(last.to_string().contains("echo: after"), "{text}");
    assert_eq!(last["cwd"], w.path.to_str().unwrap());
}

#[test]
fn workspace_activity_queries_the_daemon_only_while_it_is_running() {
    use claude_code_manager_core::registry::{testkit, RegistryStore};
    let env = Env::sandboxed();
    let store = RegistryStore::new(env.path("config"));
    testkit::space(&store, "dev", &env.path("space")).unwrap();
    let (workspace, w) = store.create("dev", "Current work", &[]).unwrap();
    let get = || env.run(&["workspace", "get", &workspace.to_string()]);
    let first = get();
    assert!(
        first.status.success() && stdout(&first).contains("Sessions 0"),
        "{first:?}"
    );
    assert!(!env.path("run/daemon.sock").exists());
    let (0, Response::Spawned { session, .. }) = env.json(&[
        "session",
        "spawn",
        "--provider",
        "claude",
        "--cwd",
        w.path.to_str().unwrap(),
        "ask",
    ]) else {
        panic!("spawn failed")
    };
    assert_eq!(env.json(&["session", "wait", &session]).0, 2);
    let details = stdout(&get());
    assert!(
        details.contains(&session) && details.contains("1 running"),
        "{details}"
    );
    let ls = stdout(&env.run(&["workspace", "ls"]));
    assert!(ls.contains("1 running"), "{ls}");
    let ls = stdout(&env.run(&["session", "ls"]));
    assert!(
        ls.contains("Current work") && !ls.contains(&workspace.to_string()),
        "{ls}"
    );
    let id = workspace.to_string();
    for args in [
        &["workspace", "archive", &id][..],
        &["workspace", "archive", &id, "--force"],
    ] {
        let refused = env.run(args);
        let why = String::from_utf8_lossy(&refused.stderr);
        assert!(
            !refused.status.success() && why.contains(&session),
            "{refused:?}"
        );
    }
    let load = || store.load().unwrap().workspaces[&workspace].archived_at;
    assert!(load().is_none());
    // An agent may archive the workspace it works in, as its last step.
    let own = env
        .ccm(&["workspace", "archive", &id])
        .env("CLAUDE_CODE_SESSION_ID", &session)
        .output()
        .unwrap();
    assert!(own.status.success() && load().is_some(), "{own:?}");
}
