//! `Command::RegenerateTitle` through `RealBackend`, Claude played by `ccm-replay` from Claude Code 2.1.340's recorded
//! hostless title run (`claude-wire/regenerate-title`): each provider's session asks with its own turns, a fork's
//! after its boundary, from a hostless run that starts no host and changes no file; too little conversation answers
//! without a run, and an unlisted session says so; an automatic ask reads and asks nothing while Claude's titling is
//! switched off in the CLI's login environment, where a manual one still asks.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use ccm_core::real::LoginEnv;
use ccm_domain::backend::TitleFailure;
use ccm_domain::{Command, Event, Provider, SessionId, SessionRow};
use claude_code_manager_core::store::agy::testkit::Fixture;
use serde_json::Value;

use super::{Rig, claude};
use crate::cli::{asked, logged, path};
use crate::sid;
use crate::store::codex::{FORK, codex_home};
use crate::store::{RICH, RICH_ID, line, user, write_session};

/// What the recorded run answers, whatever it is asked.
const RECORDED: &str = "Rune client open snapshot wait";
const SHORT_ID: &str = "aaaaaaaa-1111-4111-8111-0000000000a1";
const LONG_ID: &str = "aaaaaaaa-1111-4111-8111-0000000000a2";

/// A long Claude session with nothing to name it by: a two-letter prompt, then `calls` replies that only call tools.
fn tool_calls_only(id: &str, calls: usize) -> String {
    let input = "x".repeat(1500);
    let mut out = line(user("go"), id, 1, None, 1);
    let mut parent = crate::store::u(1);
    for n in 0..calls {
        let uuid = uuid::Uuid::new_v4().to_string();
        let call = serde_json::json!([{ "type": "tool_use", "id": format!("toolu_{n}"), "name": "Bash", "input": { "command": input } }]);
        let mut v = crate::store::reply(&format!("msg_{n}"), call);
        v["uuid"] = uuid.clone().into();
        v["parentUuid"] = parent.clone().into();
        v["timestamp"] = "2026-11-30T11:00:02Z".into();
        v["cwd"] = "/work/app".into();
        v["sessionId"] = id.into();
        out.push_str(&format!("{v}\n"));
        parent = uuid;
    }
    out
}

/// A rig whose Claude replays the recorded title run, logging what it reads to `bin/title.jsonl`.
fn rig(prepare: impl FnOnce(&super::Dirs, &mut ccm_core::real::RealConfig)) -> Rig {
    Rig::with(|dirs, config| {
        prepare(dirs, config);
        let log = path(&dirs.bin.join("title.jsonl"));
        config.claude_binary = Some(claude(dirs, "regenerate-title", &["--log".into(), log]));
    })
}

fn regenerate(rig: &mut Rig, session: &SessionId, ask: u64) -> Result<String, TitleFailure> {
    ask_title(rig, session, ask, false)
}

fn ask_title(rig: &mut Rig, session: &SessionId, ask: u64, automatic: bool) -> Result<String, TitleFailure> {
    rig.send(Command::RegenerateTitle { session: session.clone(), ask, automatic });
    match rig.until("the title", |e| matches!(e, Event::TitleRegenerated { ask: a, .. } if *a == ask)) {
        Event::TitleRegenerated { session: s, title, .. } if s == *session => title,
        other => panic!("{other:?}"),
    }
}

/// Every file under `dir` and its bytes.
fn files(dir: &std::path::Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let Ok(entries) = std::fs::read_dir(dir) else { return BTreeMap::new() };
    let mut out = BTreeMap::new();
    for p in entries.filter_map(Result::ok).map(|e| e.path()) {
        if p.is_dir() {
            out.extend(files(&p));
        } else if let Ok(bytes) = std::fs::read(&p) {
            out.insert(p, bytes);
        }
    }
    out
}

#[test]
fn each_provider_asks_with_its_own_turns_from_a_hostless_run_that_hosts_and_writes_nothing() {
    let agy = uuid::Uuid::new_v4();
    let mut rig = rig(|dirs, config| {
        write_session(&dirs.claude, "-work-app", RICH_ID, RICH);
        let mut session = Fixture::new(&config.agy_root, agy, "/work/app");
        session.user("Rename the sidebar tabs").planner("Renamed them.", &[]);
        session.write();
        let root = dirs.codex_root.parent().unwrap_or_else(|| panic!("a parent"));
        codex_home(root, &["fork"]);
    });
    let agy = sid(&agy.to_string());
    rig.send(Command::LoadSessions);
    let listed = |rows: &[SessionRow]| [RICH_ID, &agy.to_string(), FORK].iter().all(|id| rows.iter().any(|r| r.id.as_str() == *id));
    rig.sessions_until("the three sessions", listed);
    let dirs = rig.dirs();
    let before: Vec<_> = [&dirs.claude, &dirs.agy_home, &dirs.codex_root].iter().map(|d| files(d)).collect();
    let from = rig.mark();

    for (ask, session) in [(1, sid(RICH_ID)), (2, agy.clone()), (3, sid(FORK))] {
        assert_eq!(regenerate(&mut rig, &session, ask), Ok(RECORDED.to_owned()), "{session}");
    }

    let asks: Vec<Value> = logged(&dirs.bin.join("title.jsonl")).into_iter().filter(|l| asked(l, "generate_session_title")).collect();
    let described: Vec<&str> = asks.iter().map(|l| l["request"]["description"].as_str().unwrap_or_default()).collect();
    assert!(asks.iter().all(|l| l["request"]["persist"] == Value::Bool(false)), "{asks:#?}");
    assert_eq!(described.len(), 3, "{described:#?}");
    assert!(described[0].starts_with("Opening request: ") && described[0].chars().count() <= 2000, "{}", described[0]);
    assert_eq!(described[1], "Opening request: Rename the sidebar tabs\n\nLatest reply: Renamed them.", "Agy's own prompt and reply");
    assert_eq!(
        described[2], "Opening request: Reply with exactly: fork done\n\nLatest reply: fork done",
        "the Codex fork's own turns only"
    );

    let hosted = rig.seen[from..].iter().any(|e| match e {
        Event::Chat(_) => true,
        Event::Activity(running) => !running.is_empty(),
        _ => false,
    });
    assert!(!hosted, "no host started: {:#?}", &rig.seen[from..]);
    let after: Vec<_> = [&dirs.claude, &dirs.agy_home, &dirs.codex_root].iter().map(|d| files(d)).collect();
    assert!(before == after, "no session file, Agy database or Codex index changed");
}

