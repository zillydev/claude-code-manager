use super::{stderr, stdout, Env};
use claude_code_manager_orch::{
    client,
    journal::{Index, Journal},
    lock,
    protocol::{Request, Response, State, WaitSpec, Wake, WatchKind},
    OrchConfig,
};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(10);

fn config(env: &Env, build: &str) -> OrchConfig {
    let mut cfg = OrchConfig::in_dir(env.dir.path());
    cfg.agy_home = Ok(env.path("agyhome"));
    cfg.agy_root = env.path("agyhome/.gemini/antigravity-cli");
    cfg.build_id = build.into();
    cfg.path = Some(format!("{}:/usr/bin:/bin", env.path("bin").display()));
    cfg
}

fn starter(env: &Env, cfg: &OrchConfig) -> Command {
    env.ccm(&["_daemon", "--config", &serde_json::to_string(cfg).unwrap()])
}

fn index(env: &Env) -> Index {
    Journal::new(&env.path("state")).read_index()
}

fn card_index(env: &Env) -> Index {
    // The waiter can read the card before the daemon finishes publishing the same transition to live.json.
    wait_for(|| matches!(index(env).sessions.as_slice(), [row] if row.state == State::AwaitingInput));
    index(env)
}

fn spawn(env: &Env, text: &str) -> String {
    let out = env.run(&["session", "spawn", "--provider", "claude", text]);
    assert!(out.status.success(), "{}", stderr(&out));
    stdout(&out).trim().to_string()
}

fn waited(id: &str, timeout: u64) -> Request {
    Request::Wait(WaitSpec {
        sessions: vec![id.to_owned()],
        timeout_ms: Some(timeout),
        ..Default::default()
    })
}

fn wait_for(mut condition: impl FnMut() -> bool) {
    let until = Instant::now() + LIMIT;
    while !condition() {
        assert!(
            Instant::now() < until,
            "timed out waiting for the private daemon"
        );
        std::thread::park_timeout(Duration::from_millis(5));
    }
}

