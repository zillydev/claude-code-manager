//! The CLI's contracts with its callers: each verb's `--json` line reads back as the daemon's `Response`, usage errors
//! exit 64 for live verbs (whose 2 means awaiting input) but stay clap's 2 elsewhere, `ls` reads the journal without
//! starting a daemon, `watch` streams, and `read --last` prints the latest reply.

use std::io::{BufRead, BufReader, Write};
use std::process::Stdio;

use claude_code_manager_orch::protocol::{Response, WatchKind};

use crate::{stderr, stdout, Env};

#[test]
fn a_live_verbs_usage_error_exits_64_and_a_readers_keeps_clap_s_2() {
    let env = Env::sandboxed();
    for args in [
        &["session", "wait"][..],
        &["session", "spawn", "hi"],
        &["session", "send", "x", "--now", "--bogus"],
        &["session", "answer", "x"],
    ] {
        let out = env.run(args);
        assert_eq!(out.status.code(), Some(64), "{args:?}: {}", stderr(&out));
    }
    let empty = env.run(&["session", "send", "x"]);
    assert_eq!(
        empty.status.code(),
        Some(1),
        "no prompt: {}",
        stderr(&empty)
    );
    assert!(stderr(&empty).contains("give a prompt"));
    assert_eq!(env.run(&["session", "read"]).status.code(), Some(2));
    assert_eq!(
        env.run(&["session", "wait", "--help"]).status.code(),
        Some(0)
    );
}

#[test]
fn ls_with_no_daemon_reads_the_journal_and_starts_nothing() {
    let env = Env::sandboxed();
    let (code, listing) = env.json(&["session", "ls"]);
    assert!(
        code == 0 && matches!(&listing, Response::Listing(l) if l.offline && l.sessions.is_empty()),
        "{listing:?}"
    );
    assert!(
        !env.path("run/daemon.sock").exists(),
        "ls never starts a daemon"
    );
    let human = stdout(&env.run(&["session", "ls"]));
    assert!(
        human.contains("daemon not running (from the journal)"),
        "{human}"
    );
}

#[test]
fn every_live_verbs_json_reads_back_as_the_daemons_response() {
    let env = Env::sandboxed();
    let (code, spawned) = env.json(&["session", "spawn", "--provider", "claude", "hello"]);
    let Response::Spawned { session, .. } = spawned else {
        panic!("{spawned:?}")
    };
    assert_eq!(code, 0);
    let tags: Vec<(&[&str], &str)> = vec![
        (&["session", "wait"], "waited"),
        (&["session", "send", "--now"], "sent"),
        (&["session", "stop"], "stopped"),
        (&["session", "close"], "closed"),
    ];
    for (args, tag) in tags {
        let mut all: Vec<&str> = args.to_vec();
        all.insert(2, &session);
        if tag == "sent" {
            all.push("more");
        }
        all.push("--json");
        let out = env.run(&all);
        let line = stdout(&out);
        let value: serde_json::Value =
            serde_json::from_str(line.trim()).unwrap_or_else(|e| panic!("{all:?}: {e}: {line}"));
        assert_eq!(value["type"], tag, "{all:?}: {line}");
        let typed: Response = serde_json::from_value(value).unwrap();
        assert_eq!(typed.exit_code(), out.status.code().unwrap(), "{all:?}");
    }
    let (_, missing) = env.json(&["session", "wait", "no-such-session"]);
    assert!(
        matches!(missing, Response::Error { code: 1, .. }),
        "{missing:?}"
    );
}

#[test]
fn watch_streams_json_lines_until_its_client_goes() {
    let env = Env::sandboxed();
    let id = stdout(&env.run(&["session", "spawn", "--provider", "claude", "first"]))
        .trim()
        .to_owned();
    env.run(&["session", "wait", &id]);
    let mut watch = env
        .ccm(&["session", "watch", &id, "--json"])
        .stdout(Stdio::piped())
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(watch.stdout.take().unwrap()).lines();
    let first: Response = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
    assert_eq!(
        first,
        Response::Watching {
            sessions: vec![id.clone()]
        }
    );
    env.run(&["session", "send", &id, "second"]);
    let kinds: Vec<WatchKind> = lines
        .by_ref()
        .map(|l| serde_json::from_str::<Response>(&l.unwrap()).unwrap())
        .filter_map(|r| {
            if let Response::Watch(w) = r {
                Some(w)
            } else {
                None
            }
        })
        .take_while(|w| w.kind != WatchKind::Reply)
        .map(|w| w.kind)
        .collect();
    assert!(kinds.contains(&WatchKind::State), "{kinds:?}");
    watch.kill().unwrap();
    watch.wait().unwrap();
}

/// A Claude session file of two exchanges, as the CLI writes one.
fn two_exchanges(id: &str) -> String {
    let line = |kind: &str, n: u32, parent: Option<u32>, message: serde_json::Value| {
        let uuid = |n: u32| format!("00000000-0000-4000-8000-{n:012}");
        serde_json::json!({
            "type": kind, "uuid": uuid(n), "parentUuid": parent.map(uuid), "sessionId": id, "cwd": "/w",
            "timestamp": format!("2026-12-13T10:00:{n:02}Z"), "isSidechain": false, "message": message,
        })
        .to_string()
    };
    let text = |t: &str| serde_json::json!([{ "type": "text", "text": t }]);
    [
        line(
            "user",
            1,
            None,
            serde_json::json!({ "role": "user", "content": "first" }),
        ),
        line(
            "assistant",
            2,
            Some(1),
            serde_json::json!({ "role": "assistant", "model": "m", "content": text("old reply") }),
        ),
        line(
            "user",
            3,
            Some(2),
            serde_json::json!({ "role": "user", "content": "second" }),
        ),
        line(
            "assistant",
            4,
            Some(3),
            serde_json::json!({ "role": "assistant", "model": "m", "content": text("new reply") }),
        ),
    ]
    .join("\n")
        + "\n"
}

