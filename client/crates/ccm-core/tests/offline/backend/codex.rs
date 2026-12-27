//! Codex's fork and Delete through `RealBackend`, each one `codex app-server` playing what 0.175.0 answered under
//! `ccm-replay --strict` (`tests/fixtures/codex-wire/one-shot-*`): the fork is the thread Codex mints, listed before it
//! is answered and opened under its parent's turns; Delete archives the rollout and the row leaves; a thread another
//! process holds is refused in words the user can act on. After an app crash, the prompt it left on a thread's queue
//! comes back to the box and the next host takes exactly that row off, leaving another client's
//! (`resume-queued-*`, a real close and resume).

use std::path::{Path, PathBuf};

use ccm_core::codex::{GONE, HELD_ELSEWHERE};
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, returned_texts};
use ccm_domain::backend::transcript::{Turn, TurnKind};
use ccm_domain::{Command, Event, Provider, SessionId};
use claude_code_manager_core::store::codex::testkit::fixture;
use serde_json::json;

use super::{Dirs, Rig};
use crate::cli::{at_hold, codex_heard, codex_kept, codex_replay, codex_run, codex_thread, codex_trace, edited, fifo, hold, path};

const PARENT: &str = "01a24d62-881b-7c73-9b4a-04823550e761";
const FORK: &str = "01a24d62-e411-7652-b8d5-f70025787fed";
const COMMANDS: &str = "01a24c05-d534-7320-9a90-502c272b95e4";
/// The ids the one-shot traces were recorded under.
const RECORDED_THREAD: &str = "01a25f00-0000-7000-8000-00000000a001";
const RECORDED_FORK: &str = "01a25f00-0000-7000-8000-00000000f001";
/// The turn the one-shot fork was recorded forking at.
const RECORDED_TURN: &str = "01a25f00-0000-7000-8000-00000000b001";
/// Where Codex answers `thread/archive` in the one-shot traces.
const ARCHIVED: &str = r#""result":{}"#;

fn sid(id: &str) -> SessionId {
    SessionId::new(id).unwrap_or_else(|e| panic!("{e}"))
}

/// The rollouts of fixture `flow` whose name holds one of `ids`.
fn rollouts(flow: &str, ids: &[&str]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut dirs = vec![fixture(flow).join("sessions")];
    while let Some(dir) = dirs.pop() {
        for path in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())).flatten().map(|e| e.path()) {
            if path.is_dir() {
                dirs.push(path);
            } else if ids.iter().any(|id| path.to_string_lossy().contains(id)) {
                found.push(path);
            }
        }
    }
    found
}

/// `rollout` placed under `home`'s `sessions/` where the fixture keeps it; the path it now has.
fn place(rollout: &Path, flow: &str, home: &Path) -> PathBuf {
    let within = rollout.strip_prefix(fixture(flow)).unwrap_or_else(|e| panic!("{e}"));
    let to = home.join(within);
    std::fs::create_dir_all(to.parent().unwrap_or(home)).unwrap_or_else(|e| panic!("{e}"));
    std::fs::copy(rollout, &to).unwrap_or_else(|e| panic!("{}: {e}", to.display()));
    to
}

/// `bin/codex` playing the one-shot `trace` under the test's thread ids, with `flags`.
fn one_shot(dirs: &Dirs, trace: &str, swaps: &[(&str, &str)], flags: Vec<String>) -> PathBuf {
    let trace = edited(&codex_trace(trace), swaps, &dirs.bin.join("one-shot.jsonl"));
    codex_replay(&dirs.bin.join("codex"), &trace, &[flags])
}

