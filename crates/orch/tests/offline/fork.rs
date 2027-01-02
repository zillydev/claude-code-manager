//! `ccm session fork` through the socket and the shared fork in ccm-core, on session files as the CLIs write them.

use std::path::Path;
use std::sync::mpsc;

use ccm_core::driver::{NativeCall, NativeDone};
use ccm_core::persist::{ConfigDir, MetaStore, ParentsStore};
use ccm_domain::backend::meta::MetaCommand;
use ccm_domain::session::{Provider, SessionId};
use claude_code_manager_core::store::codex::testkit::codex_line;
use claude_code_manager_orch::config::OrchConfig;
use claude_code_manager_orch::journal::Journal;
use claude_code_manager_orch::protocol::{Request, Response, Row, State};
use serde_json::{Value, json};

use crate::script::next;
use crate::{NEVER, Rig, attach, send};

pub const SOURCE: &str = "aaccccdd-0000-4000-8000-000000000001";
const CODEX: &str = "01a2c802-b472-7223-a324-f2a611973418";
const CODEX_FORK: &str = "01a2c802-b472-7223-a324-f2a611973419";
const MIN: u64 = 60_000;

fn uuid(n: u32) -> String {
    format!("{n:08x}-0000-4000-8000-000000000000")
}

/// Claude's session `id`: a finished turn on sonnet, one on opus, and a prompt whose call still runs.
pub fn claude(cfg: &OrchConfig, cwd: &str, id: &str) -> std::path::PathBuf {
    let mut n = 0;
    let mut line = |kind: &str, message: Value, effort: Option<&str>| {
        n += 1;
        let parent = (n > 1).then(|| uuid(n - 1));
        json!({
            "type": kind, "uuid": uuid(n), "parentUuid": parent, "sessionId": id, "cwd": cwd, "isSidechain": false,
            "timestamp": format!("2026-12-30T10:00:{n:02}Z"), "message": message, "effort": effort,
        })
        .to_string()
    };
    let user = |text: &str| json!({ "role": "user", "content": text });
    let reply = |model: &str, stop: &str, block: Value| json!({ "id": format!("m-{model}-{stop}"), "role": "assistant", "model": model, "stop_reason": stop, "content": [block] });
    let text = |text: &str| json!({ "type": "text", "text": text });
    let call = json!({ "type": "tool_use", "id": "toolu_1", "name": "Bash", "input": { "command": "sleep 9" } });
    let lines = [
        line("user", user("one"), None),
        line(
            "assistant",
            reply("claude-sonnet-5-6", "end_turn", text("first")),
            Some("high"),
        ),
        line("user", user("two"), None),
        line(
            "assistant",
            reply("claude-opus-5-6", "end_turn", text("second")),
            Some("low"),
        ),
        line("user", user("three"), None),
        line(
            "assistant",
            reply("claude-opus-5-6", "tool_use", call),
            Some("low"),
        ),
    ];
    let dir = cfg.claude_root.join("projects/-work");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{id}.jsonl"));
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
    path
}

/// A Codex thread of one finished turn, `t1`, on luna.
fn codex(cfg: &OrchConfig, cwd: &str) {
    let item = |id: &str, kind: &str, part: &str| json!({ "type": "item_completed", "turn_id": "t1", "item": { "type": kind, "id": id, "content": [{ "type": part, "text": "words" }] } });
    let lines = [
        (
            "session_meta",
            json!({ "id": CODEX, "cwd": cwd, "cli_version": "0.180.0" }),
        ),
        (
            "event_msg",
            json!({ "type": "task_started", "turn_id": "t1" }),
        ),
        (
            "turn_context",
            json!({ "turn_id": "t1", "model": "gpt-6-luna", "effort": "medium" }),
        ),
        ("event_msg", item("11111111", "UserMessage", "text")),
        ("event_msg", item("m1", "AgentMessage", "Text")),
        (
            "event_msg",
            json!({ "type": "task_complete", "turn_id": "t1" }),
        ),
    ];
    rollout(&cfg.codex_root, CODEX, &lines);
}

fn rollout(home: &Path, id: &str, lines: &[(&str, Value)]) {
    let lines = lines.iter().enumerate();
    let lines: Vec<_> = lines
        .map(|(n, (kind, payload))| {
            codex_line(
                &json!("2026-12-30T00:00:00Z"),
                n as u64,
                kind,
                payload.clone(),
            )
        })
        .collect();
    let dir = home.join("sessions/2026/12/30");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("rollout-2026-12-30T00-00-00-{id}.jsonl")),
        lines.join("\n") + "\n",
    )
    .unwrap();
}