#[test]
fn upgrade_replays_a_completion_between_daemons_to_wait_and_watch() {
    let env = Env::sandboxed();
    let id = spawn(&env, "during reload");
    wait_for(|| env.path("work/release.sock").exists());
    let cfg = config(&env, "1.0-1-ffffffffffffffff");
    let old = index(&env);
    let pgid = old.sessions[0].pgid.unwrap();
    let locks = lock::sessions(&cfg);
    let holder = locks.holder(&id).unwrap();
    let worker = fs::read_to_string(env.path("work/worker")).unwrap();
    let ids: Vec<i32> = worker
        .split_whitespace()
        .map(|s| s.parse().unwrap())
        .collect();
    assert_eq!((ids[1], ids[2]), (pgid, holder.pid));
    let mut wait = client::request(&cfg, &waited(&id, 8000), None)
        .unwrap()
        .deadline(LIMIT);
    let waiter = env
        .ccm(&["session", "wait", &id, "--timeout", "8s", "--json"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut watcher = env
        .ccm(&["session", "watch", &id, "--json"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let output = watcher.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            if tx
                .send(serde_json::from_str::<Response>(&line).unwrap())
                .is_err()
            {
                break;
            }
        }
    });
    assert!(matches!(
        rx.recv_timeout(LIMIT).unwrap(),
        Response::Watching { .. }
    ));
    let start = || {
        assert!(!env.path("run/daemon.sock").exists());
        assert_eq!(locks.holder(&id).unwrap(), holder);
        let mut release = UnixStream::connect(env.path("work/release.sock")).unwrap();
        release.set_read_timeout(Some(LIMIT)).unwrap();
        let mut ack = [0; 2];
        release.read_exact(&mut ack).unwrap();
        assert_eq!(&ack, b"ok");
        starter(&env, &cfg)
    };
    let hello = client::request(&cfg, &Request::Hello, Some(&start))
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    assert!(matches!(hello, Response::Hello { build, .. } if build == cfg.build_id));
    let new = index(&env);
    assert_ne!(new.pid, old.pid);
    assert_eq!(new.sessions[0].pgid, Some(pgid));
    assert_eq!(locks.holder(&id).unwrap(), holder);
    // SAFETY: getpgid only queries the sandbox worker.
    assert_eq!(unsafe { libc::getpgid(ids[0]) }, pgid);
    assert!(matches!(wait.next(), Some(Ok(Response::Waited(report))) if report.code == 0));
    let out = waiter.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", stdout(&out));
    assert_eq!(stdout(&out).lines().count(), 1);
    let mut replies = vec![];
    loop {
        let response = rx.recv_timeout(LIMIT).unwrap();
        let Response::Watch(line) = response else {
            panic!("must resume without another watching banner: {response:?}")
        };
        if line.kind == WatchKind::Reply {
            replies.push(line.text.clone());
        }
        if line.kind == WatchKind::State && line.text == "idle" {
            break;
        }
    }
    assert_eq!(replies, ["finished during reload"]);
    watcher.kill().ok();
    watcher.wait().unwrap();
    assert!(env.run(&["_attach"]).status.success());
    assert_eq!(
        index(&env).pid,
        new.pid,
        "an older helper cannot replace a newer daemon"
    );
    assert!(
        matches!(env.json(&["session", "ls", "--live"]).1, Response::Listing(l) if l.sessions[0].state == State::Idle)
    );
    let records = fs::read_to_string(env.path(&format!("state/journal/{id}.jsonl"))).unwrap();
    assert!(!records.contains("interrupted"), "{records}");
}

#[test]
fn probe_leaves_a_running_daemon_alone_and_plain_attach_upgrades_it() {
    let env = Env::sandboxed();
    let out = env.run(&["daemon", "reload", "--json"]);
    assert!(out.status.success() && stdout(&out).contains("\"reloaded\":false"));
    assert!(!env.path("run/daemon.sock").exists());
    let cfg = config(&env, "0.0.1-ff-1");
    client::spawn_daemon(&cfg, starter(&env, &cfg)).unwrap();
    let a = index(&env).pid;
    let out = env.run(&["_attach", "--probe"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out).trim(), cfg.socket().to_str().unwrap());
    assert_eq!(index(&env).pid, a);
    let other = env
        .ccm(&["_attach", "--probe"])
        .env("CODEX_HOME", env.path("other"))
        .output()
        .unwrap();
    assert!(!other.status.success());
    assert_eq!(index(&env).pid, a);
    let out = env.run(&["_attach"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let b = index(&env).pid;
    assert_ne!(a, b);
    assert!(env.run(&["_attach"]).status.success());
    assert_eq!(index(&env).pid, b);
}

/// launchd counts a daemon as running until its process is reaped, which is after its lock is free, and ignores a
/// kickstart until then.
#[cfg(target_os = "macos")]
#[test]
fn a_reload_survives_launchd_ignoring_a_start_while_the_old_daemon_exits() {
    managed_reload(false);
}

#[cfg(target_os = "macos")]
#[test]
fn a_persistent_daemon_recovers_even_if_the_reload_caller_dies() {
    managed_reload(true);
}

#[cfg(target_os = "macos")]
fn managed_reload(kill_caller: bool) {
    use std::os::unix::fs::PermissionsExt;

    /// The daemon the stub launchctl started last.
    struct Job<'a>(&'a Env);
    impl Job<'_> {
        fn pid(&self) -> i32 {
            fs::read_to_string(self.0.path("job.pid"))
                .unwrap()
                .trim()
                .parse()
                .unwrap()
        }
    }
    impl Drop for Job<'_> {
        fn drop(&mut self) {
            // With the job unloaded nothing starts it again, neither here nor in the helper that watches over a reload.
            fs::remove_file(self.0.path("loaded")).ok();
            let pid = fs::read_to_string(self.0.path("job.pid"));
            if let Some(pid) = pid.ok().and_then(|p| p.trim().parse().ok()) {
                // SAFETY: the PID is the daemon this test's launchctl started.
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
        }
    }

    let env = Env::sandboxed();
    let job = Job(&env);
    let stub = env.path("bin/launchctl");
    fs::write(
        &stub,
        format!(
            r#"#!/bin/sh
cd '{dir}' || exit 1
alive() {{ [ -f job.pid ] && kill -0 "$(cat job.pid)" 2>/dev/null; }}
case "$1" in
  print)
    [ -f loaded ] || exit 113
    echo "	path = $HOME/Library/LaunchAgents/dev.zilly.ccm-daemon.plist"
    if alive; then echo "	pid = $(cat job.pid)"; fi ;;
  bootstrap) : > loaded ;;
  bootout) rm -f loaded ;;
  kickstart)
    [ -f loaded ] || exit 113
    if [ -f block ]; then
      rm block
      echo "$PPID" > blocked
      while kill -0 "$PPID" 2>/dev/null && [ ! -f release ]; do sleep 0.05; done
      exit 1
    fi
    if [ -f exiting ]; then rm exiting; echo ignored >> ignored; exit 0; fi
    alive && exit 0
    '{ccm}' _daemon --persist </dev/null >/dev/null 2>&1 &
    echo $! > job.pid.tmp && mv job.pid.tmp job.pid ;;
