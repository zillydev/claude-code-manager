use std::ops::{Deref, DerefMut};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ccm_core::hosts::{Cli, Clis, wall_clock};
use ccm_core::process::wait_group_gone;
use ccm_core::session_lock::LockDir;
use ccm_core::shim::ShimConfig;
use ccm_core::timing::{HOST_END, poll_until};
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, HostPhase};
use ccm_domain::backend::request::RequestAnswer;
use ccm_domain::session::SessionState;
use ccm_domain::{Command, Event, Provider};

use super::{Harness, path};
use crate::cli::{agy_trace, at_hold, fifo, hold, logged, replay, script};
use crate::http::Server;
use crate::{MAIN, NEVER, ended, sid};

const TTL: Duration = Duration::from_millis(500);

#[test]
fn subprocess() {
    if std::env::var_os("CCM_SHIM_HARNESS").is_some() {
        println!();
        ccm_core::shim::serve(std::io::stdin().lock()).unwrap();
    }
}

/// Where a test's shims are. One outlives the daemon, and a turn or a card keeps it for good: what a failed test leaves ends
/// with this.
pub struct Shims {
    config: ShimConfig,
    locks: LockDir,
}

impl Deref for Shims {
    type Target = ShimConfig;

    fn deref(&self) -> &ShimConfig {
        &self.config
    }
}

impl DerefMut for Shims {
    fn deref_mut(&mut self) -> &mut ShimConfig {
        &mut self.config
    }
}

impl Drop for Shims {
    fn drop(&mut self) {
        let files = std::fs::read_dir(&self.locks.dir).into_iter().flatten().flatten();
        let sessions = files.filter_map(|file| Some(file.path().file_stem()?.to_str()?.to_owned()));
        for shim in sessions.filter_map(|session| self.locks.holder(&session)).filter(|shim| shim.pid != std::process::id() as i32) {
            // SAFETY: kill(2) reads no memory of ours; the process it names holds the lock right now.
            unsafe { libc::kill(shim.pid, libc::SIGKILL) };
        }
    }
}

pub fn setup(dir: &Path) -> (Shims, LockDir) {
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
    (Shims { config, locks: locks.clone() }, locks)
}

