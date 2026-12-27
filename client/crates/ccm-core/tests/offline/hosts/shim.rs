use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ccm_core::agy::AgyDriverFactory;
use ccm_core::hosts::Cli;
use ccm_core::process::wait_group_gone;
use ccm_core::session_lock::LockDir;
use ccm_core::shim::ShimConfig;
use ccm_core::timing::poll_until;
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, HostPhase};
use ccm_domain::backend::request::RequestAnswer;
use ccm_domain::session::SessionState;
use ccm_domain::{Command, Event, Provider};

use super::{Harness, path};
use crate::cli::{agy_trace, at_hold, fifo, hold, logged, replay, script};
use crate::{MAIN, NEVER, ended, sid};

const TTL: Duration = Duration::from_millis(500);

#[test]
fn subprocess() {
    if std::env::var_os("CCM_SHIM_HARNESS").is_some() {
        println!();
        ccm_core::shim::serve(std::io::stdin().lock()).unwrap();
    }
}

fn setup(dir: &Path) -> (ShimConfig, LockDir) {
    let exe = std::env::var_os("CCM_SHIM_TEST_EXE").map(PathBuf::from).unwrap_or_else(|| {
        let test = std::env::current_exe().unwrap();
        script(
            &dir.join("ccm"),
            &format!(
                "test \"$1\" = _shim || exit 1\nexport CCM_SHIM_HARNESS=1\nexec '{}' --exact hosts::shim::subprocess --nocapture",
                test.display()
            ),
        )
    });
    let config = ShimConfig { exe, dir: dir.join("s"), idle_ttl: TTL };
    let locks = LockDir { dir: dir.join("locks"), owner: "offline".into() };
    (config, locks)
}

fn daemon(config: &ShimConfig, locks: &LockDir, args: Vec<String>) -> Harness {
    let (config, locks) = (config.clone(), locks.clone());
    let mut h = Harness::with(Arc::new(AgyDriverFactory), move |launch, _| {
        launch.shims = Some(config);
        launch.locks = Some(locks);
        launch.agy = Cli { program: replay().into(), args, ..Cli::default() };
    });
    h.window(MAIN);
    h
}

