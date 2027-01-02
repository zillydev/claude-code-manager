//! The CLI's contracts with its callers: `--json` lines read back as the daemon's `Response`, usage errors exit 64 for
//! live verbs (whose 2 means awaiting input) but clap's 2 elsewhere, and neither `ls` nor `watch` starts a daemon.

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
        &["session", "fork"],
        &["session", "fork", "x", "a prompt"],
        &["session", "fork", "x", "--at", "1", "--before", "2"],
        &["session", "fork", "x", "--parent", "y", "--no-parent"],
        &["session", "fork", "x", "--model", "opus"],
        &["session", "archive"],
        &["session", "unarchive", "x", "--file", "ids"],
        &["--root", "a", "--agy-root", "b", "--codex-root", "c", "--cache-dir", "d", "session", "wait"],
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
fn handshake_refuses_a_sandbox_on_the_same_socket() {
    let env = Env::sandboxed();
    let close = ["session", "close", "--all", "--json"];
    assert!(env.run(&close).status.success());
    for key in [
        "CLAUDE_CONFIG_DIR",
        "CODEX_HOME",
        "CCM_AGY_HOME",
        "CCM_AGY_ROOT",
        "HOME",
        "CLAUDE_CODE_MANAGER_CONFIG_DIR",
        "CCM_ORCH_STATE_DIR",
    ] {
        let out = env
            .ccm(&close)
            .env(key, env.path("sandbox"))
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{key}: {out:?}");
        let error: Response = serde_json::from_slice(&out.stdout).unwrap();
        assert!(
            matches!(&error, Response::Error { message, code: 1 } if message.contains("CCM_ORCH_RUNTIME_DIR")),
            "{key}: {error:?}"
        );
    }
    let out = env
        .ccm(&["session", "ls"])
        .env("CODEX_HOME", env.path("sandbox"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(stderr(&out).contains("CCM_ORCH_RUNTIME_DIR"), "{out:?}");
    assert!(env.run(&close).status.success());
}

/// People set `XDG_DATA_HOME` for every program, so it costs nobody the verbs that have nothing to do with OpenCode.
#[test]
fn another_opencode_database_refuses_only_a_verb_about_opencode() {
    let env = Env::sandboxed();
    let asked = |args: &[&str], moved: Option<&str>| {
        let mut ccm = env.ccm(args);
        // It would stand over the user's own two.
        ccm.env_remove("CCM_OPENCODE_HOME");
        ccm.envs(moved.map(|key| (key, env.path("elsewhere"))));
        ccm.output().unwrap()
    };
    let close = ["session", "close", "--all"];
    let send = ["session", "send", "ses_d43e4c2d", "go"];
    assert!(asked(&close, None).status.success());
    for key in ["XDG_DATA_HOME", "OPENCODE_DB", "CCM_OPENCODE_HOME"] {
        assert!(asked(&close, Some(key)).status.success(), "{key}");
        let refused = stderr(&asked(&send, Some(key)));
        assert!(refused.contains("different session roots"), "{key}: {refused}");
    }
    let missing = stderr(&asked(&send, None));
    assert!(missing.contains("home/.local/share/opencode/opencode.db"), "the reader looked there: {missing}");
}

#[test]
fn handshake_compares_relative_overrides_in_each_callers_working_directory() {
    let env = Env::sandboxed();
    let close = ["session", "close", "--all"];
    let mut caller = env.ccm(&close);
    caller.env("CODEX_HOME", "store");
    assert!(caller.output().unwrap().status.success());

    caller.current_dir(env.path("home"));
    let out = caller.output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(stderr(&out).contains("CCM_ORCH_RUNTIME_DIR"), "{out:?}");

    let work = env.path("work");
    let alias = env.path("alias");
    std::os::unix::fs::symlink(&work, &alias).unwrap();
    for store in [
        work.canonicalize().unwrap().join("store"),
        env.path("work").join("store"),
        alias.join("store"),
    ] {
        let out = caller.env("CODEX_HOME", &store).output().unwrap();
        assert!(out.status.success(), "{store:?}: {out:?}");
    }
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
        (&["session", "archive"], "archived"),
        (&["session", "unarchive"], "archived"),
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
        if let Response::Waited(report) = &typed {
            assert_eq!(
                report.sessions[0].read,
                format!("ccm session read {session} --from 1"),
                "pin the read hint to the saved prompt so a later prompt cannot move it"
            );
        }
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
fn write_exchanges(env: &Env, id: &str) {
    let line = |kind: &str, n: u32, parent: Option<u32>, message: serde_json::Value| {
        let uuid = |n: u32| format!("{n:08}-0000-4000-8000-{n:012}");
        serde_json::json!({
            "type": kind, "uuid": uuid(n), "parentUuid": parent.map(uuid), "sessionId": id, "cwd": "/w",
            "timestamp": format!("2026-12-13T10:00:{n:02}Z"), "isSidechain": false, "message": message,
        })
        .to_string()
    };
    let text = |t: &str| serde_json::json!([{ "type": "text", "text": t }]);
    let lines = [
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
            serde_json::json!({ "role": "assistant", "model": "m", "content": [
                {"type": "text", "text": "checking"},
                {"type": "tool_use", "id": "t", "name": "Bash", "input": {"command": "echo example"}}
            ] }),
        ),
        line(
            "user",
            5,
            Some(4),
            serde_json::json!({ "role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "t", "content": "example output"}
            ] }),
        ),
        line(
            "assistant",
            6,
            Some(5),
            serde_json::json!({ "role": "assistant", "model": "m", "content": text("new reply") }),
        ),
    ];
    let file = env.path(&format!("claude/projects/-w/{id}.jsonl"));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, lines.join("\n") + "\n").unwrap();
}

