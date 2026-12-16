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

#[test]
fn offline_and_online_ls_prioritize_failures_then_longest_elapsed_before_limiting() {
    let env = Env::sandboxed();
    let j = Journal::new(&env.path("state"));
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
    Journal::new(&env.path("state"))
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