esac
"#,
            dir = env.dir.path().display(),
            ccm = env!("CARGO_BIN_EXE_ccm"),
        ),
    )
    .unwrap();
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir(env.path("tmp")).unwrap();
    // A root override would bypass the LaunchAgent, so HOME and TMPDIR alone keep this daemon private.
    let command = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ccm"));
        cmd.args(args)
            .env_clear()
            .env("PATH", format!("{}:/usr/bin:/bin", env.path("bin").display()))
            .env("HOME", env.path("home"))
            .env("TMPDIR", env.path("tmp"))
            .current_dir(env.path("work"))
            .stdin(Stdio::null());
        cmd
    };
    let ccm = |args: &[&str]| command(args).output().unwrap();
    let out = ccm(&["daemon", "install"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let old = job.pid();

    fs::write(env.path("exiting"), "").unwrap();
    if kill_caller {
        fs::write(env.path("block"), "").unwrap();
        let mut caller = command(&["daemon", "reload"]).spawn().unwrap();
        wait_for(|| {
            fs::read_to_string(env.path("blocked"))
                .is_ok_and(|pid| pid.trim() == caller.id().to_string())
        });
        caller.kill().unwrap();
        assert!(!caller.wait().unwrap().success());
        fs::write(env.path("release"), "").unwrap();
        wait_for(|| {
            env.path("ignored").is_file()
                && job.pid() != old
                && !stdout(&ccm(&["_attach", "--probe"])).is_empty()
        });
    } else {
        let out = ccm(&["daemon", "reload"]);
        assert!(out.status.success(), "{}", stderr(&out));
    }
    assert!(env.path("ignored").exists());
    assert_ne!(job.pid(), old);
    let out = ccm(&["_attach", "--probe"]);
    assert!(out.status.success(), "{}", stderr(&out));
    // It starts the daemon again when it finds none, so it must be over before this test ends its own.
    let helper = format!("_daemon --recover-reload {old}$");
    wait_for(|| {
        let found = Command::new("pgrep").args(["-f", "--", &helper]).output();
        found.unwrap().stdout.is_empty()
    });
}

#[test]
fn intentional_reload_exits_zero_and_waits_for_a_new_process() {
    let env = Env::sandboxed();
    let cfg = config(&env, "test");
    let mut outgoing = env.ccm(&["_daemon", "--persist"]).spawn().unwrap();
    wait_for(|| client::running(&cfg).unwrap());
    let replaced = env.run(&["daemon", "reload", "--json"]);
    assert!(replaced.status.success(), "{replaced:?}");
    wait_for(|| outgoing.try_wait().unwrap().is_some());
    assert_eq!(outgoing.wait().unwrap().code(), Some(0));
    assert_ne!(index(&env).pid, outgoing.id());
    assert!(client::running(&cfg).unwrap());
}

#[test]
fn forced_reload_preserves_cards_status_and_commands() {
    let env = Env::sandboxed();
    fs::create_dir_all(env.path("config")).unwrap();
    fs::write(
        env.path("config/config.json"),
        r#"{"integrations":{"publishStatus":true}}"#,
    )
    .unwrap();
    let id = spawn(&env, "ask");
    let card = || {
        let (code, Response::Waited(report)) =
            env.json(&["session", "wait", &id, "--timeout", "4s"])
        else {
            panic!()
        };
        assert_eq!(code, 2, "{report:?}");
        report.sessions[0].card.clone().unwrap().request
    };
    let request = card();
    let a = card_index(&env);
    let out = env.run(&["daemon", "reload", "--json"]);
    assert!(
        out.status.success() && stdout(&out).contains("\"reloaded\":true"),
        "{out:?}"
    );
    let b = index(&env);
    assert_ne!(a.pid, b.pid);
    assert_eq!(a.sessions, b.sessions);
    assert_eq!(card(), request);
    let status: serde_json::Value =
        serde_json::from_slice(&fs::read(env.path("config/session-status.json")).unwrap()).unwrap();
    assert_eq!(status["sessions"][&id]["hosted"], true, "{status}");
    assert_eq!(
        env.json(&["session", "answer", &id, &request, "--allow"]).0,
        0
    );
    assert_eq!(env.json(&["session", "wait", &id, "--timeout", "4s"]).0, 0);
    assert_eq!(env.json(&["session", "send", &id, "hang"]).0, 0);
    assert!(env.run(&["daemon", "reload"]).status.success());
    let listed = env.json(&["session", "ls", "--live"]).1;
    assert!(
        matches!(&listed, Response::Listing(l) if l.sessions[0].state == State::Running),
        "{listed:?}"
    );
    assert_eq!(env.json(&["session", "stop", &id]).0, 0);
    assert_eq!(env.json(&["session", "wait", &id, "--timeout", "4s"]).0, 0);
    assert_eq!(env.json(&["session", "close", &id]).0, 0);
    assert!(index(&env).sessions.is_empty());
}

#[test]
fn reload_preserves_the_timeout_and_silence_budgets() {
    let env = Env::sandboxed();
    let id = spawn(&env, "hang");
    let cfg = config(&env, "test");
    let mut timeout = client::request(&cfg, &waited(&id, 700), None)
        .unwrap()
        .deadline(LIMIT);
    let quiet = Request::Wait(WaitSpec {
        sessions: vec![id],
        quiet_ms: Some(700),
        timeout_ms: Some(5000),
        ..Default::default()
    });
    let mut silent = client::request(&cfg, &quiet, None).unwrap().deadline(LIMIT);
    let before = Instant::now();
    std::thread::park_timeout(Duration::from_millis(430));
    assert!(env.run(&["daemon", "reload"]).status.success());
    for (stream, wake) in [(&mut timeout, Wake::Timeout), (&mut silent, Wake::Quiet)] {
        let Response::Waited(report) = stream.next().unwrap().unwrap() else {
            panic!()
        };
        assert_eq!(report.sessions[0].wake, wake);
    }
    assert!(
        before.elapsed() < Duration::from_millis(1050),
        "resubscription must not restart either timer"
    );
}

#[test]
fn a_crashed_daemon_leaves_a_live_card_answerable_without_a_handoff_file() {
    let env = Env::sandboxed();
    let id = spawn(&env, "ask");
    let cfg = config(&env, "test");
    let (2, Response::Waited(report)) = env.json(&["session", "wait", &id, "--timeout", "4s"])
    else {
        panic!()
    };
    let request = &report.sessions[0].card.as_ref().unwrap().request;
    let first = card_index(&env);
    let pid = i32::try_from(first.pid).unwrap();
    assert!(pid > 0);
    // SAFETY: the PID is the daemon in this test's private live index.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGKILL) }, 0);
    assert!(lock::await_exit(&cfg, LIMIT));
    assert!(!env.path("run/handoff.json").exists());
    let (2, Response::Waited(report)) = env.json(&["session", "wait", &id, "--timeout", "4s"])
    else {
        panic!()
    };
    assert_eq!(&report.sessions[0].card.as_ref().unwrap().request, request);
    assert_eq!(first.sessions, index(&env).sessions);
    assert_eq!(
        env.json(&["session", "answer", &id, request, "--allow"]).0,
        0
    );
    assert_eq!(env.json(&["session", "wait", &id, "--timeout", "4s"]).0, 0);
}

#[test]
fn a_killed_shim_can_resume_in_the_same_daemon() {
    let env = Env::sandboxed();
    let id = spawn(&env, "hang");
    wait_for(|| env.path("work/worker").exists());
    let daemon = index(&env).pid;
    let locks = lock::sessions(&config(&env, "test"));
    let shim = locks.holder(&id).unwrap().pid;
    assert!(shim > 0 && shim as u32 != daemon);
    let socket = env.path(&format!("run/shims/{id}.sock"));
    // SAFETY: the sandbox lock names the shim for this test's session.
    assert_eq!(unsafe { libc::kill(shim, libc::SIGKILL) }, 0);
    wait_for(|| index(&env).sessions.is_empty() && locks.holder(&id).is_none());
    assert!(socket.exists(), "SIGKILL must exercise an abandoned socket");
    let (code, result) = env.json(&["session", "send", &id, "resume"]);
    assert_eq!(code, 0, "{result:?}");
    let (code, report) = env.json(&["session", "wait", &id, "--timeout", "4s"]);
    assert_eq!(
        code, 0,
        "rebind the dead shim's socket under the session lock: {report:?}"
    );
    assert_eq!(index(&env).pid, daemon);
    assert_ne!(locks.holder(&id).unwrap().pid, shim);
    assert!(socket.exists());
}

/// The next connection to a stand-in daemon, with the request it sent.
fn take(old: &UnixListener) -> (UnixStream, String) {
    old.set_nonblocking(true).unwrap();
    let mut accepted = None;
    wait_for(|| {
        accepted = old.accept().ok();
        accepted.is_some()
    });
    let (stream, _) = accepted.unwrap();
    stream.set_nonblocking(false).unwrap();
    stream.set_read_timeout(Some(LIMIT)).unwrap();
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).unwrap();
    (stream, line)
}

