//! Hosts over the real `AgyDriverFactory` against `ccm-replay` playing agy 1.5.22's `acp-session` under a temp HOME,
//! the steps each turn leaves in `conversations/<id>.db` appended by the replay where the trace says agy wrote them.

use std::path::Path;
use std::sync::Arc;

use ccm_core::agy::AgyDriverFactory;
use ccm_core::hosts::Cli;
use ccm_core::process::wait_group_gone;
use ccm_domain::Event;
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, PromptId};
use ccm_domain::backend::request::RequestAnswer;
use ccm_domain::session::{Provider, SessionId};
use claude_code_manager_core::store::agy::agy_step_uuid;

use super::{Harness, path};
use crate::cli::{REPLAY, agy_trace, fifo, hold};
use crate::{MAIN, NEVER, ended, field};

/// The id agy 1.5.22 minted for the recorded session.
const AGY_ID: &str = "3ee1c1fb-3d5e-4153-97a1-812e39f37596";
/// The answers to the recorded session's first two prompts.
const FIRST_END: &str = "\"id\":6";
const SECOND_END: &str = "\"id\":7";

/// Hosts whose agy replays `trace` (a path) with the flags `flags` gives for the temp folder, logging its stdin.
fn harness(trace: String, flags: impl FnOnce(&Path) -> Vec<String> + 'static) -> Harness {
    Harness::with(Arc::new(AgyDriverFactory), move |launch, dir| {
        let log = path(&dir.join("stdin.jsonl"));
        let args = [trace, "--log".into(), log].into_iter().chain(flags(dir)).collect();
        launch.agy = Cli { program: REPLAY.into(), args, env: Vec::new(), env_remove: Vec::new() };
    })
}

/// A `steps` row: `idx`, `step_type`, `status`, `error_details`, `step_payload`.
type Row = (i64, i64, i64, Option<Vec<u8>>, Option<Vec<u8>>);

/// A database at `at` holding `rows` as agy writes them, for a replay's `--append`.
fn steps(at: &Path, rows: &[Row]) -> String {
    let db = rusqlite::Connection::open(at).unwrap_or_else(|e| panic!("{e}"));
    let schema = "CREATE TABLE steps (idx integer PRIMARY KEY, step_type integer, status integer, error_details blob, step_payload blob)";
    db.execute(schema, []).unwrap_or_else(|e| panic!("{e}"));
    for (idx, step_type, status, details, payload) in rows {
        let insert = "INSERT INTO steps (idx, step_type, status, error_details, step_payload) VALUES (?1, ?2, ?3, ?4, ?5)";
        db.execute(insert, rusqlite::params![idx, step_type, status, details, payload]).unwrap_or_else(|e| panic!("{e}"));
    }
    path(at)
}

/// A fresh Agy session, already followed to the id agy minted for it once its first prompt `text` went.
fn started(h: &mut Harness, text: &str) -> (SessionId, PromptId) {
    h.window(MAIN);
    let minted = h.minted(Provider::Agy);
    let prompt = h.send(&minted, MAIN, text);
    let Event::SessionRekeyed { to, .. } = h.until("the rekey", |e| matches!(e, Event::SessionRekeyed { from, .. } if *from == minted))
    else {
        panic!()
    };
    assert_eq!(to.as_str(), AGY_ID, "the id agy minted");
    (to, prompt)
}

fn streamed(h: &mut Harness, session: &SessionId) -> String {
    h.chats(session).into_iter().filter_map(|e| if let ChatEvent::Delta { text, .. } = e { Some(text) } else { None }).collect()
}

