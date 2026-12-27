//! A Codex session started in this client is titled without the user: its first typed prompt asks a hostless Claude
//! (`ccm-replay` playing Claude Code 2.1.340's recorded title run) while the turn runs, the name goes to Codex as
//! `thread/name/set`, and the row reads it from `session_index.jsonl` once `thread/name/updated` says Codex keeps it. A
//! session deleted before Claude answers is never named. Codex is `ccm-replay --strict` playing what 0.175.0 answered
//! (`codex-wire/title-0.175.0`: process `a` named, `b` deleted unnamed, `c` the delete's archive).

use std::path::{Path, PathBuf};
use std::time::Duration;

use ccm_domain::backend::chat::{ChatEvent, RunState};
use ccm_domain::{Command, Event, Provider, SessionId, SessionRow};
use claude_code_manager_core::registry::{RegistryStore, testkit};
use serde_json::{Value, json};

use super::{Dirs, Rig, claude};
use crate::cli::{
    asked, at_hold, codex_heard, codex_kept, codex_replay, codex_thread, codex_trace, edited, fifo, hold, logged_until, path,
};

/// What the recorded title run answers, whatever it is asked.
const RECORDED: &str = "Rune client open snapshot wait";
const PROMPT: &str = "Without using any tool, reply with just: ok";
const TRACE: &str = "title-0.175.0";

/// `TRACE`'s file of `kind` (`jsonl`, `rollout.jsonl`, ...) with its work folder made `dirs.work`, under `bin/`.
fn ours(dirs: &Dirs, kind: &str) -> String {
    let work = path(&dirs.work);
    edited(&codex_trace(&format!("{TRACE}{kind}")), &[("/sandbox/work", &work)], &dirs.bin.join(format!("title{kind}.jsonl")))
}