fn answer_hello(mut stream: UnixStream, line: &str, cfg: &OrchConfig) {
    assert!(line.contains("\"hello\""), "{line}");
    let hello = Response::Hello {
        build: cfg.build_id.clone(),
        checks_roots: true,
        protocol: client::PROTOCOL,
        line: claude_code_manager_orch::protocol::LINE_MAX,
        duplex: true,
        retiring: false,
        busy: false,
    };
    writeln!(stream, "{}", claude_code_manager_orch::protocol::line(&hello)).unwrap();
}

/// The lock a client holds while it replaces the daemon.
fn swapping(env: &Env, cfg: &OrchConfig) -> impl Drop {
    let mut runtime = lock::sessions(cfg);
    runtime.dir = env.path("run");
    runtime.acquire("reload").unwrap()
}

/// Stands in for a daemon that stops with `op` accepted but never taken, then hands over to a real one.
fn hand_over_dropping(env: &Env, cfg: &OrchConfig, old: UnixListener, op: &str) {
    let (mut stream, mut line) = take(&old);
    if op == "wait" {
        answer_hello(stream, &line, cfg);
        (stream, line) = take(&old);
    }
    assert!(line.contains(&format!("\"{op}\"")), "{line}");
    let swap = swapping(env, cfg);
    drop((stream, old));
    fs::remove_file(cfg.socket()).unwrap();
    client::spawn_daemon(cfg, starter(env, cfg)).unwrap();
    drop(swap);
}