fn fork(session: &str) -> Request {
    Request::Fork {
        session: session.into(),
        at: None,
        before: None,
        name: None,
        parent: None,
    }
}

fn cut(session: &str, a: Option<&str>, b: Option<&str>) -> Request {
    Request::Fork {
        session: session.into(),
        at: a.map(Into::into),
        before: b.map(Into::into),
        name: None,
        parent: None,
    }
}

fn refused(rig: &Rig, request: Request) -> String {
    match rig.one(request) {
        Response::Error { message, code: 1 } => message,
        other => panic!("not refused: {other:?}"),
    }
}

/// The fork's id, the turn it ends on, and its repairs.
fn made(response: Response) -> (String, usize, Vec<String>) {
    match response {
        Response::Forked {
            session,
            turn,
            repairs,
            ..
        } => (session, turn, repairs),
        other => panic!("no fork: {other:?}"),
    }
}

pub fn row(rig: &Rig, session: &str) -> Option<Row> {
    let Response::Listing(list) = rig.one(Request::Ls(Default::default())) else {
        panic!()
    };
    list.sessions.into_iter().find(|r| r.session == session)
}

fn parents(cfg: &OrchConfig) -> ParentsStore {
    ParentsStore::new(ConfigDir::new(&cfg.config_dir).spawn_parents_json())
}

/// The model and effort the next host starts on.
fn starts_on(rig: &Rig) -> (Option<String>, Option<String>) {
    let host = next(&rig.started);
    (host.spec.model.clone(), host.spec.effort.clone())
}

fn some(model: &str, effort: &str) -> (Option<String>, Option<String>) {
    (Some(model.into()), Some(effort.into()))
}

#[test]
fn a_cold_fork_is_listed_named_tagged_and_owned_before_it_ever_runs() {
    let rig = Rig::start();
    let source = claude(&rig.cfg, &rig.work(), SOURCE);
    let before = std::fs::read(&source).unwrap();
    let meta = MetaStore::new(ConfigDir::new(&rig.cfg.config_dir).meta_json());
    let tags = MetaCommand::SetTags {
        session: SessionId::new(SOURCE).unwrap(),
        tags: vec!["infra".into()],
    };
    meta.apply(tags).unwrap();

    let response = rig.one(Request::Fork {
        session: SOURCE[..12].into(),
        at: None,
        before: None,
        name: Some("retry".into()),
        parent: Some("owner".into()),
    });
    let Response::Forked {
        session,
        from,
        provider,
        turn,
        turn_id,
        repairs,
    } = response
    else {
        panic!("{response:?}")
    };
    assert_eq!(
        (from.as_str(), provider, turn, turn_id.as_str()),
        (SOURCE, Provider::Claude, 4, "00000004")
    );
    assert_eq!(repairs, [] as [&str; 0]);
    assert_eq!(
        std::fs::read(&source).unwrap(),
        before,
        "the source is only read"
    );

    let row = row(&rig, &session).unwrap();
    assert_eq!(
        (row.state, row.parent.as_deref(), row.cwd),
        (State::Cold, Some("owner"), rig.work())
    );
    assert_eq!((row.model, row.effort), some("claude-opus-5-6", "low"));
    assert_eq!(parents(&rig.cfg).load().unwrap()[&session], "owner");
    let entry = meta.load().unwrap().doc.sessions[session.as_str()].clone();
    assert_eq!(
        (entry.alias.as_deref(), entry.tags),
        (Some("retry"), vec!["infra".to_owned()])
    );
    assert!(rig.started.try_recv().is_err(), "no CLI ran");
    assert!(
        self::row(&rig, SOURCE).is_none(),
        "forking a session does not list it"
    );

    rig.one(send(&session, "go on", false));
    let host = next(&rig.started);
    assert!(host.spec.resume && host.spec.session.as_str() == session);
    assert_eq!(
        (host.spec.model.clone(), host.spec.effort.clone()),
        some("claude-opus-5-6", "low")
    );
}