const SESSION: &str = "12345678-0000-4000-8000-00000000abcd";

fn read(env: &Env, flags: &[&str]) -> String {
    let out = env.run(&[&["session", "read", SESSION][..], flags].concat());
    assert_eq!(out.status.code(), Some(0), "{flags:?}: {}", stderr(&out));
    stdout(&out)
}

#[test]
fn bare_tail_prints_only_the_latest_reply_prose() {
    let env = Env::sandboxed();
    write_exchanges(&env, SESSION);
    let reply = "checking\nnew reply\n";
    assert_eq!(read(&env, &["--tail"]), reply);
    let file = env.path("reply.md").display().to_string();
    let written = read(&env, &["--tail", "-o", &file]);
    assert!(written.starts_with(&format!("wrote {file}")), "{written}");
    assert_eq!(std::fs::read_to_string(file).unwrap(), reply);
}

#[test]
fn flags_first_tail_accepts_a_session_id_or_numeric_prefix_and_an_optional_count() {
    let env = Env::sandboxed();
    write_exchanges(&env, SESSION);
    for id in [SESSION, "12345678"] {
        let out = env.run(&["session", "read", "--tail", id]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        assert_eq!(stdout(&out), "checking\nnew reply\n");
    }
    let out = env.run(&["session", "read", "--tail", "2", SESSION]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stdout(&out), read(&env, &["--tail", "2"]));
}

#[test]
fn tail_usage_errors_exit_two_before_opening_a_session() {
    let env = Env::sandboxed();
    for count in ["0", "-1", "abc"] {
        let out = env.run(&["session", "read", SESSION, "--tail", count]);
        assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
        assert!(
            stderr(&out).contains("--tail expects N >= 1"),
            "{}",
            stderr(&out)
        );
    }
    let out = env.run(&["session", "read", "--tail"]);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(stderr(&out).contains("<SESSION>"), "{}", stderr(&out));
}

#[test]
fn numbered_tail_keeps_turn_headers_calls_and_original_addresses() {
    let env = Env::sandboxed();
    write_exchanges(&env, SESSION);
    let one = read(&env, &["--tail", "1"]);
    assert!(
        one.starts_with("── #4 assistant") && one.contains("Bash"),
        "{one}"
    );
    assert_eq!(one, read(&env, &["--from", "4"]));
    assert_eq!(read(&env, &["--tail", "2"]), read(&env, &["--from", "3"]));
    assert_eq!(read(&env, &["--tail", "99"]), read(&env, &[]));
}

#[test]
fn numbered_tail_uses_read_detail_cap_budget_and_file_output() {
    let env = Env::sandboxed();
    write_exchanges(&env, SESSION);
    let expected = read(&env, &["--from", "3", "--detail", "results", "--cap", "4"]);
    assert!(expected.contains("ccm session show"), "{expected}");
    let file = env.path("turns.txt").display().to_string();
    read(
        &env,
        &[
            "--tail", "2", "--detail", "results", "--cap", "4", "-o", &file,
        ],
    );
    assert_eq!(std::fs::read_to_string(file).unwrap(), expected);
    let page = read(&env, &["--tail", "2", "--budget", "1"]);
    assert!(page.contains("continue: ccm session read"), "{page}");
    assert_eq!(page, read(&env, &["--from", "3", "--budget", "1"]));
}

#[test]
fn a_daemon_that_hangs_up_without_answering_fails_the_verb() {
    let env = Env::sandboxed();
    use claude_code_manager_core::registry::{testkit, RegistryStore};
    let store = RegistryStore::new(env.path("config"));
    testkit::space(&store, "dev", &env.path("space")).unwrap();
    let (id, _) = store.create("dev", "Work", &[]).unwrap();
    let absent = env.run(&["workspace", "archive", "--force", &id.to_string()]);
    assert!(
        !absent.status.success() && stderr(&absent).contains("no ccm session daemon"),
        "{absent:?}"
    );
    assert!(store.load().unwrap().workspaces[&id].archived_at.is_none());
    env.runtime();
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

    let out = env.run(&["workspace", "archive", &id.to_string()]);
    assert!(
        !out.status.success() && stderr(&out).contains("cannot tell"),
        "{out:?}"
    );
    assert!(store.load().unwrap().workspaces[&id].archived_at.is_none());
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
    env.runtime();
    let listener = std::os::unix::net::UnixListener::bind(env.path("run/daemon.sock")).unwrap();
    // Answers the client's hello as a busy daemon would, and its watch with `watching`, then hangs up.
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut request = String::new();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            reader.read_line(&mut request).ok();
            let reply = if request.contains("\"hello\"") {
                r#"{"type":"hello","build":"other","retiring":false,"busy":true,"checks_roots":true}"#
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

/// Before any `watching` line, so a caller tells "nothing to watch" from a watch that ended.
#[test]
fn watch_with_no_daemon_exits_1_and_starts_nothing() {
    let env = Env::sandboxed();
    let finish = |args: &[&str]| {
        let child = env
            .ccm(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = child.id().to_string();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(child.wait_with_output().unwrap()));
        // A started daemon would hold the watch open until its idle exit a minute later.
        rx.recv_timeout(std::time::Duration::from_secs(20))
            .unwrap_or_else(|_| {
                std::process::Command::new("kill").arg(&pid).status().ok();
                panic!("{args:?} kept running with no daemon");
            })
    };
    let out = finish(&["session", "watch", "--json"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    let lines: Vec<Response> = stdout(&out)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(
        matches!(&lines[..], [Response::Error { message, code: 1 }] if message.contains("no ccm session daemon runs")),
        "{lines:?}"
    );
    let human = finish(&["session", "watch", "some-id"]);
    assert_eq!(human.status.code(), Some(1));
    assert!(stdout(&human).is_empty(), "{}", stdout(&human));
    assert!(
        stderr(&human).contains("no ccm session daemon runs")
            && !stderr(&human).contains("the watch ended"),
        "{}",
        stderr(&human)
    );
    for trace in ["run/daemon.sock", "state/daemon.log"] {
        assert!(!env.path(trace).exists(), "watch started a daemon: {trace}");
    }
}

#[test]
fn the_help_names_the_live_verbs_and_what_claude_does_with_models_and_background_work() {
    let env = Env::sandboxed();
    let top = stdout(&env.run(&["--help"]));
    assert!(
        top.contains("run live ones (ccm session spawn, fork, send, wait"),
        "{top}"
    );
    let session = stdout(&env.run(&["session", "--help"]));
    assert!(
        session.contains("spawn") && session.contains("watch"),
        "{session}"
    );
    let spawn = stdout(&env.run(&["session", "spawn", "--help"]));
    assert!(
        spawn.contains("With a nonempty model list, `spawn` rejects unlisted models (exit 1)")
            && spawn.contains("Claude can list a typo as a custom model")
            && spawn.contains("`wait` exits 3"),
        "{spawn}"
    );
    let wait = stdout(&env.run(&["session", "wait", "--help"]));
    assert!(
        wait.contains("Claude may start a follow-up turn when a background"),
        "{wait}"
    );
}

#[test]
fn read_finds_agys_session_with_only_ccm_agy_home() {
    use claude_code_manager_core::store::agy::testkit::Fixture;

    let env = Env::sandboxed();
    let id = "11111111-2222-4333-8444-555555555555";
    let store = env.path("agyhome/.gemini/antigravity-cli");
    Fixture::new(&store, id.parse().unwrap(), &env.work())
        .user("hello")
        .planner("from agy's home", &[])
        .write();

    for args in [
        &["session", "read", id, "--tail"][..],
        &["--root", "claude", "session", "read", id, "--tail"],
    ] {
        let out = env.run(args);
        assert!(out.status.success(), "{args:?}: {}", stderr(&out));
        assert_eq!(stdout(&out).trim(), "from agy's home");
    }
}

/// The reader's root flags never reach the shared daemon: a live verb refuses them before it starts or asks one.
#[test]
fn a_live_verb_refuses_the_readers_root_flags_and_starts_no_daemon() {
    let env = Env::sandboxed();
    let alt = env.path("alt").display().to_string();
    let every = [
        "--root",
        alt.as_str(),
        "--agy-root",
        alt.as_str(),
        "--codex-root",
        alt.as_str(),
        "--opencode-root",
        alt.as_str(),
    ];
    let all_vars =
        "Set CLAUDE_CONFIG_DIR, CCM_AGY_HOME (its store is <home>/.gemini/antigravity-cli), CODEX_HOME, OPENCODE_DB instead";
    for (flags, named, vars) in [
        (&every[..2], "no --root (", "Set CLAUDE_CONFIG_DIR instead"),
        (
            &every[2..4],
            "no --agy-root (",
            "Set CCM_AGY_HOME (its store is <home>/.gemini/antigravity-cli) instead",
        ),
        (&every[4..6], "no --codex-root (", "Set CODEX_HOME instead"),
        (&every[6..], "no --opencode-root (", "Set OPENCODE_DB instead"),
        (
            &every[..],
            "no --root or --agy-root or --codex-root or --opencode-root (",
            all_vars,
        ),
    ] {
        for verb in [
            &["session", "stop", "x"][..],
            &["session", "spawn", "--provider", "claude", "hi"],
            &["session", "ls"],
            &["session", "fork", "x"],
        ] {
            let args = [flags, verb].concat();
            let out = env.run(&args);
            let err = stderr(&out);
            assert_eq!(out.status.code(), Some(1), "{args:?}: {err}");
            assert!(
                err.contains(named) && err.contains(vars) && err.contains("CCM_ORCH_RUNTIME_DIR"),
                "{args:?}: {err}"
            );
            assert!(stdout(&out).is_empty(), "{args:?}");
            let (code, error) = env.json(&args);
            assert!(
                code == 1
                    && matches!(&error, Response::Error { message, code: 1 } if message.contains(named) && message.contains(vars)),
                "{args:?}: {error:?}"
            );
        }
    }
    assert!(
        !env.path("run").exists(),
        "a refused verb never starts a daemon"
    );
}

#[test]
fn the_readers_root_flags_still_choose_what_read_and_sessions_read() {
    use claude_code_manager_core::store::agy::testkit::Fixture;
    use claude_code_manager_core::store::codex::testkit::Root;

    let env = Env::sandboxed();
    write_exchanges(&env, SESSION);
    std::fs::rename(env.path("claude"), env.path("alt-claude")).unwrap();
    std::fs::create_dir(env.path("claude")).unwrap();
    let agy = "11111111-2222-4333-8444-555555555555";
    Fixture::new(&env.path("alt-agy"), agy.parse().unwrap(), &env.work())
        .user("hello")
        .planner("from the agy flag", &[])
        .write();
    let codex = Root::of(&["commands"]);
    let p = |sub: &str| env.path(sub).display().to_string();
    let (claude_root, agy_root, codex_root) = (p("alt-claude"), p("alt-agy"), codex.dir.display().to_string());
    for (flag, root, id, reply) in [
        ("--root", claude_root.as_str(), SESSION, "new reply"),
        ("--agy-root", agy_root.as_str(), agy, "from the agy flag"),
        ("--codex-root", codex_root.as_str(), "01a24c05", "Fake backend remnants"),
    ] {
        let unflagged = env.run(&["session", "read", id, "--tail"]);
        assert!(!unflagged.status.success(), "{id} outside the env's roots");
        let out = env.run(&[flag, root, "session", "read", id, "--tail"]);
        assert!(out.status.success(), "{flag}: {}", stderr(&out));
        assert!(stdout(&out).contains(reply), "{flag}: {}", stdout(&out));
        let cache = p(&format!("cache{flag}"));
        let listed = env.run(&[flag, root, "--cache-dir", &cache, "sessions", "list"]);
        assert!(listed.status.success(), "{flag}: {}", stderr(&listed));
        assert!(stdout(&listed).contains(&id[..8]), "{flag}: {}", stdout(&listed));
    }
}

#[test]
fn a_busy_line_only_daemon_still_serves_verbs_but_cannot_accept_desktop_attachments() {
    use std::os::unix::net::UnixListener;
    let env = Env::sandboxed();
    env.runtime();
    let listener = UnixListener::bind(env.path("run/daemon.sock")).unwrap();
    let server = std::thread::spawn(move || {
        for verb in ["hello", "hello", "hello", "send"] {
            let (mut socket, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&socket).read_line(&mut line).unwrap();
            let value: serde_json::Value = serde_json::from_str(&line).unwrap();
            assert_eq!(value["request"]["op"], verb);
            let reply = if verb == "hello" {
                r#"{"type":"hello","build":"old","retiring":true,"checks_roots":true,"busy":true}"#
            } else {
                r#"{"type":"sent","session":"test","action":"queued"}"#
            };
            writeln!(socket, "{reply}").unwrap();
        }
    });
    let attach = env.run(&["_attach"]);
    assert!(!attach.status.success() && stdout(&attach).is_empty());
    assert!(
        stderr(&attach).contains("ccm session ls"),
        "{}",
        stderr(&attach)
    );
    let (_, response) = env.json(&["session", "send", "test", "a message"]);
    assert!(matches!(response, Response::Sent { .. }));
    server.join().unwrap();
}

#[test]
fn a_busy_v1_duplex_daemon_serves_cli_verbs_but_rejects_both_v2_attach_paths() {
    let env = Env::sandboxed();
    env.runtime();
    let listener = std::os::unix::net::UnixListener::bind(env.path("run/daemon.sock")).unwrap();
    let server = std::thread::spawn(move || {
        for verb in ["hello", "hello", "hello", "hello", "hello", "send"] {
            let (mut socket, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&socket).read_line(&mut line).unwrap();
            let value: serde_json::Value = serde_json::from_str(&line).unwrap();
            assert_eq!(value["request"]["op"], verb);
            assert_eq!(
                value["protocol_min"], 1,
                "the line protocol must still reach v1"
            );
            let reply = if verb == "hello" {
                r#"{"type":"hello","build":"m1","protocol":1,"duplex":true,"retiring":false,"checks_roots":true,"busy":true}"#
            } else {
                r#"{"type":"sent","session":"test","action":"queued"}"#
            };
            writeln!(socket, "{reply}").unwrap();
        }
    });
    for verb in ["_attach", "_bridge"] {
        let out = env.run(&[verb]);
        assert!(
            !out.status.success()
                && stdout(&out).is_empty()
                && stderr(&out).to_lowercase().contains("incompatible"),
            "{out:?}"
        );
    }
    let (_, response) = env.json(&["session", "send", "test", "hello"]);
    assert!(matches!(response, Response::Sent { .. }));
    server.join().unwrap();
}