/// The daemon answers the handshake and is gone when the wait connects again.
#[test]
fn a_wait_that_finds_no_socket_during_a_swap_never_starts_a_daemon_of_its_own() {
    let env = Env::sandboxed();
    let cfg = config(&env, "test");
    cfg.prepare_runtime().unwrap();
    let old = UnixListener::bind(cfg.socket()).unwrap();
    let mut waiter = env
        .ccm(&["session", "wait", "none", "--timeout", "4s", "--json"])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let (stream, line) = take(&old);
    let swap = swapping(&env, &cfg);
    drop(old);
    fs::remove_file(cfg.socket()).unwrap();
    answer_hello(stream, &line, &cfg);
    // Long enough for a waiter that does not hold back to bring its own daemon up.
    let until = Instant::now() + Duration::from_millis(700);
    while Instant::now() < until {
        assert!(
            !cfg.socket().exists(),
            "the waiter started a daemon during the swap"
        );
        std::thread::park_timeout(Duration::from_millis(5));
    }
    client::spawn_daemon(&cfg, starter(&env, &cfg)).unwrap();
    let replacement = index(&env).pid;
    drop(swap);
    waiter.wait().unwrap();
    assert_eq!(index(&env).pid, replacement);
}

#[test]
fn a_watch_started_between_daemons_waits_for_the_replacement() {
    let env = Env::sandboxed();
    let cfg = config(&env, "test");
    cfg.prepare_runtime().unwrap();
    let swap = swapping(&env, &cfg);
    let mut watcher = env
        .ccm(&["session", "watch", "--json"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // Gives a watch that does not wait the time to give up; a slower one still passes.
    std::thread::park_timeout(Duration::from_millis(300));
    client::spawn_daemon(&cfg, starter(&env, &cfg)).unwrap();
    drop(swap);
    let mut first = String::new();
    BufReader::new(watcher.stdout.take().unwrap())
        .read_line(&mut first)
        .unwrap();
    watcher.kill().ok();
    watcher.wait().unwrap();
    assert!(first.contains("\"watching\""), "{first}");
}

#[test]
fn a_request_an_exiting_daemon_never_took_is_answered_by_its_replacement() {
    for op in ["hello", "wait", "watch"] {
        let env = Env::sandboxed();
        let id = spawn(&env, "hi");
        assert_eq!(env.json(&["session", "wait", &id, "--timeout", "4s"]).0, 0);
        let cfg = config(&env, "test");
        let pid = i32::try_from(index(&env).pid).unwrap();
        // SAFETY: the PID is the daemon in this test's private live index.
        assert_eq!(unsafe { libc::kill(pid, libc::SIGKILL) }, 0);
        assert!(lock::await_exit(&cfg, LIMIT));
        fs::remove_file(cfg.socket()).unwrap();
        let old = UnixListener::bind(cfg.socket()).unwrap();
        let args: &[&str] = match op {
            "watch" => &["session", "watch", &id, "--json"],
            _ => &["session", "wait", &id, "--timeout", "8s", "--json"],
        };
        let mut client = env.ccm(args).stdout(Stdio::piped()).spawn().unwrap();
        hand_over_dropping(&env, &cfg, old, op);
        if op == "watch" {
            let mut first = String::new();
            BufReader::new(client.stdout.take().unwrap())
                .read_line(&mut first)
                .unwrap();
            client.kill().ok();
            client.wait().unwrap();
            assert!(first.contains("\"watching\""), "{first}");
        } else {
            let out = client.wait_with_output().unwrap();
            assert!(out.status.success(), "{op}: {}", stdout(&out));
            assert_eq!(stdout(&out).lines().count(), 1, "{op}");
        }
    }
}