#[test]
fn read_last_prints_only_the_latest_reply() {
    let env = Env::sandboxed();
    let id = "4b5c6d7e-0000-4000-8000-00000000abcd";
    let file = env.path(&format!("claude/projects/-w/{id}.jsonl"));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, two_exchanges(id)).unwrap();
    let root = env.path("claude").display().to_string();
    let out = env.run(&["--root", &root, "session", "read", id, "--last"]);
    assert_eq!(
        (out.status.code(), stdout(&out).trim()),
        (Some(0), "new reply"),
        "{}",
        stderr(&out)
    );
    let file = env.path("last.md").display().to_string();
    let written = env.run(&[
        "--root", &root, "session", "read", id, "--last", "-o", &file,
    ]);
    assert_eq!(written.status.code(), Some(0), "{}", stderr(&written));
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "new reply\n",
        "-o gets the reply"
    );
    assert!(
        stdout(&written).starts_with(&format!("wrote {file}")),
        "and stdout only what was written: {}",
        stdout(&written)
    );
    assert_eq!(
        env.run(&["--root", &root, "session", "read", id, "--last", "--from", "1"])
            .status
            .code(),
        Some(2)
    );
}

#[test]
fn a_daemon_that_hangs_up_without_answering_fails_the_verb() {
    let env = Env::sandboxed();
    std::fs::create_dir_all(env.path("run")).unwrap();
    let listener = std::os::unix::net::UnixListener::bind(env.path("run/daemon.sock")).unwrap();
    // Reads each request, then closes unanswered, as a daemon exiting under a request would.
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            BufReader::new(stream).read_line(&mut String::new()).ok();
        }
    });
    let out = env.run(&["session", "stop", "some-session"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(
        stderr(&out)
            .contains("the daemon closed the connection without answering; run the command again"),
        "{}",
        stderr(&out)
    );
    assert!(stdout(&out).is_empty());
}

/// A client-side failure under `--json` is a JSON error line on stdout, as a daemon's refusal is.
#[test]
fn a_json_verb_that_fails_before_the_daemon_prints_a_json_error() {
    let env = Env::sandboxed();
    let (code, error) = env.json(&["session", "wait", "x", "--timeout", "soon"]);
    assert!(
        code == 1
            && matches!(&error, Response::Error { message, code: 1 } if message.contains("'soon' is not a duration")),
        "{error:?}"
    );
    let (code, error) = env.json(&["session", "send", "x"]);
    assert!(
        code == 1
            && matches!(&error, Response::Error { message, .. } if message.contains("give a prompt")),
        "{error:?}"
    );
}

/// A watch ends only when its daemon goes, so that end exits 1, after the `watching` line.
#[test]
fn a_watch_whose_daemon_goes_away_exits_1() {
    let env = Env::sandboxed();
    std::fs::create_dir_all(env.path("run")).unwrap();
    let listener = std::os::unix::net::UnixListener::bind(env.path("run/daemon.sock")).unwrap();
    // Answers the client's hello as a busy daemon would, and its watch with `watching`, then hangs up.
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut request = String::new();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            reader.read_line(&mut request).ok();
            let reply = if request.contains("\"hello\"") {
                r#"{"type":"hello","build":"other","retiring":false,"busy":true}"#
            } else {
                r#"{"type":"watching","sessions":[]}"#
            };
            writeln!(&stream, "{reply}").ok();
        }
    });
    let out = env.run(&["session", "watch", "--json"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    let lines: Vec<Response> = stdout(&out)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        lines[0],
        Response::Watching {
            sessions: Vec::new()
        }
    );
    assert!(
        matches!(&lines[1], Response::Error { message, .. } if message.contains("the daemon stopped; the watch ended")),
        "{lines:?}"
    );
    let human = env.run(&["session", "watch"]);
    assert_eq!(human.status.code(), Some(1));
    assert!(
        stderr(&human).contains("the daemon stopped; the watch ended"),
        "{}",
        stderr(&human)
    );
}

#[test]
fn the_help_names_the_live_verbs_and_what_claude_does_with_models_and_background_work() {
    let env = Env::sandboxed();
    let top = stdout(&env.run(&["--help"]));
    assert!(
        top.contains("run live ones (ccm session spawn, send, wait"),
        "{top}"
    );
    let session = stdout(&env.run(&["session", "--help"]));
    assert!(
        session.contains("spawn") && session.contains("watch"),
        "{session}"
    );
    let spawn = stdout(&env.run(&["session", "spawn", "--help"]));
    assert!(
        spawn.contains(
            "Claude accepts any model id; a bad one fails the first turn (`wait` exits 3)"
        ),
        "{spawn}"
    );
    let wait = stdout(&env.run(&["session", "wait", "--help"]));
    assert!(
        wait.contains("Claude may start a follow-up turn when a background"),
        "{wait}"
    );
}