#[test]
fn rekeys_replays_a_card_accepts_its_answer_and_reaps_after_detached_completion() {
    let dir = tempfile::tempdir().unwrap();
    let (config, locks) = setup(dir.path());
    let launch = sid("launch");
    let socket = config.dir.join("launch.sock");
    let request = fifo(dir.path(), "request");
    let end = fifo(dir.path(), "end");
    let log = dir.path().join("stdin");
    let mut args = vec![agy_trace("acp-session"), "--log".into(), path(&log)];
    args.extend(hold("session/request_permission", &request));
    args.extend(hold("\"id\":7", &end));
    let mut first = daemon(&config, &locks, args);
    first.hosts.mint(launch.clone(), Provider::Agy, path(&first.work()));
    first.send(&launch, MAIN, "reply ok");
    assert!(first.hosts.generation(&launch).is_some(), "{:?}", first.drain());
    let Event::SessionRekeyed { from, to } = first.until("rekey", |e| matches!(e, Event::SessionRekeyed { .. })) else { panic!() };
    assert_eq!(from, launch);
    first.chat_until(&to, "first reply", ended);
    let pgid = first.hosts.pgid(&launch).unwrap();
    let holder = locks.holder(to.as_str()).unwrap();
    assert_ne!(holder.pid, std::process::id() as i32);
    assert_eq!(socket.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    first.send(&launch, MAIN, "echo hi");
    let release = at_hold(&request);
    first.hosts.detach_for_reload();
    assert!(first.hosts.activity().is_empty());
    assert!(!poll_until(TTL * 2, || !socket.exists()), "an active CLI must survive the idle deadline");
    drop(release);
    assert!(!poll_until(TTL * 2, || !socket.exists()), "a card must survive the idle deadline");
    assert!(locks.acquire(to.as_str()).is_err());
    assert_eq!(locks.holder(to.as_str()), Some(holder.clone()));

    let mut second = daemon(&config, &locks, vec![]);
    let attached = second.hosts.attach_shims().unwrap();
    let [hello] = attached.as_slice() else { panic!("{attached:?}") };
    assert_eq!((&hello.launch_id, &hello.canonical_id), (&launch, &to));
    assert_eq!(second.hosts.current(&launch), to);
    assert_eq!(hello.pid, holder.pid as u32);
    assert_eq!(second.hosts.pgid(&to), Some(pgid));
    assert_eq!(hello.phase, HostPhase::Live);
    assert_eq!(second.hosts.activity()[0].state, SessionState::AwaitingInput);
    assert!(hello.waiting_since_ms.is_some());
    assert_eq!(second.hosts.activity()[0].waiting_since_ms, hello.waiting_since_ms);
    let [card] = hello.snapshot.requests.as_slice() else { panic!("{hello:?}") };
    let asked = ChatEvent::Request { card: card.clone() };
    assert!(hello.buffered.contains(&asked));
    assert_eq!(second.chats(&to).iter().filter(|e| **e == asked).count(), 1);
    second.cmd(Command::ClaimHosts { key: MAIN.into(), sessions: vec![launch.clone()] });
    assert_eq!(second.hosts.activity()[0].window.as_deref(), Some(MAIN));
    second.chat(&launch, MAIN, ChatCommand::Close { force: false });
    second.chat_until(&to, "close refusal", |e| matches!(e, ChatEvent::CloseRefused { .. }));
    second.chat(
        &launch,
        MAIN,
        ChatCommand::Answer { request: card.id.clone(), answer: RequestAnswer::Permit { option: "allow".into(), reason: None } },
    );
    second.chat_until(&to, "answer", |e| matches!(e, ChatEvent::RequestSettled { ok: true, .. }));
    let finish = at_hold(&end);
    assert!(logged(&log).iter().any(|l| l["result"]["outcome"]["optionId"] == "allow"));
    second.hosts.detach_for_reload();
    drop(finish);
    assert!(!poll_until(TTL / 3, || !socket.exists()));
    let mut third = daemon(&config, &locks, vec![]);
    let hello = third.hosts.attach_shims().unwrap().pop().unwrap();
    assert_eq!(hello.buffered.iter().filter(|e| ended(e)).count(), 1);
    assert_eq!(third.chats(&to).iter().filter(|e| ended(e)).count(), 1);
    assert_eq!(hello.state, SessionState::Idle);
    assert_eq!(hello.waiting_since_ms, None);
    assert_eq!(third.hosts.activity()[0].waiting_since_ms, None);
    assert!(hello.snapshot.requests.is_empty());
    assert_eq!(locks.holder(to.as_str()), Some(holder));
    third.hosts.detach_for_reload();
    assert!(poll_until(NEVER, || !socket.exists()), "idle shim must unlink its socket");
    assert!(wait_group_gone(pgid, NEVER));
    assert!(locks.holder(to.as_str()).is_none());
}

#[test]
fn scan_removes_only_dead_sockets() {
    let dir = tempfile::tempdir().unwrap();
    let (config, locks) = setup(dir.path());
    ccm_core::transport::local::prepare_runtime(&config.dir).unwrap();
    let dead = config.dir.join("dead.sock");
    drop(UnixListener::bind(&dead).unwrap());
    let gone = config.dir.join("gone.sock");
    let listener = UnixListener::bind(&gone).unwrap();
    let peer = std::thread::spawn(move || {
        let stream = listener.accept().unwrap();
        let inherited = listener.try_clone().unwrap();
        drop(listener);
        drop(stream);
        inherited.set_nonblocking(true).unwrap();
        assert!(poll_until(NEVER, || inherited.accept().is_ok()), "a failed handshake must be followed by a liveness check");
    });
    let file = config.dir.join("keep.sock");
    std::fs::write(&file, "keep").unwrap();
    assert!(daemon(&config, &locks, vec![]).hosts.attach_shims().unwrap().is_empty());
    peer.join().unwrap();
    assert!(!dead.exists() && !gone.exists() && file.exists());
}

#[test]
fn uuid_socket_survives_eof_and_disk_sync_settles_before_return() {
    let dir = tempfile::tempdir().unwrap();
    let (mut config, locks) = setup(dir.path());
    config.dir = dir.path().join("private/runtime/shims/under/a/long/directory/for/the/unix/socket");
    let launch = sid(&uuid::Uuid::new_v4().to_string());
    let socket = config.dir.join(format!("{launch}.sock"));
    let end = fifo(dir.path(), "first");
    let mut args = vec![agy_trace("acp-session")];
    args.extend(hold("\"id\":6", &end));
    let mut first = daemon(&config, &locks, args);
    first.hosts.mint(launch.clone(), Provider::Agy, path(&first.work()));
    let prompt = first.send(&launch, MAIN, "reply ok");
    assert!(first.hosts.generation(&launch).is_some(), "{:?}", first.drain());
    let release = at_hold(&end);
    first.until("answer text", |e| matches!(e, Event::Chat(env) if matches!(env.event, ChatEvent::Delta { .. })));
    let to = first.hosts.current(&launch);
    let pgid = first.hosts.pgid(&to).unwrap();
    let db = super::agy::steps_db(&first, &to);
    super::agy::user(&db, 0, "reply ok");
    first.hosts.before_disk_delta(&launch);
    assert!(
        first.chats(&to).iter().any(|e| matches!(e, ChatEvent::PromptSettled { prompt: p, .. } if p == &prompt)),
        "DiskSynced must follow the driver's settlement"
    );
    drop(first.hosts);
    let mut second = daemon(&config, &locks, vec![]);
    let hello = second.hosts.attach_shims().unwrap().pop().unwrap();
    assert_eq!(hello.pgid, Some(pgid));
    assert!(hello.snapshot.stream.iter().any(|e| matches!(e, ChatEvent::Delta { text, .. } if text == "ok")));
    drop(release);
    second.chat_until(&to, "reply", ended);
    second.chat(&launch, MAIN, ChatCommand::Close { force: true });
    second.chat_until(&to, "exit", |e| matches!(e, ChatEvent::Exit { exit } if exit.closed));
    assert!(poll_until(NEVER, || !socket.exists()));
    assert!(wait_group_gone(pgid, NEVER));
}

#[test]
fn claude_and_codex_keep_separate_groups_and_shutdown_closes_both() {
    let dir = tempfile::tempdir().unwrap();
    let (mut config, locks) = setup(dir.path());
    config.idle_ttl = NEVER;
    let mut first = daemon(&config, &locks, vec![]);
    let trace = crate::cli::codex_trace("turn-text-0.175.0");
    let thread = sid(&crate::cli::codex_thread(&trace, "c"));
    first.hosts.configure(|launch| {
        launch.claude_config_dir = Some(launch.claude_root.clone());
        launch.claude = Cli { program: replay().into(), args: vec![crate::cli::claude_trace("turn-reply")], ..Cli::default() };
        launch.codex_home = dir.path().join("codex");
        std::fs::create_dir(&launch.codex_home).unwrap();
        launch.codex = Cli { program: replay().into(), args: vec![trace], ..Cli::default() };
    });
    let claude = first.minted(Provider::Claude);
    first.send(&claude, MAIN, "hello");
    first.chat_until(&claude, "Claude reply", ended);
    let codex = first.minted(Provider::Codex);
    first.send(&codex, MAIN, "hello");
    first.chat_until(&thread, "Codex reply", ended);
    let a = first.hosts.pgid(&claude).unwrap();
    let b = first.hosts.pgid(&codex).unwrap();
    assert_ne!(a, b);
    first.hosts.detach_for_reload();
    let second = daemon(&config, &locks, vec![]);
    assert_eq!(second.hosts.attach_shims().unwrap().len(), 2);
    assert_eq!(second.hosts.current(&codex), thread);
    assert_eq!(second.hosts.pgid(&claude), Some(a));
    assert_eq!(second.hosts.pgid(&thread), Some(b));
    assert!(second.hosts.attach_shims().unwrap().is_empty());
    second.hosts.shutdown();
    assert!(second.hosts.activity().is_empty());
    assert!(wait_group_gone(a, NEVER) && wait_group_gone(b, NEVER));
}

#[test]
fn a_broken_link_reattaches_the_same_rekeyed_generation() {
    use ccm_core::transport::framing;
    use ccm_domain::backend::shim::{ShimRequest, ShimResponse};
    use std::os::unix::net::UnixStream;

    let dir = tempfile::tempdir().unwrap();
    let (config, locks) = setup(dir.path());
    let launch = sid("bridge");
    let gate = fifo(dir.path(), "reply");
    let mut args = vec![agy_trace("acp-session")];
    args.extend(hold("\"id\":6", &gate));
    let mut first = daemon(&config, &locks, args);
    first.hosts.mint(launch.clone(), Provider::Agy, path(&first.work()));
    first.send(&launch, MAIN, "reply ok");
    let release = at_hold(&gate);
    first.until("answer text", |e| matches!(e, Event::Chat(env) if matches!(env.event, ChatEvent::Delta { .. })));
    let id = first.hosts.current(&launch);
    let identity = first.hosts.shim_identity(&launch).unwrap();
    first.hosts.detach_for_reload();

    // Proxy one handshake so we can cut the link independently of the shim and its listening socket.
    let socket = config.dir.join("bridge.sock");
    let live = config.dir.join("live");
    std::fs::rename(&socket, &live).unwrap();
    let listener = UnixListener::bind(&socket).unwrap();
    let backend = UnixStream::connect(&live).unwrap();
    let proxy = std::thread::spawn(move || {
        let (front, _) = listener.accept().unwrap();
        let attach: ShimRequest = framing::read(&front).unwrap();
        framing::write(&backend, &attach).unwrap();
        let hello: ShimResponse = framing::read(&backend).unwrap();
        framing::write(&front, &hello).unwrap();
        (front, backend)
    });
    let mut second = daemon(&config, &locks, vec![]);
    assert_eq!(second.hosts.attach_shims().unwrap().len(), 1);
    let (front, backend) = proxy.join().unwrap();
    let generation = second.hosts.generation(&launch).unwrap();
    second.chat_until(&id, "initial snapshot", |e| matches!(e, ChatEvent::Snapshot { .. }));
    second.cmd(Command::ClaimHosts { key: MAIN.into(), sessions: vec![id.clone()] });
    std::fs::rename(live, socket).unwrap();
    drop(backend);
    drop(front);
    let next = second.chat_until(&id, "reconnect snapshot", |e| matches!(e, ChatEvent::Snapshot { .. } | ChatEvent::Exit { .. }));
    drop(release);
    assert!(matches!(next.event, ChatEvent::Snapshot { .. }), "socket EOF is not a shim exit: {next:?}");
    assert_eq!(second.hosts.generation(&launch), Some(generation));
    assert_eq!(second.hosts.shim_identity(&launch), Some(identity));
    assert_eq!(second.hosts.activity()[0].window.as_deref(), Some(MAIN));
    second.chat_until(&id, "completion", ended);
    second.send(&launch, MAIN, "echo hi");
    second.chat_until(&id, "next card", |e| matches!(e, ChatEvent::Request { .. }));
    second.hosts.shutdown();
}