#[test]
fn an_agy_session_replies_settles_reports_a_hidden_error_asks_and_ends_with_its_group() {
    let mut h = harness(agy_trace("acp-session"), |dir| {
        // The first turn: its user step and an answering planner. The second: a planner errored upstream, then the error
        // message agy reports while it still says end_turn.
        let first = steps(&dir.join("first.db"), &[(0, 14, 3, None, None), (1, 15, 3, None, None)]);
        let timeout =
            [field(2, b"API error (attempt 1): stream idle timeout"), field(3, b"API error (attempt 1): stream idle timeout")].concat();
        let quota = field(24, &field(3, &field(2, b"RESOURCE_EXHAUSTED: quota exceeded")));
        let second =
            steps(&dir.join("second.db"), &[(2, 14, 3, None, None), (3, 15, 7, Some(timeout), None), (4, 17, 3, None, Some(quota))]);
        ["--append", &first, "--before", FIRST_END, "--append", &second, "--before", SECOND_END].map(String::from).to_vec()
    });
    let (s, first) = started(&mut h, "reply ok");
    h.chat_until(&s, "the reply's end", ended);
    assert_eq!(streamed(&mut h, &s), "ok");
    let cid = uuid::Uuid::parse_str(s.as_str()).unwrap_or_else(|e| panic!("{e}"));
    let named = ChatEvent::PromptSettled { prompt: first, uuid: agy_step_uuid(cid, 0).to_string() };
    assert!(h.chats(&s).contains(&named), "the prompt is named by its user step, read from the database: {:#?}", h.chats(&s));

    let second = h.send(&s, MAIN, "echo hi");
    let asked = h.chat_until(&s, "the permission", |e| matches!(e, ChatEvent::Request { .. }));
    let ChatEvent::Request { card } = asked.event else { panic!() };
    let allow = RequestAnswer::Permit { option: "allow".into(), reason: None };
    h.chat(&s, MAIN, ChatCommand::Answer { request: card.id.clone(), answer: allow });
    let failure = h.chat_until(&s, "the hidden failure", |e| matches!(e, ChatEvent::Failure { .. }));
    let ChatEvent::Failure { failure } = failure.event else { panic!() };
    assert_eq!(failure.prompts, [second], "{failure:?}");
    assert!(failure.message.contains("quota exceeded"), "{failure:?}");
    let ended = h.chats(&s).into_iter().rev().find_map(|e| if let ChatEvent::TurnEnded { ok, .. } = e { Some(ok) } else { None });
    assert_eq!(ended, Some(false), "the turn the hidden error ended failed");
    assert!(streamed(&mut h, &s).ends_with("hi"));
    let written = crate::cli::logged(&h.dir.path().join("stdin.jsonl"));
    assert!(written.iter().any(|l| l["id"] == "1" && l["result"]["outcome"]["optionId"] == "allow"), "{written:#?}");

    let pgid = h.hosts.pgid(&s).unwrap_or_else(|| panic!("a running CLI"));
    h.hosts.shutdown();
    assert!(wait_group_gone(pgid, NEVER), "no member of agy's group outlives the quit");
}

/// agy before 1.5 cannot steer: a prompt sent mid-turn is held, and comes back when the CLI dies with it unwritten.
#[test]
fn an_old_agys_held_prompt_returns_when_it_crashes() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let recorded = std::fs::read_to_string(agy_trace("acp-session")).unwrap_or_else(|e| panic!("{e}"));
    let old = dir.path().join("acp-session-1.4.0.jsonl");
    assert!(recorded.contains("\"version\": \"1.5.22\""), "the recorded agentInfo");
    std::fs::write(&old, recorded.replace("\"version\": \"1.5.22\"", "\"version\": \"1.4.0\"")).unwrap_or_else(|e| panic!("{e}"));
    let release = fifo(dir.path(), "never");
    let mut h = harness(path(&old), move |_| hold(FIRST_END, &release));
    let (s, _) = started(&mut h, "reply ok");
    h.chat_until(&s, "half a reply", |e| matches!(e, ChatEvent::Delta { .. }));
    h.send(&s, MAIN, "held back");
    let pgid = h.hosts.pgid(&s).unwrap_or_else(|| panic!("a running CLI"));
    // SAFETY: kill(2) on the CLI's own process group, which the test's host owns.
    unsafe { libc::kill(-pgid, libc::SIGKILL) };
    h.chat_until(&s, "the crash", |e| matches!(e, ChatEvent::Exit { exit } if !exit.closed));
    assert_eq!(h.returned_texts(&s), ["held back"]);
    assert!(wait_group_gone(pgid, NEVER));
    let written = crate::cli::logged(&h.dir.path().join("stdin.jsonl"));
    assert_eq!(written.iter().filter(|l| l["method"] == "session/prompt").count(), 1, "the held prompt was never written");
    h.hosts.shutdown();
}