#[test]
fn a_cut_seeds_the_model_of_the_last_reply_it_keeps() {
    let rig = Rig::start();
    claude(&rig.cfg, &rig.work(), SOURCE);
    let cases = [
        (Some("2"), None, 2, some("claude-sonnet-5-6", "high")),
        (Some("3"), None, 3, some("claude-sonnet-5-6", "high")),
        (None, Some("3"), 2, some("claude-sonnet-5-6", "high")),
        (Some("1"), None, 1, (None, None)),
    ];
    for (at, before, kept, ran) in cases {
        let (session, turn, _) = made(rig.one(cut(SOURCE, at, before)));
        rig.one(send(&session, "go on", false));
        assert_eq!((turn, starts_on(&rig)), (kept, ran), "{at:?} {before:?}");
    }
    let (session, turn, repairs) = made(rig.one(cut(SOURCE, Some("6"), None)));
    assert_eq!(
        (turn, repairs),
        (6, vec!["closed_trailing_tool_use: toolu_1".to_owned()])
    );
    rig.one(Request::Send {
        session,
        prompt: "go".into(),
        now: false,
        model: Some("haiku".into()),
        effort: None,
    });
    assert_eq!(
        starts_on(&rig),
        (Some("haiku".into()), None),
        "its own model, and not the other one's effort"
    );
}

#[test]
fn a_fork_outlives_its_daemon_with_its_owner_and_model() {
    let rig = Rig::start();
    claude(&rig.cfg, &rig.work(), SOURCE);
    let asked = Request::Fork {
        session: SOURCE.into(),
        at: Some("2".into()),
        before: None,
        name: None,
        parent: Some("owner".into()),
    };
    let (session, ..) = made(rig.one(asked));
    let offline = Journal::new(&rig.cfg.state_dir).offline(0, Default::default());
    let listed = offline
        .sessions
        .iter()
        .find(|r| r.session == session)
        .unwrap();
    assert_eq!(
        (listed.parent.as_deref(), listed.model.as_deref()),
        (Some("owner"), Some("claude-sonnet-5-6"))
    );
    // The journal alone brings the edge back.
    std::fs::remove_file(ConfigDir::new(&rig.cfg.config_dir).spawn_parents_json()).unwrap();
    let rig = rig.restart();
    assert_eq!(parents(&rig.cfg).load().unwrap()[&session], "owner");
    rig.one(send(&session, "go on", false));
    assert_eq!(starts_on(&rig), some("claude-sonnet-5-6", "high"));
}

#[test]
fn forking_a_live_session_neither_waits_for_its_lock_nor_touches_its_host() {
    let rig = Rig::start();
    let (source, host) = rig.spawn(Provider::Claude, None);
    let locks = claude_code_manager_orch::lock::sessions(&rig.cfg);
    let _elsewhere = locks.acquire(SOURCE).unwrap();
    for id in [source.as_str(), SOURCE] {
        claude(&rig.cfg, &rig.work(), id);
        let (_, turn, _) = made(rig.one(fork(id)));
        assert_eq!(turn, 4, "its running turn is left out");
    }
    assert!(
        !host.closed() && host.inputs().len() == 1,
        "{:?}",
        host.inputs()
    );
    assert_eq!(row(&rig, &source).unwrap().state, State::Running);
}

#[test]
fn codex_is_asked_for_the_turn_and_told_what_to_go_on_with() {
    let rig = Rig::start();
    codex(&rig.cfg, &rig.work());
    let (tx, asked) = mpsc::channel();
    let (home, cwd) = (rig.cfg.codex_root.clone(), rig.work());
    *rig.factory.native.lock().unwrap() = Some(Box::new(move |call, _| {
        tx.send(call).unwrap();
        let meta = json!({ "id": CODEX_FORK, "cwd": cwd, "cli_version": "0.180.0", "forked_from_id": CODEX });
        rollout(&home, CODEX_FORK, &[("session_meta", meta)]);
        Ok(NativeDone::Forked(SessionId::new(CODEX_FORK).unwrap()))
    }));
    let (session, turn, _) = made(rig.one(fork(CODEX)));
    assert_eq!((session.as_str(), turn), (CODEX_FORK, 2));
    let call = NativeCall::Fork {
        session: SessionId::new(CODEX).unwrap(),
        point: "t1".into(),
        model: Some("gpt-6-luna".into()),
        effort: Some("medium".into()),
    };
    assert_eq!(asked.recv_timeout(NEVER).unwrap(), call);
    let why = refused(&rig, cut(CODEX, Some("1"), None));
    assert!(
        why.contains(
            "is a prompt, and Codex CLI forks only where a turn ended: use --before 11111111"
        ),
        "{why}"
    );
    assert!(
        asked.try_recv().is_err(),
        "a refused cut asks nothing of the CLI"
    );
    rig.one(send(&session, "go on", false));
    assert_eq!(starts_on(&rig), some("gpt-6-luna", "medium"));
}