fn opened(rig: &mut Rig, view: u64, session: &str) -> Vec<Turn> {
    rig.send(Command::OpenTranscript { view, session: sid(session), branch: None });
    match rig.until("the render", |e| matches!(e, Event::Transcript { view: v, .. } if *v == view)) {
        Event::Transcript { transcript, .. } => transcript.turns,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_fork_is_the_thread_codex_mints_listed_first_and_opened_under_its_parent_s_turns() {
    let codex = std::cell::RefCell::new(PathBuf::new());
    let mut rig = Rig::with(|dirs, _| *codex.borrow_mut() = forking(dirs, Vec::new()));
    rig.send(Command::LoadSessions);
    rig.sessions_until("the parent", |rows| rows.iter().any(|r| r.id.as_str() == PARENT && r.provider == Provider::Codex));
    let parent = opened(&mut rig, 1, PARENT);
    let last = parent.iter().rev().find(|t| matches!(t.kind, TurnKind::Assistant { .. })).unwrap_or_else(|| panic!("a reply"));
    let turn = last.fork_uuid.clone().unwrap_or_else(|| panic!("a reply that ended names its Codex turn"));
    assert!(parent.iter().filter(|t| matches!(t.kind, TurnKind::User { .. })).all(|t| t.fork_uuid.is_none()), "no prompt forks");

    fork_at(&rig, &turn);
    rig.send(Command::Fork { session: sid(PARENT), at_message: turn.clone(), ask: 4 });
    let Event::Forked { made, ask, .. } = rig.until("the fork", |e| matches!(e, Event::Forked { .. })) else { panic!() };
    assert_eq!((made, ask), (Ok(sid(FORK)), 4), "the id Codex minted");
    let listed = rig.seen.iter().any(|e| matches!(e, Event::Sessions(rows) if rows.iter().any(|r| r.id.as_str() == FORK)));
    assert!(listed, "the fork is listed before the window hears of it");
    let heard = codex_heard(&codex.borrow());
    let methods: Vec<&str> = heard.iter().filter_map(|l| l["method"].as_str()).collect();
    assert_eq!(methods, ["initialize", "initialized", "thread/fork"]);
    assert_eq!(heard[2]["params"], json!({"threadId": PARENT, "lastTurnId": turn, "excludeTurns": true}));
    let home = std::fs::read_to_string(format!("{}.home", codex.borrow().display())).unwrap_or_default();
    assert_eq!(home.trim(), rig.dirs().codex_root.display().to_string(), "run on the home discovery reads");
    codex_kept(&codex.borrow(), 1);

    let fork = opened(&mut rig, 2, FORK);
    assert_eq!(&fork[..parent.len()], parent.as_slice(), "the parent's turns, once, as the parent draws them");
    assert_eq!(fork.len(), parent.len() + 2, "then the fork's own prompt and reply");
}

/// The fork's trace made to expect the turn the user forked at, which only the parent's rollout names: Codex must be
/// asked for exactly that turn.
fn fork_at(rig: &Rig, turn: &str) {
    let trace = rig.dirs().bin.join("one-shot.jsonl");
    edited(&path(&trace), &[(RECORDED_TURN, turn)], &trace);
}

/// A Codex that forks `PARENT` into `FORK`, writing the fixture's fork rollout as it answers, with `flags` (a hold).
fn forking(dirs: &Dirs, mut flags: Vec<String>) -> PathBuf {
    place(&rollouts("fork", &[PARENT])[0], "fork", &dirs.codex_root);
    flags.extend(["--append".into(), path(&rollouts("fork", &[FORK])[0]), "--before".into(), "forkedFromId".into()]);
    one_shot(dirs, "one-shot-fork-0.175.0", &[(RECORDED_THREAD, PARENT), (RECORDED_FORK, FORK)], flags)
}

/// A backend listing `COMMANDS`, whose `codex` plays the one-shot `trace` on it with `flags`; and where its rollout is.
fn archiving(trace: &str, flags: impl FnOnce(&Dirs) -> Vec<String>) -> (Rig, PathBuf) {
    let placed = std::cell::RefCell::new(PathBuf::new());
    let mut rig = Rig::with(|dirs, _| {
        *placed.borrow_mut() = place(&rollouts("commands", &[COMMANDS])[0], "commands", &dirs.codex_root);
        one_shot(dirs, trace, &[(RECORDED_FORK, COMMANDS)], flags(dirs));
    });
    rig.send(Command::LoadSessions);
    rig.sessions_until("the Codex row", |rows| rows.iter().any(|r| r.id.as_str() == COMMANDS));
    (rig, placed.into_inner())
}

fn archive_flags() -> Vec<String> {
    vec!["--archive".into(), "--before".into(), ARCHIVED.into()]
}

#[test]
fn delete_has_codex_archive_the_rollout_and_the_row_leaves() {
    let (mut rig, rollout) = archiving("one-shot-archive-0.175.0", |_| archive_flags());
    let parents = ccm_core::persist::ParentsStore::new(rig.dirs().config.join("spawn-parents.json"));
    parents.record(COMMANDS, PARENT).unwrap();
    let returned = ccm_core::persist::ReturnedStore::new(rig.dirs().config.join("returned.json"));
    let ids = |id: &str| vec![ccm_domain::backend::chat::PromptId(id.into())];
    returned.give_back([(sid(COMMANDS), ids("handed-back")), (sid(PARENT), ids("elsewhere"))]).unwrap_or_else(|e| panic!("{e}"));
    let deleting = rig.mark();
    rig.send(Command::Delete { sessions: vec![sid(COMMANDS)] });
    let Event::Deleted { sessions, refused, .. } = rig.until("the delete", |e| matches!(e, Event::Deleted { .. })) else { panic!() };
    assert_eq!((sessions, refused), (vec![sid(COMMANDS)], Vec::new()));
    let name = rollout.file_name().unwrap_or_default();
    assert!(rig.dirs().codex_root.join("archived_sessions").join(name).is_file(), "in Codex's archive, where it can be restored");
    assert_eq!(parents.load().unwrap()[COMMANDS], PARENT, "a restored rollout keeps its supervisor");
    let noted = |s: &str| returned.given_back(&sid(s)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((noted(COMMANDS), noted(PARENT)), (Vec::new(), ids("elsewhere")), "a deleted session's handed-back ids go with it");
    rig.rewind(deleting);
    rig.sessions_until("the list without it", |rows| !rows.iter().any(|r| r.id.as_str() == COMMANDS));
    codex_kept(&rig.dirs().bin.join("codex"), 1);
}

#[test]
fn a_thread_another_codex_holds_is_left_with_words_the_user_can_act_on() {
    let (mut rig, rollout) = archiving("one-shot-writer-0.175.0", |_| Vec::new());
    rig.send(Command::Delete { sessions: vec![sid(COMMANDS)] });
    let Event::Deleted { sessions, refused, .. } = rig.until("the delete", |e| matches!(e, Event::Deleted { .. })) else { panic!() };
    assert!(sessions.is_empty());
    assert_eq!(refused, [(sid(COMMANDS), HELD_ELSEWHERE.to_owned())]);
    assert!(rollout.is_file(), "the rollout stays");
    codex_kept(&rig.dirs().bin.join("codex"), 1);
}

/// The prompt a recorded run queued for this client (`scripts/record-rpc resume-queued-0.175.0`), and its text, which
/// the next host's user sends again once the box has it back.
const OURS: &str = "5e55a000-0000-4000-8000-00000000c0de";
const RESENT: &str = "queued 0 when it crashed";

/// The prompt ids `resume-queued-65-0.175.0` queued for this client, with their texts.
fn ours_65() -> Vec<(String, String)> {
    (0..65).map(|k| (format!("5e55a000-0000-4000-8000-0000000{k:05}"), format!("queued {k} when it crashed"))).collect()
}

/// A backend starting after an app crash that left `pending` on the thread of `trace` (a Codex run that queued them,
/// and another client's row, then closed), with the main window open; the `codex` resuming it (process `b`), run `n`
/// with `runs[n]`'s flags; and the thread.
fn crashed_with_queued(trace: &str, pending: &[(String, String)], runs: &[&[&str]]) -> (Rig, PathBuf, SessionId) {
    let thread = codex_thread(&codex_trace(trace), "a");
    let codex = std::cell::RefCell::new(PathBuf::new());
    let mut rig = Rig::with(|dirs, _| {
        // A host starts in the session's folder, so it must be one that exists here.
        let work = path(&dirs.work);
        let day = dirs.codex_root.join("sessions/2026/12/11");
        std::fs::create_dir_all(&day).unwrap_or_else(|e| panic!("{e}"));
        let rollout = codex_trace(&format!("{trace}.rollout"));
        edited(&rollout, &[("/sandbox/work", &work)], &day.join(format!("rollout-2026-12-11T12-15-17-{thread}.jsonl")));
        let entries: Vec<serde_json::Value> =
            pending.iter().map(|(prompt, text)| json!({"prompt": prompt, "text": text, "pid": 999_999_999})).collect();
        std::fs::write(dirs.config.join("pending.json"), json!({&thread: entries}).to_string()).unwrap_or_else(|e| panic!("{e}"));
        let played = edited(&codex_trace(trace), &[("/sandbox/work", &work)], &dirs.bin.join("resume.jsonl"));
        let runs: Vec<Vec<String>> =
            runs.iter().map(|flags| ["--proc", "b"].iter().chain(flags.iter()).map(|f| (*f).to_owned()).collect()).collect();
        *codex.borrow_mut() = codex_replay(&dirs.bin.join("codex"), &played, &runs);
    });
    rig.send(Command::LoadSessions);
    rig.sessions_until("the Codex row", |rows| rows.iter().any(|r| r.id.as_str() == thread));
    rig.window(super::MAIN);
    (rig, codex.into_inner(), sid(&thread))
}

/// The `thread/queue/delete`s Codex read, by row.
fn deleted(codex: &Path) -> Vec<String> {
    let heard = codex_heard(codex);
    let deletes = heard.iter().filter(|l| l["method"] == "thread/queue/delete");
    deletes.filter_map(|l| l["params"]["queuedSubmissionId"].as_str().map(str::to_owned)).collect()
}

#[test]
fn after_a_crash_the_next_host_takes_off_only_the_queued_row_the_box_got_back() {
    let (mut rig, codex, s) = crashed_with_queued("resume-queued-0.175.0", &[(OURS.into(), RESENT.into())], &[&[]]);
    rig.chat(&s, ChatCommand::TakeReturned);
    let back = rig.chat_until(&s, "the returned prompt", |e| matches!(e, ChatEvent::Returned { .. }));
    assert!(matches!(&back.event, ChatEvent::Returned { returned, .. } if returned_texts(returned) == [RESENT]), "{back:?}");

    rig.prompt(&s, RESENT);
    rig.chat_until(&s, "the resumed turn's end", |e| matches!(e, ChatEvent::TurnEnded { .. }));
    rig.backend.shutdown();
    codex_kept(&codex, 1);
    assert_eq!(deleted(&codex).len(), 1, "another client's row stays queued: {:?}", deleted(&codex));
    // The host forgets what it made sure of as its exit is heard, before the windows hear it.
    rig.chat_until(&s, "the host's exit", |e| matches!(e, ChatEvent::Exit { .. }));
    let left = rig.dirs().config.join("returned-prompts.json");
    assert!(!left.exists(), "the host took the row off, so nothing is noted any more");
}

/// A host that ends before Codex lists the resumed thread's queue never took a row off: the next host is told the
/// same prompts, and they are forgotten only once a host has taken their rows off.
#[test]
fn a_host_that_ends_before_the_queue_is_listed_leaves_the_handed_back_prompts_for_the_next() {
    let died = ["--exit-code", "1", "--before", OURS];
    let (mut rig, codex, s) = crashed_with_queued("resume-queued-0.175.0", &[(OURS.into(), RESENT.into())], &[&died, &[]]);
    let left = rig.dirs().config.join("returned-prompts.json");

    rig.prompt(&s, RESENT);
    rig.chat_until(&s, "the host that died before the list", |e| matches!(e, ChatEvent::Exit { .. }));
    assert!(left.exists(), "nothing took the row off, so the prompt is still noted");

    rig.prompt(&s, RESENT);
    rig.chat_until(&s, "the resumed turn's end", |e| matches!(e, ChatEvent::TurnEnded { .. }));
    rig.backend.shutdown();
    assert_eq!(codex_run(&codex, 0), ("exit 1 on purpose\n".to_owned(), 1), "the first host's Codex died before the list");
    assert_eq!(codex_run(&codex, 1), ("kept\n".to_owned(), 0));
    assert!(!PathBuf::from(format!("{}.run.2", codex.display())).exists(), "two hosts ran");
    assert_eq!(deleted(&codex).len(), 1, "the second host takes the row off");
}

/// However many prompts the box got back, the next host takes every one of their rows off, reading every page Codex
/// lists, and another client's stays.
#[test]
fn after_a_crash_with_65_queued_prompts_the_next_host_takes_off_all_their_rows_and_only_theirs() {
    let ours = ours_65();
    let (mut rig, codex, s) = crashed_with_queued("resume-queued-65-0.175.0", &ours, &[&[]]);
    rig.chat(&s, ChatCommand::TakeReturned);
    let back = rig.chat_until(&s, "the returned prompts", |e| matches!(e, ChatEvent::Returned { .. }));
    let texts: Vec<String> = ours.iter().map(|(_, text)| text.clone()).collect();
    assert!(matches!(&back.event, ChatEvent::Returned { returned, .. } if returned_texts(returned) == texts), "{back:?}");

    rig.prompt(&s, "carry on");
    rig.chat_until(&s, "the resumed turn's end", |e| matches!(e, ChatEvent::TurnEnded { .. }));
    rig.backend.shutdown();
    codex_kept(&codex, 1);
    let pages = codex_heard(&codex).iter().filter(|l| l["method"] == "thread/queue/list").count();
    assert_eq!((pages, deleted(&codex).len()), (3, 65), "every page read, every row of ours off once, another client's stays");
    rig.chat_until(&s, "the host's exit", |e| matches!(e, ChatEvent::Exit { .. }));
    assert!(!rig.dirs().config.join("returned-prompts.json").exists(), "nothing is noted once every row is off");
}

/// Which of `Lineage` and the answer `answers` names comes first.
fn first_of(rig: &mut Rig, what: &str, answers: impl Fn(&Event) -> bool) -> Event {
    rig.until(what, |e| matches!(e, Event::Lineage { .. }) || answers(e))
}

#[test]
fn a_slow_codex_archive_holds_up_no_other_command() {
    let release = std::cell::RefCell::new(PathBuf::new());
    let (mut rig, rollout) = archiving("one-shot-archive-0.175.0", |dirs| {
        *release.borrow_mut() = fifo(&dirs.bin, "archive");
        [hold(ARCHIVED, &release.borrow()), archive_flags()].concat()
    });
    rig.window(crate::MAIN);
    let deleting = rig.seen.len();
    rig.send(Command::Delete { sessions: vec![sid(COMMANDS)] });
    rig.send(Command::Lineage { session: sid(PARENT) });
    let held = at_hold(&release.borrow());
    let first = first_of(&mut rig, "the lineage or the delete", |e| matches!(e, Event::Deleted { .. }));
    assert!(matches!(first, Event::Lineage { .. }), "the lineage is answered while Codex archives: {first:?}");
    rig.prompt(&sid(COMMANDS), "must not race archive");
    let refusal = rig.chat_until(&sid(COMMANDS), "the reservation must block a new turn during native archiving", |event| {
        matches!(event, ChatEvent::Refused { .. })
    });
    assert!(matches!(refusal.event,ChatEvent::Refused{reason,..} if reason==ccm_core::hosts::DELETING));
    assert!(rig.backend.pgid(&sid(COMMANDS)).is_none());
    drop(held);
    let Event::Deleted { sessions, refused, .. } = rig.until("the delete", |e| matches!(e, Event::Deleted { .. })) else { panic!() };
    assert_eq!((sessions, refused), (vec![sid(COMMANDS)], Vec::new()));
    let name = rollout.file_name().unwrap_or_default();
    assert!(rig.dirs().codex_root.join("archived_sessions").join(name).is_file());
    rig.rewind(deleting);
    rig.sessions_until("the list without it", |rows| !rows.iter().any(|r| r.id.as_str() == COMMANDS));
    codex_kept(&rig.dirs().bin.join("codex"), 1);
}

#[test]
fn a_slow_codex_fork_holds_up_no_other_command_and_is_listed_before_it_is_answered() {
    let release = std::cell::RefCell::new(PathBuf::new());
    let mut rig = Rig::with(|dirs, _| {
        *release.borrow_mut() = fifo(&dirs.bin, "fork");
        forking(dirs, hold("forkedFromId", &release.borrow()));
    });
    rig.send(Command::LoadSessions);
    rig.sessions_until("the parent", |rows| rows.iter().any(|r| r.id.as_str() == PARENT));
    let parent = opened(&mut rig, 1, PARENT);
    let last = parent.iter().rev().find(|t| matches!(t.kind, TurnKind::Assistant { .. })).unwrap_or_else(|| panic!("a reply"));
    let turn = last.fork_uuid.clone().unwrap_or_else(|| panic!("a fork point"));
    let mark = rig.seen.len();
    fork_at(&rig, &turn);
    rig.send(Command::Fork { session: sid(PARENT), at_message: turn, ask: 5 });
    rig.send(Command::Lineage { session: sid(PARENT) });
    let held = at_hold(&release.borrow());
    let first = first_of(&mut rig, "the lineage or the fork", |e| matches!(e, Event::Forked { .. }));
    assert!(matches!(first, Event::Lineage { .. }), "the lineage is answered while Codex forks: {first:?}");
    drop(held);
    let Event::Forked { made, .. } = rig.until("the fork", |e| matches!(e, Event::Forked { .. })) else { panic!() };
    assert_eq!(made, Ok(sid(FORK)));
    let listed = rig.seen[mark..].iter().any(|e| matches!(e, Event::Sessions(rows) if rows.iter().any(|r| r.id.as_str() == FORK)));
    assert!(listed, "the fork is listed before the window hears of it");
    codex_kept(&rig.dirs().bin.join("codex"), 1);
}

/// A listed session whose rollout left `sessions/` (archived or deleted while its window stayed open) is never carried
/// on as a fresh thread under a new id: the send is refused in words, its text goes back once, and no thread opens.
#[test]
fn a_send_to_a_session_whose_rollout_left_starts_no_new_thread() {
    let (mut rig, codex, s) = crashed_with_queued("resume-queued-0.175.0", &[], &[&[]]);
    let sessions = rig.dirs().codex_root.join("sessions");
    std::fs::remove_dir_all(&sessions).unwrap_or_else(|e| panic!("{e}"));

    rig.prompt(&s, "carry on");
    let exit = rig.chat_until(&s, "the refused start", |e| matches!(e, ChatEvent::Exit { .. }));
    assert!(matches!(&exit.event, ChatEvent::Exit { exit } if exit.spawn_failed && exit.stderr_tail == [GONE]), "{exit:?}");
    let back = rig.chat_until(&s, "the text back", |e| matches!(e, ChatEvent::Returned { .. }));
    assert!(matches!(&back.event, ChatEvent::Returned { returned, .. } if returned_texts(returned) == ["carry on"]), "{back:?}");
    rig.backend.shutdown();
    let heard = codex_heard(&codex);
    let opens: Vec<&serde_json::Value> = heard.iter().filter(|l| l["method"].as_str().is_some_and(|m| m.starts_with("thread/"))).collect();
    assert!(opens.is_empty(), "no thread opens for it: {opens:?}");
}
