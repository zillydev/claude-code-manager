//! What an older peer is never sent, on the raw bytes: it is a decoder that does not know the word, and these tests are
//! built with today's. Then which daemon a spawn on OpenCode reaches, and whose OpenCode folders that daemon uses.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;

use ccm_core::driver::DriverInput;
use ccm_core::persist::{ConfigDir, ConfigStore};
use ccm_core::transport::framing;
use ccm_domain::backend::chat::{Activity, ChatCommand, ChatEvent, PromptStage};
use ccm_domain::backend::request::{
    Permission, PermissionKind, PermissionOption, RequestBody, RequestCard, RequestSource,
};
use ccm_domain::backend::settings::Config;
use ccm_domain::backend::wire::*;
use ccm_domain::{Command, Provider, SessionId};
use claude_code_manager_core::store::opencode::Home;
use claude_code_manager_core::store::opencode::ids::message_uuid;
use claude_code_manager_core::store::opencode::testkit::{Store, sql};
use claude_code_manager_orch::protocol::{Request, Response, SendAction, code};
use claude_code_manager_orch::{OrchConfig, client, clock::VirtualClock, daemon};

mod callers;
mod life;
mod settings;

use crate::script::{self, Factory, Scripted};
use crate::{NEVER, Rig, send, wait};

const NATIVE: &str = "ses_d43e4c2d8ffe7y0FRdesX63X7G";

/// A desktop as its socket is: what it is sent is kept undecoded.
struct Desktop {
    socket: UnixStream,
    heard: Vec<String>,
}