/// Codex's runs: process `a`, which Codex names (its rollout written as the thread starts, its name kept in
/// `session_index.jsonl` as Codex says so), or `b`, whose rollout `c` archives.
fn codex(dirs: &Dirs, named: bool) -> PathBuf {
    let trace = ours(dirs, "");
    let flags = |f: &[&str]| -> Vec<String> { f.iter().map(|s| (*s).to_owned()).collect() };
    let runs = if named {
        let (rollout, index) = (ours(dirs, ".rollout"), codex_trace(&format!("{TRACE}.index")));
        vec![flags(&[
            "--proc",
            "a",
            "--append",
            &rollout,
            "--after",
            "thread/started",
            "--index",
            &index,
            "--before",
            "thread/name/updated",
        ])]
    } else {
        let rollout = ours(dirs, ".rollout-b");
        vec![
            flags(&["--proc", "b", "--append", &rollout, "--after", "thread/started"]),
            flags(&["--proc", "c", "--archive", "--before", r#""result":{}"#]),
        ]
    };
    codex_replay(&dirs.bin.join("codex"), &trace, &runs)
}

fn names_set(codex: &Path) -> Vec<Value> {
    let heard = codex_heard(codex);
    heard.into_iter().filter(|l| l["method"] == "thread/name/set").map(|l| l["params"].clone()).collect()
}

/// A rig whose Codex plays process `a` (`named`) or `b`, and whose Claude replays the recorded title run with `flags`,
/// logging what it reads to `bin/title-ask.jsonl`; the path of Codex's script.
fn rig(named: bool, flags: impl FnOnce(&Dirs) -> Vec<String>) -> (Rig, PathBuf) {
    let codex = std::cell::RefCell::new(PathBuf::new());
    let rig = Rig::with(|dirs, config| {
        *codex.borrow_mut() = self::codex(dirs, named);
        let mut flags = flags(dirs);
        flags.extend(["--log".into(), path(&dirs.bin.join("title-ask.jsonl"))]);
        config.claude_binary = Some(claude(dirs, "regenerate-title", &flags));
    });
    (rig, codex.into_inner())
}

/// The Codex session `NewSession` made, once its first prompt opened the thread Codex minted in process `proc`.
fn started(rig: &mut Rig, proc: &str) -> SessionId {
    rig.window("main#1");
    let minted = rig.new_session(Provider::Codex);
    rig.prompt(&minted, PROMPT);
    let thread = SessionId::new(codex_thread(&codex_trace(TRACE), proc)).unwrap_or_else(|e| panic!("{e}"));
    rig.until("the thread's id", |e| matches!(e, Event::SessionRekeyed { to, .. } if *to == thread));
    thread
}

#[test]
fn a_new_codex_session_s_first_prompt_names_its_thread_and_the_row_reads_the_name() {
    let (mut rig, codex) = rig(true, |dirs| {
        let store = RegistryStore::new(&dirs.config);
        let root = dirs.work.parent().unwrap_or_else(|| panic!("the rig's folder"));
        testkit::space(&store, "dev", root).unwrap_or_else(|e| panic!("{e:#}"));
        let (_, w) = store.create("dev", "", &[]).unwrap_or_else(|e| panic!("{e:#}"));
        std::fs::remove_dir(&dirs.work).unwrap_or_else(|e| panic!("{e}"));
        std::os::unix::fs::symlink(&w.path, &dirs.work).unwrap_or_else(|e| panic!("{e}"));
        Vec::new()
    });
    let thread = started(&mut rig, "a");
    rig.chat_until(&thread, "Codex keeping the name", |e| *e == ChatEvent::Named { name: RECORDED.into() });
    assert_eq!(names_set(&codex), [json!({"threadId": thread.as_str(), "name": RECORDED})], "set once, on Codex's own thread");

    let log = rig.dirs().bin.join("title-ask.jsonl");
    let lines = logged_until(&log, "the title ask", |l| asked(l, "generate_session_title"));
    let ask = lines.iter().find(|l| asked(l, "generate_session_title")).map(|l| l["request"].clone());
    assert_eq!(ask, Some(json!({"subtype": "generate_session_title", "description": PROMPT, "persist": false})));

    // The rekey's own refresh can list the name ahead of Codex's word that it keeps it, first as a prompt.
    rig.rewind(0);
    let named = |r: &SessionRow| r.id == thread && r.title == RECORDED && r.has_generated_title;
    let rows = rig.sessions_until("the row by Codex's name", |rows| rows.iter().any(named));
    let row = rows.iter().find(|r| r.id == thread).unwrap_or_else(|| panic!("listed"));
    assert_eq!((row.provider, row.has_generated_title), (Provider::Codex, true));
    rig.rewind(0);
    rig.until("the workspace by Codex's name", |e| matches!(e, Event::Projects(doc) if doc.workspaces[0].name == RECORDED));
    let failed = rig.seen.iter().any(|e| {
        matches!(e, Event::Failed { .. })
            || matches!(e, Event::Chat(env) if matches!(env.event, ChatEvent::Failure { .. } | ChatEvent::Refused { .. }))
    });
    assert!(!failed, "nothing is said to the user");
    rig.backend.shutdown();
    codex_kept(&codex, 1);
}

#[test]
fn a_session_deleted_while_claude_is_asked_is_never_named() {
    let release = std::cell::RefCell::new(PathBuf::new());
    let (mut rig, codex) = rig(false, |dirs| {
        *release.borrow_mut() = fifo(&dirs.bin, "release");
        hold(RECORDED, &release.borrow())
    });
    let thread = started(&mut rig, "b");
    logged_until(&rig.dirs().bin.join("title-ask.jsonl"), "the title ask", |l| asked(l, "generate_session_title"));
    // A busy host refuses the delete: the turn ends first.
    rig.chat_until(&thread, "the turn's end", |e| matches!(e, ChatEvent::Run { run: RunState::Idle }));
    rig.send(Command::Delete { sessions: vec![thread.clone()] });
    match rig.until("the delete", |e| matches!(e, Event::Deleted { .. })) {
        Event::Deleted { sessions, refused, .. } => assert!(sessions == [thread.clone()] && refused.is_empty(), "{sessions:?} {refused:?}"),
        other => panic!("{other:?}"),
    }
    // Claude's replay waits at its hold until released; one that died fails here rather than hang the test.
    drop(at_hold(&release.into_inner()));
    // Claude answers now; the closed host drops it rather than write it.
    let named = ccm_core::timing::poll_until(Duration::from_millis(500), || !names_set(&codex).is_empty());
    assert!(!named, "the closed host wrote nothing: {:?}", names_set(&codex));
    assert!(!rig.seen.iter().any(|e| matches!(e, Event::Chat(env) if matches!(env.event, ChatEvent::Named { .. }))));
    // The host's Codex (process b) and the delete's archive (process c).
    codex_kept(&codex, 2);
}