fn daemon(config: &ShimConfig, locks: &LockDir, args: Vec<String>) -> Harness {
    let (config, locks) = (config.clone(), locks.clone());
    let mut h = Harness::with(Arc::new(Clis { clock: wall_clock() }), move |launch, _| {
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
fn a_shim_checks_for_itself_that_it_rests_before_close_idle_ends_it() {
    let dir = tempfile::tempdir().unwrap();
    let (mut config, locks) = setup(dir.path());
    config.idle_ttl = NEVER;
    let end = fifo(dir.path(), "first");
    let mut args = vec![agy_trace("acp-session")];
    args.extend(hold("\"id\":6", &end));
    let mut h = daemon(&config, &locks, args);
    let launch = h.minted(Provider::Agy);
    h.send(&launch, MAIN, "reply ok");
    let release = at_hold(&end);
    h.chat(&launch, MAIN, ChatCommand::CloseIdle);
    drop(release);
    let over = |e: &Event| matches!(e, Event::Chat(env) if ended(&env.event) || matches!(env.event, ChatEvent::Exit { .. }));
    let Event::Chat(env) = h.until("the turn's end", over) else { panic!() };
    assert!(ended(&env.event), "the turn it was running ran on: {:?}", env.event);
    let to = h.hosts.current(&launch);
    assert!(poll_until(NEVER, || h.hosts.activity().iter().all(|a| a.state == SessionState::Idle)));
    h.chat(&launch, MAIN, ChatCommand::CloseIdle);
    h.chat_until(&to, "exit", |e| matches!(e, ChatEvent::Exit { exit } if exit.closed));
}

#[test]
fn a_shim_that_a_test_leaves_at_a_card_ends_with_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    let (config, locks) = setup(dir.path());
    let mut h = daemon(&config, &locks, vec![agy_trace("acp-session")]);
    let launch = h.minted(Provider::Agy);
    h.send(&launch, MAIN, "reply ok");
    h.until("the reply", |e| matches!(e, Event::Chat(env) if ended(&env.event)));
    h.send(&launch, MAIN, "echo hi");
    h.until("the card", |e| matches!(e, Event::Chat(env) if matches!(env.event, ChatEvent::Request { .. })));
    let (session, group) = (h.hosts.current(&launch), h.hosts.pgid(&launch).unwrap());
    h.hosts.detach_for_reload();
    assert!(!poll_until(TTL * 2, || locks.holder(session.as_str()).is_none()), "it waits for the answer");
    drop(config);
    assert!(poll_until(NEVER, || locks.holder(session.as_str()).is_none()) && wait_group_gone(group, NEVER));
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

/// A daemon attaches to a shim that is up, and then sends it the prompt. A start that OpenCode refuses outright is over
/// before the first, and one that needs a single answer from the service before the second.
#[test]
fn a_start_refused_before_its_prompt_came_says_why_and_hands_the_prompt_back() {
    let dir = tempfile::tempdir().unwrap();
    let (config, locks) = setup(dir.path());
    let home = dir.path().join("opencode");
    let (settings, state) = (home.join("config/opencode"), home.join("state/opencode"));
    for folder in [&settings, &state] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let info = serde_json::json!({"pid": std::process::id(), "version": "2.5.0"});
    let (url, _asked) = Server::answering(move |_| (200, info.to_string()));
    let mut h = daemon(&config, &locks, vec![]);
    h.hosts.configure(|launch| {
        launch.opencode = Cli { program: "/usr/bin/false".into(), env: vec![("CCM_OPENCODE_HOME".into(), path(&home))], ..Cli::default() };
    });
    let mut refused = |why: &str| {
        for _ in 0..12 {
            let (session, sent) = (h.minted(Provider::OpenCode), Instant::now());
            h.send(&session, MAIN, "go");
            let ended = h.chat_until(&session, "the exit", |e| matches!(e, ChatEvent::Exit { .. }));
            assert!(sent.elapsed() < HOST_END, "the prompt came, so there was nothing more to wait for");
            let ChatEvent::Exit { exit } = ended.event else { panic!() };
            assert!(exit.at_start && exit.stderr_tail.concat().contains(why), "{exit:?}");
            assert_eq!(h.returned_texts(&session), ["go"]);
        }
    };
    std::fs::write(settings.join("service.json"), r#"{"disabled":true}"#).unwrap();
    refused("switched off");
    let older = serde_json::json!({"id": "one", "url": url, "password": "x", "pid": std::process::id(), "version": "2.5.0"});
    std::fs::write(state.join("service.json"), older.to_string()).unwrap();
    refused("OpenCode 2.6 or later is needed");
}

/// The shim ended, and only then would have read the prompt: this side alone knows of it.
#[test]
fn a_prompt_that_crosses_the_end_of_a_host_comes_back_once() {
    use ccm_core::transport::framing;
    use ccm_domain::backend::chat::HostExit;
    use ccm_domain::backend::shim::{ShimRequest, ShimResponse};
    use std::os::unix::net::UnixStream;

    let dir = tempfile::tempdir().unwrap();
    let (config, locks) = setup(dir.path());
    let launch = sid("bridge");
    let mut first = daemon(&config, &locks, vec![agy_trace("acp-session")]);
    first.hosts.mint(launch.clone(), Provider::Agy, path(&first.work()));
    first.send(&launch, MAIN, "reply ok");
    first.until("the reply", |e| matches!(e, Event::Chat(env) if ended(&env.event)));
    let id = first.hosts.current(&launch);
    first.hosts.detach_for_reload();

    // Stands between the next daemon and the shim, which a prompt sent while `crosses` never reaches.
    let (socket, live) = (config.dir.join("bridge.sock"), config.dir.join("live"));
    std::fs::rename(&socket, &live).unwrap();
    let listener = UnixListener::bind(&socket).unwrap();
    let backend = UnixStream::connect(&live).unwrap();
    let proxy = std::thread::spawn(move || {
        let (front, _) = listener.accept().unwrap();
        framing::write(&backend, &framing::read::<ShimRequest>(&front).unwrap()).unwrap();
        framing::write(&front, &framing::read::<ShimResponse>(&backend).unwrap()).unwrap();
        let sent: ShimRequest = framing::read(&front).unwrap();
        assert!(matches!(sent, ShimRequest::Command { command: ChatCommand::Send { .. }, .. }), "{sent:?}");
        let exit = HostExit { closed: true, ..super::script::exit(false) };
        framing::write(&front, &ShimResponse::Exited { exit }).unwrap();
        backend
    });
    let mut second = daemon(&config, &locks, vec![]);
    assert_eq!(second.hosts.attach_shims().unwrap().len(), 1);
    second.send(&launch, MAIN, "echo hi");
    second.chat_until(&id, "the exit", |e| matches!(e, ChatEvent::Exit { .. }));
    assert_eq!(second.returned_texts(&id), ["echo hi"]);
    assert_eq!(second.refusals(&id), [("send".to_owned(), "the session's last host had just ended; send it again".to_owned())]);
    drop(proxy.join().unwrap());
}