#[test]
fn a_fork_in_flight_holds_the_daemon_and_its_reload_and_blocks_no_one_else() {
    let mut rig = Rig::start();
    codex(&rig.cfg, &rig.work());
    let (begun, began) = mpsc::channel();
    let (release, gate) = mpsc::channel::<()>();
    let gate = std::sync::Mutex::new(gate);
    *rig.factory.native.lock().unwrap() = Some(Box::new(move |_, _| {
        begun.send(()).unwrap();
        gate.lock().unwrap().recv_timeout(NEVER).unwrap();
        Ok(NativeDone::Forked(SessionId::new(CODEX_FORK).unwrap()))
    }));
    let mut pending = rig.open(fork(CODEX));
    began.recv_timeout(NEVER).unwrap();
    assert!(
        row(&rig, CODEX_FORK).is_none(),
        "the loop answers others meanwhile"
    );
    assert!(refused(&rig, Request::Reload).contains("fork is in progress"));
    rig.advance(10 * MIN);
    rig.sync();
    assert!(
        !rig.daemon.as_ref().unwrap().finished(),
        "long past its idle exit"
    );
    release.send(()).unwrap();
    assert_eq!(made(pending.next().unwrap().unwrap()).0, CODEX_FORK);
    assert!(row(&rig, CODEX_FORK).is_some());
    rig.advance(2 * MIN);
    rig.exited();
}

#[test]
fn a_fork_whose_client_left_is_recorded_all_the_same() {
    let rig = Rig::start();
    codex(&rig.cfg, &rig.work());
    let (begun, began) = mpsc::channel();
    let (release, gate) = mpsc::channel::<()>();
    let gate = std::sync::Mutex::new(gate);
    *rig.factory.native.lock().unwrap() = Some(Box::new(move |_, _| {
        begun.send(()).unwrap();
        gate.lock().unwrap().recv_timeout(NEVER).unwrap();
        Ok(NativeDone::Forked(SessionId::new(CODEX_FORK).unwrap()))
    }));
    let pending = rig.open(fork(CODEX));
    began.recv_timeout(NEVER).unwrap();
    drop(pending);
    rig.sync();
    release.send(()).unwrap();
    assert!(ccm_core::timing::poll_until(NEVER, || row(
        &rig, CODEX_FORK
    )
    .is_some()));
}

#[test]
fn a_fork_refused_says_why_and_leaves_nothing() {
    let rig = Rig::start();
    let source = claude(&rig.cfg, &rig.work(), SOURCE);
    let agents = source.with_extension("").join("subagents");
    std::fs::create_dir_all(&agents).unwrap();
    let agent = std::fs::read_to_string(&source)
        .unwrap()
        .replace("\"isSidechain\":false", "\"isSidechain\":true");
    std::fs::write(agents.join("agent-abc1234.jsonl"), agent).unwrap();
    let files = |dir: &Path| std::fs::read_dir(dir).unwrap().count();
    let held = files(source.parent().unwrap());
    let cases = [
        (fork("ffffffff"), "not found"),
        (
            fork(&format!("{SOURCE}/abc1234")),
            "names a subagent or workflow",
        ),
        (cut(SOURCE, Some("6.1"), None), "is a tool call"),
        (cut(SOURCE, None, Some("1")), "use `ccm session spawn`"),
        (cut(SOURCE, Some("99"), None), "no turn #99"),
        (cut(SOURCE, Some("1"), Some("2")), "give one"),
    ];
    for (request, why) in cases {
        let said = refused(&rig, request);
        assert!(said.contains(why), "{said}");
    }
    assert_eq!(files(source.parent().unwrap()), held);
    let Response::Listing(list) = rig.one(Request::Ls(Default::default())) else {
        panic!()
    };
    assert_eq!(list.sessions, []);
}

#[test]
fn a_session_in_an_archived_workspace_is_not_forked() {
    let (rig, id) = attach::workspace::workspace();
    claude(&rig.cfg, &rig.work(), SOURCE);
    let lease = claude_code_manager_orch::client::reserve_workspace(&rig.cfg, id, None).unwrap();
    assert!(refused(&rig, fork(SOURCE)).contains("reserved"));
    drop(lease);
    made(rig.one(fork(SOURCE)));
}