impl Desktop {
    /// Attached with what today's desktop declares, but for OpenCode unless `knows` it.
    fn attach(rig: &Rig, knows: bool) -> Desktop {
        let mut socket = UnixStream::connect(rig.socket()).unwrap();
        socket.set_read_timeout(Some(NEVER)).unwrap();
        socket.write_all(framing::PREFACE).unwrap();
        let hello = Hello {
            protocol_min: PROTOCOL,
            protocol_max: PROTOCOL,
            build_id: "test".into(),
        };
        let mut desktop = Desktop {
            socket,
            heard: Vec::new(),
        };
        desktop.write(ClientFrame::Hello(hello));
        // Offered to every desktop alike, before the daemon knows which it is.
        let welcome = desktop.read();
        assert!(welcome.contains(r#""opencode""#), "{welcome}");
        let mut capabilities = desktop_capabilities();
        capabilities.retain(|c| knows || c != OPENCODE);
        desktop.write(ClientFrame::Attach(Attach {
            local_preferences: true,
            views: Vec::new(),
            capabilities,
        }));
        desktop.command(Command::WindowOpened {
            key: "main#1".into(),
            window_number: Some(1),
        });
        desktop
    }

    fn write(&mut self, frame: ClientFrame) {
        framing::write(&mut self.socket, &frame).unwrap();
    }

    fn command(&mut self, command: Command) {
        self.write(ClientFrame::Command {
            op_id: 1,
            command: Box::new(WireCommand(command)),
        });
    }

    /// One frame's bytes; every message here is short enough for one.
    fn read(&mut self) -> String {
        let mut size = [0; 4];
        self.socket.read_exact(&mut size).unwrap();
        let mut bytes = vec![0; u32::from_be_bytes(size) as usize];
        self.socket.read_exact(&mut bytes).unwrap();
        String::from_utf8(bytes).unwrap()
    }

    /// Everything sent until `last` arrives.
    fn until(&mut self, last: &str) -> &[String] {
        loop {
            let frame = self.read();
            let ended = frame.contains(last);
            self.heard.push(frame);
            if ended {
                return &self.heard;
            }
        }
    }

    /// Everything sent before the daemon answers a barrier asked for now.
    fn settled(&mut self) -> &[String] {
        self.write(ClientFrame::Barrier { op_id: 77 });
        self.until(r#"{"type":"Ack","data":{"op_id":77}}"#)
    }
}

/// OpenCode's name as a provider, and as its cards' source.
fn names_opencode(frame: &str) -> bool {
    frame.contains(r#""opencode""#) || frame.contains("open_code") || frame.contains(NATIVE)
}

fn permission(id: &str, source: RequestSource) -> ChatEvent {
    let options = [
        ("once", PermissionKind::AllowOnce),
        ("reject", PermissionKind::RejectOnce),
    ];
    let options = options.map(|(id, kind)| PermissionOption {
        id: id.into(),
        label: id.into(),
        kind,
        warning: None,
    });
    let body = RequestBody::Permission(Permission {
        tool: "shell".into(),
        summary: "ls".into(),
        input_json: "{}".into(),
        reason: None,
        default_deny: false,
        options: options.into(),
    });
    ChatEvent::Request {
        card: RequestCard::new(id, source, body, None),
    }
}

fn last_prompt(host: &Scripted) -> ccm_domain::backend::chat::PromptId {
    let prompt = host.inputs().into_iter().rev().find_map(|i| match i {
        DriverInput::Prompt { prompt, .. } => Some(prompt),
        _ => None,
    });
    prompt.unwrap()
}

/// A turn of what a chat sends: activity, a card, a queued prompt and the turn's end.
fn chat(rig: &Rig, session: &str, host: &Scripted, source: RequestSource) {
    host.say(ChatEvent::Activity {
        activity: Activity {
            label: Some("shell".into()),
            ..Activity::default()
        },
    });
    host.say(permission("per_1", source));
    rig.one(send(session, "later", false));
    host.say(ChatEvent::RequestCancelled {
        request: "per_1".into(),
    });
    host.turn_ended("done");
    rig.sync();
}

#[test]
fn a_desktop_that_cannot_decode_opencode_is_sent_no_frame_naming_it() {
    let dir = tempfile::tempdir().unwrap();
    // The user's own settings name it too, from a desktop that knew it.
    let settings =
        ConfigStore::new(ConfigDir::new(&OrchConfig::in_dir(dir.path()).config_dir).config_json());
    let mut chosen = Config::default();
    chosen.sessions.opencode.auto_approve = false;
    chosen.ui.default_provider = Some(Provider::OpenCode);
    chosen.ui.default_new_provider = Provider::OpenCode;
    settings.save(chosen.clone()).unwrap();
    let rig = Rig::start_in(dir);
    let (mut older, mut newer) = (Desktop::attach(&rig, false), Desktop::attach(&rig, true));
    older.settled();
    newer.settled();

    let (spawned, host) = rig.spawn(Provider::OpenCode, Some(NATIVE));
    assert_eq!(spawned, NATIVE);
    chat(&rig, NATIVE, &host, RequestSource::OpenCodePermission);
    // A session of its own from the start screen, whose first prompt starts a host and one that then fails.
    newer.command(Command::NewSession {
        cwd: rig.work(),
        ask: 5,
    });
    newer.until(r#""type":"SessionCreated""#);
    let created: serde_json::Value = serde_json::from_str(newer.heard.last().unwrap()).unwrap();
    let minted = SessionId::new(
        created["data"]["event"]["data"]["session"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    for command in [
        ChatCommand::SetProvider {
            provider: Provider::OpenCode,
        },
        ChatCommand::Send {
            prompt: ccm_domain::backend::chat::PromptId("p".into()),
            text: "go".into(),
            images: Vec::new(),
            mode: Default::default(),
        },
    ] {
        newer.command(Command::Chat {
            session: minted.clone(),
            window: "main#1".into(),
            command,
        });
    }
    let failing = script::next(&rig.started);
    failing.handshake(Some("ses_d43e4c2d8ffeSecondSession00"));
    failing.crash();
    for desktop in [&mut older, &mut newer] {
        desktop.command(Command::LoadSettings);
        desktop.command(Command::Chat {
            session: SessionId::new(NATIVE).unwrap(),
            window: "main#1".into(),
            command: ChatCommand::Snapshot,
        });
    }
    // The other CLIs' sessions still reach both.
    let (claude, host) = rig.spawn(Provider::Claude, None);
    chat(&rig, &claude, &host, RequestSource::ClaudePermission);

    let named: Vec<_> = newer
        .settled()
        .iter()
        .filter(|f| names_opencode(f))
        .collect();
    for what in [
        r#""kind":"info""#,
        r#""kind":"snapshot""#,
        r#""source":"open_code_permission""#,
        r#""type":"SessionRekeyed""#,
        r#""type":"Program""#,
        r#""type":"Settings""#,
        r#""type":"Activity""#,
    ] {
        assert!(
            named.iter().any(|f| f.contains(what)),
            "{what} names OpenCode to a desktop that knows it: {named:#?}"
        );
    }
    let heard = older.settled();
    let named: Vec<_> = heard.iter().filter(|f| names_opencode(f)).collect();
    assert!(named.is_empty(), "an older desktop was sent {named:#?}");
    for what in [
        claude.as_str(),
        r#""source":"claude_permission""#,
        r#""type":"Settings""#,
        r#""provider":"codex""#,
    ] {
        assert!(
            heard.iter().any(|f| f.contains(what)),
            "{what} is still sent: {heard:#?}"
        );
    }

    // It saves the settings back without what it was not shown.
    older.command(Command::SaveSessions(Config::default().sessions));
    older.settled();
    assert_eq!(settings.peek().sessions.opencode, chosen.sessions.opencode);
}

/// What the daemon reads out of OpenCode's database, which says `zebra` wherever the user or the model does.
#[test]
fn a_desktop_that_cannot_decode_opencode_is_sent_nothing_of_its_stored_sessions() {
    let rig = Rig::start();
    let db = Store::at(&rig.dir.path().join("opencode"));
    let mut talk = db.begin(NATIVE, "/work/app", 1_798_452_727_000);
    talk.user("Where is the needle, zebra?")
        .reply("A zebra has the needle.", &[])
        .idle("succeeded")
        .rename("Zebra talk");
    talk.fork("ses_d43e4c2d7ffeForkOfTheFirst", None)
        .user("And here, zebra?");
    let first = message_uuid(&talk.newest("user")).to_string();
    let claude = "aaaaaaaa-1111-4111-8111-000000000001";
    let project = rig.dir.path().join("claude/projects/-work-app");
    std::fs::create_dir_all(&project).unwrap();
    let said = serde_json::json!({
        "type": "user", "uuid": "00000000-0000-4000-8000-000000000001", "sessionId": claude, "cwd": "/work/app",
        "timestamp": "2026-12-28T10:00:00Z", "message": {"role": "user", "content": "Another needle"},
    });
    std::fs::write(project.join(format!("{claude}.jsonl")), format!("{said}\n")).unwrap();

    let asks = |desktop: &mut Desktop| {
        for command in [
            Command::LoadSessions,
            Command::Lineage {
                session: SessionId::new(NATIVE).unwrap(),
            },
            Command::OpenTranscript {
                view: 1,
                session: SessionId::new(NATIVE).unwrap(),
                branch: None,
            },
            // What a bookmark in one asks for.
            Command::MessagePreviews {
                session: SessionId::new(NATIVE).unwrap(),
                messages: vec![first.clone()],
            },
            Command::GlobalFind {
                query: "needle".into(),
                page: 0,
            },
            Command::FindOnMachine {
                request_id: 9,
                query: "needle".into(),
                page: 0,
                after: None,
                before: None,
            },
        ] {
            desktop.command(command);
        }
        // The last command's answer: they are worked in order.
        desktop.until(r#""type":"MachineFind""#).to_vec()
    };
    let names = |frame: &&String| {
        let frame = frame.to_lowercase();
        frame.contains("zebra") || frame.contains(r#""opencode""#) || frame.contains("opencode.db")
    };
    let (mut knows, mut not) = (Desktop::attach(&rig, true), Desktop::attach(&rig, false));
    let newer = asks(&mut knows);
    let named: Vec<_> = newer.iter().filter(names).collect();
    let older = asks(&mut not);
    for what in [
        "Sessions",
        "Lineage",
        "Transcript",
        "MessagePreviews",
        "FindResults",
        "MachineFind",
    ] {
        let what = format!(r#""type":"{what}""#);
        assert!(
            named.iter().any(|f| f.contains(&what)),
            "{what} shows OpenCode's sessions to a desktop that knows it: {named:#?}"
        );
    }
    let named: Vec<_> = older.iter().filter(names).collect();
    assert!(named.is_empty(), "an older desktop was sent {named:#?}");
    for what in ["Sessions", "FindResults", "MachineFind"] {
        let what = format!(r#""type":"{what}""#);
        assert!(
            older
                .iter()
                .any(|f| f.contains(&what) && f.contains(claude)),
            "{what} still shows it Claude's: {older:#?}"
        );
    }
    let refused = r#"{"type":"TranscriptFailed","data":{"view":1,"error":"this app is too old"#;
    assert!(
        older.iter().any(|f| f.contains(refused)),
        "its view waits for nothing: {older:#?}"
    );

    // What follows an open, and what the next discovery finds.
    db.talk(NATIVE).user("A second zebra");
    knows.until(r#""type":"TranscriptDelta""#);
    db.writer
        .execute_batch("alter table session_v2 rename column time_busy to busy_since")
        .unwrap();
    for desktop in [&mut knows, &mut not] {
        desktop.command(Command::LoadSessions);
    }
    knows.until("no such column");
    let named: Vec<_> = not.settled().iter().filter(names).collect();
    assert!(named.is_empty(), "an older desktop was sent {named:#?}");
}

/// While its host streams, the window draws a running call from the stream alone.
#[test]
fn a_running_call_draws_from_its_row_only_once_its_hosted_turn_ends() {
    let rig = Rig::start();
    let db = Store::at(&rig.dir.path().join("opencode"));
    db.writer.execute_batch(&sql("running_tool")).unwrap();
    let session = db.titled("Stopped mid-tool").id;
    let (_, host) = rig.spawn(Provider::OpenCode, Some(&session));
    let mut desktop = Desktop::attach(&rig, true);
    desktop.command(Command::OpenTranscript {
        view: 1,
        session: SessionId::new(&session).unwrap(),
        branch: None,
    });
    let shown = desktop.until(r#""type":"Transcript""#).last().unwrap();
    let call = r#""name":"shell""#;
    assert!(!shown.contains(call), "{shown}");
    host.turn_ended("done");
    let shown = desktop.until(r#""type":"TranscriptDelta""#).last().unwrap();
    assert!(shown.contains(call), "{shown}");
}

/// A request as an older or today's `ccm` writes it, and the daemon's raw answer.
fn line(rig: &Rig, protocol: u32, request: serde_json::Value) -> String {
    let mut stream = UnixStream::connect(rig.socket()).unwrap();
    stream.set_read_timeout(Some(NEVER)).unwrap();
    let mut roots = serde_json::json!({});
    for (key, path) in [
        ("claude_root", "claude"),
        ("claude_config_dir", "claude"),
        ("agy_root", "home/.gemini/antigravity-cli"),
        ("agy_home", "home"),
        ("codex_root", "codex"),
        ("home", "home"),
        ("config_dir", "config"),
        ("state_dir", "state"),
    ] {
        roots[key] = rig
            .dir
            .path()
            .canonicalize()
            .unwrap()
            .join(path)
            .display()
            .to_string()
            .into();
    }
    let envelope = serde_json::json!({
        "build": "test", "protocol_min": 1, "protocol_max": protocol, "roots": roots, "request": request,
    });
    writeln!(stream, "{envelope}").unwrap();
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer).unwrap();
    answer
}

#[test]
fn an_older_ccm_is_sent_no_line_naming_opencode() {
    let rig = Rig::start();
    let (opencode, _host) = rig.spawn(Provider::OpenCode, Some(NATIVE));
    let (claude, _other) = rig.spawn(Provider::Claude, None);
    let ls = |protocol, live: bool| {
        let raw = line(
            &rig,
            protocol,
            serde_json::json!({"op": "ls", "live": live}),
        );
        assert_eq!(
            names_opencode(&raw),
            protocol >= 4,
            "line {protocol}: {raw}"
        );
        let Response::Listing(list) = serde_json::from_str(&raw).unwrap() else {
            panic!("{raw}")
        };
        (
            list.sessions
                .into_iter()
                .map(|row| row.session)
                .collect::<Vec<_>>(),
            list.omitted,
        )
    };
    assert_eq!(
        ls(3, false),
        (vec![claude.clone()], 1),
        "what it can't read is counted"
    );
    assert_eq!(ls(3, true), (vec![claude.clone()], 1));
    let (both, omitted) = ls(4, false);
    assert_eq!((both.len(), omitted), (2, 0));

    let wait = serde_json::json!({"op": "wait", "sessions": [opencode], "timeout_ms": 0});
    let refused = line(&rig, 3, wait.clone());
    assert!(!refused.contains(r#""opencode""#), "{refused}");
    let Response::Error { message, .. } = serde_json::from_str(&refused).unwrap() else {
        panic!("{refused}")
    };
    assert!(
        message.ends_with("which this ccm is too old to report on: update ccm"),
        "{message}"
    );
    assert!(
        names_opencode(&line(&rig, 4, wait)),
        "today's hears which CLI it is"
    );
    let sent = line(
        &rig,
        3,
        serde_json::json!({"op": "send", "session": opencode, "prompt": "more"}),
    );
    assert!(!sent.contains(r#""opencode""#), "{sent}");
    assert!(matches!(
        serde_json::from_str(&sent).unwrap(),
        Response::Sent {
            action: SendAction::Queued,
            ..
        }
    ));
    for op in ["stop", "answer", "close"] {
        let request = serde_json::json!({
            "op": op, "session": opencode, "sessions": [claude], "request": "r", "answer": {"type": "allow"},
        });
        let raw = line(&rig, 3, request);
        assert!(!raw.contains(r#""opencode""#), "{op}: {raw}");
    }
    let spawn = serde_json::json!({"op": "spawn", "provider": "opencode", "cwd": rig.work(), "prompt": "go"});
    assert!(
        line(&rig, 3, spawn).contains("incompatible CCM protocol"),
        "it never sends one"
    );
}

fn spawn_on(provider: Provider, cwd: String) -> Request {
    Request::Spawn {
        automation: None,
        provider,
        cwd,
        prompt: "go".into(),
        model: None,
        effort: None,
        parent: None,
    }
}

#[test]
fn a_request_an_older_daemon_cannot_read_names_the_daemon_and_is_never_sent() {
    let fork = Request::Fork {
        session: "s".into(),
        at: None,
        before: None,
        name: None,
        parent: None,
    };
    never_sent(spawn_on(Provider::OpenCode, "/w".into()), "OpenCode", 3);
    never_sent(fork, "`ccm session fork`", 4);
    let archive = Request::Archive {
        sessions: vec!["s".into()],
        archived: true,
    };
    never_sent(archive, "`ccm session archive`", 5);
}

/// `request` to a daemon that speaks `line`, one short of what it needs.
fn never_sent(request: Request, what: &str, line: u32) {
    let op = serde_json::to_value(&request).unwrap()["op"].to_string();
    let dir = tempfile::tempdir().unwrap();
    let cfg = OrchConfig::in_dir(dir.path());
    cfg.prepare_runtime().unwrap();
    let listener = UnixListener::bind(cfg.socket()).unwrap();
    let daemon = std::thread::spawn(move || {
        let mut asked = Vec::new();
        while !asked
            .last()
            .is_some_and(|line: &String| !line.contains("hello"))
        {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = String::new();
            BufReader::new(&stream).read_line(&mut request).unwrap();
            asked.push(request);
            let hello = serde_json::json!({"type":"hello","build":"older","checks_roots":true,"protocol":2,"line":line,"duplex":true,"retiring":false});
            writeln!(stream, "{hello}").ok();
        }
        asked
    });
    let start: client::Starter<'_> = &|| panic!("must not start a daemon");
    let refused = client::request(&cfg, &request, Some(start)).err().unwrap();
    assert!(
        refused.contains(&format!(
            "(build older) is older than this ccm and does not know {what}."
        )) && refused.ends_with("ccm daemon reload"),
        "{refused}"
    );
    writeln!(UnixStream::connect(cfg.socket()).unwrap(), "last").unwrap();
    let asked = daemon.join().unwrap();
    assert!(
        asked.iter().all(|line| !line.contains(&op)),
        "an older daemon was sent {asked:#?}"
    );
}

#[test]
fn a_spawn_todays_daemon_can_read_is_sent() {
    let rig = Rig::start();
    let start: client::Starter<'_> = &|| panic!("must not start a daemon");
    let request = spawn_on(Provider::OpenCode, rig.work());
    let mut pending = client::request(&rig.cfg, &request, Some(start))
        .unwrap()
        .deadline(NEVER);
    script::next(&rig.started).handshake(Some(NATIVE));
    let spawned = pending.next().unwrap().unwrap();
    assert!(
        matches!(spawned, Response::Spawned { provider: Provider::OpenCode, session, .. } if session == NATIVE)
    );
}

/// What `cfg`'s client hears first, a spawn's CLI answered.
fn ask(
    cfg: &OrchConfig,
    request: Request,
    started: &std::sync::mpsc::Receiver<Scripted>,
) -> Result<Response, String> {
    let spawns = matches!(request, Request::Spawn { .. });
    let mut pending = client::request(cfg, &request, None)?.deadline(NEVER);
    if spawns && let Ok(host) = started.recv_timeout(std::time::Duration::from_millis(500)) {
        host.handshake((host.provider == Provider::OpenCode).then_some(NATIVE));
        host.say(ChatEvent::Prompt {
            prompt: last_prompt(&host),
            stage: PromptStage::Completed,
        });
    }
    pending.next().unwrap()
}

/// Another terminal may name another database (`XDG_DATA_HOME`), which only OpenCode's sessions are concerned with.
#[test]
fn another_opencode_database_refuses_only_what_is_asked_of_opencode() {
    let rig = Rig::start();
    let elsewhere = Home {
        db: rig.dir.path().join("elsewhere.db"),
        ..rig.cfg.opencode.clone().unwrap()
    };
    let other = OrchConfig {
        opencode: Some(elsewhere),
        ..rig.cfg.clone()
    };
    let asked = |cfg: &OrchConfig, request| ask(cfg, request, &rig.started);
    let refused = |answer: Result<Response, String>| matches!(answer, Ok(Response::Error { message, code: code::ERROR }) if message.contains("different session roots"));
    assert!(matches!(
        asked(&other, Request::Ls(Default::default())),
        Ok(Response::Listing(_))
    ));
    assert!(matches!(
        asked(&other, spawn_on(Provider::Claude, rig.work())),
        Ok(Response::Spawned { .. })
    ));
    assert!(refused(asked(
        &other,
        spawn_on(Provider::OpenCode, rig.work())
    )));
    assert!(refused(asked(&other, send("ses_d43e4c2d", "go", false))));
    assert!(refused(asked(&other, wait(&["SES_D43E4C2D"]))));
    let unsaid = OrchConfig {
        opencode: None,
        ..rig.cfg.clone()
    };
    for same in [&rig.cfg, &unsaid] {
        let answer = asked(same, spawn_on(Provider::OpenCode, rig.work()));
        assert!(matches!(answer, Ok(Response::Spawned { .. })), "{answer:?}");
        rig.one(Request::Close {
            sessions: Vec::new(),
            all: true,
        });
    }
}

/// A daemon the desktop starts lacks what the user's profile exports. One that asked its login shell only for the CLIs
/// would read one database and check callers against another.
#[test]
fn a_desktops_daemon_takes_opencodes_folders_from_the_login_shell_for_every_reader() {
    const CHILD: &str = "CCM_TEST_LOGIN_OPENCODE";
    if std::env::var_os(CHILD).is_none() {
        let dir = tempfile::tempdir().unwrap();
        let shell = dir.path().join("shell");
        let exports =
            "export XDG_DATA_HOME=/login/data OPENCODE_DB=login.db XDG_STATE_HOME=/login/state";
        std::fs::write(
            &shell,
            format!("#!/bin/sh\n{exports}\nexec /bin/sh -c \"$2\"\n"),
        )
        .unwrap();
        std::fs::set_permissions(&shell, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                std::thread::current().name().unwrap(),
                "--nocapture",
            ])
            .env_clear()
            .env(CHILD, dir.path())
            .env("SHELL", &shell)
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", dir.path().join("home"))
            .env("XDG_STATE_HOME", "/own/state")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        return;
    }
    let dir = std::env::var_os(CHILD).unwrap();
    let dir = Path::new(&dir);
    std::fs::create_dir_all(dir.join("work")).unwrap();
    let from_env = OrchConfig {
        desktop: true,
        ..OrchConfig::in_dir(dir)
    };
    let (factory, started) = Factory::new();
    let handle = daemon::start(
        from_env.clone(),
        Arc::new(VirtualClock::new()),
        Some(factory),
    )
    .unwrap();
    let login = Home {
        db: "/login/data/opencode/login.db".into(),
        data: "/login/data/opencode".into(),
        // This process's own word stands over the shell's.
        state: "/own/state/opencode".into(),
        config: from_env.home.as_ref().unwrap().join(".config/opencode"),
    };
    let work = dir
        .join("work")
        .canonicalize()
        .unwrap()
        .display()
        .to_string();
    // The root check.
    let spawn = || spawn_on(Provider::OpenCode, work.clone());
    let refused = ask(&from_env, spawn(), &started).unwrap();
    assert!(
        matches!(&refused, Response::Error { message, .. } if message.contains("different session roots")),
        "{refused:?}"
    );
    let same = OrchConfig {
        opencode: Some(login),
        ..from_env
    };
    assert!(matches!(
        ask(&same, spawn(), &started).unwrap(),
        Response::Spawned { .. }
    ));
    // The disk reader.
    let missing = ask(&same, send("ses_nowhere", "go", false), &started).unwrap();
    assert!(
        matches!(&missing, Response::Error { message, .. } if message.contains("/login/data/opencode/login.db")),
        "{missing:?}"
    );
    handle.shutdown().unwrap();
}