#[test]
fn too_little_conversation_answers_without_a_run_and_an_unlisted_session_says_so() {
    let mut rig = rig(|dirs, _| {
        write_session(&dirs.claude, "-work-app", SHORT_ID, &line(user("fix it"), SHORT_ID, 1, None, 1));
    });
    rig.send(Command::LoadSessions);
    rig.sessions_until("the short session", |rows| rows.iter().any(|r| r.id.as_str() == SHORT_ID && r.provider == Provider::Claude));
    assert_eq!(regenerate(&mut rig, &sid(SHORT_ID), 1), Err(TitleFailure::TooShort));
    assert!(!rig.dirs().bin.join("title.jsonl").exists(), "Claude was never started");
    let unknown = sid("bbbbbbbb-1111-4111-8111-000000000000");
    let got = regenerate(&mut rig, &unknown, 2);
    assert!(matches!(&got, Err(TitleFailure::Failed(why)) if why.contains("is listed")), "{got:?}");
}

#[test]
fn a_long_sessions_slice_is_read_off_the_worker_and_its_failures_still_answer() {
    let mut rig = rig(|dirs, _| {
        write_session(&dirs.claude, "-work-app", LONG_ID, &tool_calls_only(LONG_ID, 2000));
    });
    rig.send(Command::LoadSessions);
    let rows = rig.sessions_until("the long session", |rows| rows.iter().any(|r| r.id.as_str() == LONG_ID));
    let file = PathBuf::from(&rows.iter().find(|r| r.id.as_str() == LONG_ID).map(|r| r.file_path.clone()).unwrap_or_default());
    // A worker reading the slice itself could never answer the next command first. A busy machine can hold it up past
    // the read, so once in a few asks is proof.
    let overtaken = (1..=10).any(|ask| {
        let from = rig.mark();
        rig.send(Command::RegenerateTitle { session: sid(LONG_ID), ask, automatic: false });
        rig.send(Command::Meta(ccm_domain::backend::MetaCommand::Load));
        for what in ["the title's answer", "the next command's answer"] {
            rig.rewind(from);
            rig.until(what, |e| match e {
                Event::TitleRegenerated { ask: a, .. } => *a == ask && what == "the title's answer",
                Event::Meta { .. } => what == "the next command's answer",
                _ => false,
            });
        }
        let answers = rig.seen[from..].iter().find_map(|e| match e {
            Event::Meta { .. } => Some(true),
            Event::TitleRegenerated { title, .. } => {
                assert_eq!(*title, Err(TitleFailure::TooShort));
                Some(false)
            }
            _ => None,
        });
        answers == Some(true)
    });
    assert!(overtaken, "the worker never took the next command while the slice was read");
    assert!(!rig.dirs().bin.join("title.jsonl").exists(), "Claude was never started");

    std::fs::remove_file(&file).unwrap_or_else(|e| panic!("{e}"));
    let got = regenerate(&mut rig, &sid(LONG_ID), 11);
    assert!(matches!(&got, Err(TitleFailure::Failed(why)) if !why.is_empty()), "a read that fails says why: {got:?}");
}

#[test]
fn an_automatic_ask_reads_nothing_while_claudes_titling_is_switched_off_and_a_manual_one_still_asks() {
    for (key, value, off) in [
        ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1", true),
        ("CLAUDE_CODE_DISABLE_TERMINAL_TITLE", "true", true),
        ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "0", false),
    ] {
        let mut rig = rig(|dirs, config| {
            write_session(&dirs.claude, "-work-app", RICH_ID, RICH);
            config.login_env = Arc::new(LoginEnv::fixed(vec![(key.to_owned(), value.to_owned())]));
        });
        rig.send(Command::LoadSessions);
        rig.sessions_until("the session", |rows| rows.iter().any(|r| r.id.as_str() == RICH_ID));
        let log = rig.dirs().bin.join("title.jsonl");
        let automatic = ask_title(&mut rig, &sid(RICH_ID), 1, true);
        if off {
            assert_eq!(automatic, Err(TitleFailure::OptedOut), "{key}={value}");
            assert!(!log.exists(), "{key}={value}: Claude was never started");
        } else {
            assert_eq!(automatic, Ok(RECORDED.to_owned()), "{key}={value} leaves titling on");
        }
        assert_eq!(regenerate(&mut rig, &sid(RICH_ID), 2), Ok(RECORDED.to_owned()), "{key}={value}: a manual ask still asks");
    }
}
