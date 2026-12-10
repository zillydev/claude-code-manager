//! Codex's fork and Delete through `RealBackend`, each one `codex app-server` playing what 0.175.0 answered
//! (`tests/fixtures/codex-wire/one-shot-*`): the fork is the thread Codex mints, listed before it is answered and opened
//! under its parent's turns; Delete archives the rollout and the row leaves; a thread another process holds is refused
//! in words the user can act on. After an app crash, the prompt it left on a thread's queue comes back to the box and
//! the next host takes exactly that row off, leaving another client's.

use std::path::{Path, PathBuf};

use ccm_core::codex::{GONE, HELD_ELSEWHERE};
use ccm_domain::backend::chat::{ChatCommand, ChatEvent};
use ccm_domain::backend::transcript::{Turn, TurnKind};
use ccm_domain::{Command, Event, Provider, SessionId};
use claude_code_manager_core::store::codex::testkit::fixture;
use serde_json::json;

use super::Rig;
use crate::cli::{codex_heard, codex_stand_in_acting, codex_trace, script};

const PARENT: &str = "01a24d62-881b-7c73-9b4a-04823550e761";
const FORK: &str = "01a24d62-e411-7652-b8d5-f70025787fed";
const COMMANDS: &str = "01a24c05-d534-7320-9a90-502c272b95e4";
/// The ids the one-shot traces were recorded under.
const RECORDED_THREAD: &str = "01a25f00-0000-7000-8000-00000000a001";
const RECORDED_FORK: &str = "01a25f00-0000-7000-8000-00000000f001";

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
    let mut rig = Rig::with(|dirs, _| {
        place(&rollouts("fork", &[PARENT])[0], "fork", &dirs.codex_root);
        // Codex writes the fork's rollout as it answers; the fixture's own fork stands in for it.
        let fork = &rollouts("fork", &[FORK])[0];
        let day = dirs.codex_root.join(fork.parent().and_then(|d| d.strip_prefix(fixture("fork")).ok()).unwrap_or(Path::new("")));
        let act = format!("mkdir -p '{}' && cp '{}' '{}'", day.display(), fork.display(), day.display());
        let swaps = [(RECORDED_THREAD, PARENT), (RECORDED_FORK, FORK)];
        *codex.borrow_mut() = codex_stand_in_acting(&dirs.bin.join("codex"), &codex_trace("one-shot-fork-0.175.0"), &swaps, &act);
    });
    rig.send(Command::LoadSessions);
    rig.sessions_until("the parent", |rows| rows.iter().any(|r| r.id.as_str() == PARENT && r.provider == Provider::Codex));
    let parent = opened(&mut rig, 1, PARENT);
    let last = parent.iter().rev().find(|t| matches!(t.kind, TurnKind::Assistant { .. })).unwrap_or_else(|| panic!("a reply"));
    let turn = last.fork_uuid.clone().unwrap_or_else(|| panic!("a reply that ended names its Codex turn"));
    assert!(parent.iter().filter(|t| matches!(t.kind, TurnKind::User { .. })).all(|t| t.fork_uuid.is_none()), "no prompt forks");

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

    let fork = opened(&mut rig, 2, FORK);
    assert_eq!(&fork[..parent.len()], parent.as_slice(), "the parent's turns, once, as the parent draws them");
    assert_eq!(fork.len(), parent.len() + 2, "then the fork's own prompt and reply");
}

/// A backend listing `COMMANDS`, whose `codex` plays the one-shot `trace` on it, running `act(home, rollout)` before it
/// answers.
fn archiving(trace: &str, act: impl Fn(&Path, &Path) -> String) -> (Rig, PathBuf) {
    let placed = std::cell::RefCell::new(PathBuf::new());
    let mut rig = Rig::with(|dirs, _| {
        let rollout = place(&rollouts("commands", &[COMMANDS])[0], "commands", &dirs.codex_root);
        let swaps = [(RECORDED_FORK, COMMANDS)];
        codex_stand_in_acting(&dirs.bin.join("codex"), &codex_trace(trace), &swaps, &act(&dirs.codex_root, &rollout));
        *placed.borrow_mut() = rollout;
    });
    rig.send(Command::LoadSessions);
    rig.sessions_until("the Codex row", |rows| rows.iter().any(|r| r.id.as_str() == COMMANDS));
    (rig, placed.into_inner())
}

#[test]
fn delete_has_codex_archive_the_rollout_and_the_row_leaves() {
    let (mut rig, rollout) = archiving("one-shot-archive-0.175.0", |home, rollout| {
        format!("mkdir -p '{0}' && mv '{1}' '{0}/'", home.join("archived_sessions").display(), rollout.display())
    });
    let deleting = rig.mark();
    rig.send(Command::Delete { sessions: vec![sid(COMMANDS)] });
    let Event::Deleted { sessions, refused, .. } = rig.until("the delete", |e| matches!(e, Event::Deleted { .. })) else { panic!() };
    assert_eq!((sessions, refused), (vec![sid(COMMANDS)], Vec::new()));
    let name = rollout.file_name().unwrap_or_default();
    assert!(rig.dirs().codex_root.join("archived_sessions").join(name).is_file(), "in Codex's archive, where it can be restored");
    rig.rewind(deleting);
    rig.sessions_until("the list without it", |rows| !rows.iter().any(|r| r.id.as_str() == COMMANDS));
}

#[test]
fn a_thread_another_codex_holds_is_left_with_words_the_user_can_act_on() {
    let (mut rig, rollout) = archiving("one-shot-writer-0.175.0", |_, _| String::new());
    rig.send(Command::Delete { sessions: vec![sid(COMMANDS)] });
    let Event::Deleted { sessions, refused, .. } = rig.until("the delete", |e| matches!(e, Event::Deleted { .. })) else { panic!() };
    assert!(sessions.is_empty());
    assert_eq!(refused, [(sid(COMMANDS), HELD_ELSEWHERE.to_owned())]);
    assert!(rollout.is_file(), "the rollout stays");
}

/// A `codex app-server` at `at` answering by method: `thread` resumes with two rows queued, one naming `ours` and one
/// another client's, and a delete is followed by a turn that starts and ends; every line it reads is kept as
/// `codex_heard` reads it. With `die_once`, its first run exits as `thread/queue/list` arrives, before answering.
fn queue_keeper(at: &Path, thread: &str, ours: &str, die_once: bool) -> PathBuf {
    let rows = json!({"data": [
        {"id": "sub-crashed", "clientUserMessageId": ours, "input": []},
        {"id": "sub-elsewhere", "clientUserMessageId": "typed-in-the-tui", "input": []},
    ], "nextCursor": null});
    let models = json!({"data": [{"id": "gpt-6.2-sol", "model": "gpt-6.2-sol", "displayName": "GPT-6.2-Sol", "hidden": false,
        "isDefault": true, "defaultReasoningEffort": "low", "supportedReasoningEfforts": [{"reasoningEffort": "low"}]}],
        "nextCursor": null});
    let turn = |status: &str| json!({"threadId": thread, "turn": {"id": "turn-1", "status": status, "items": []}});
    // Single-quoted for sh: none of these lines holds a `'`.
    let answer = |result: serde_json::Value| format!("printf '%s\\n' '{{\"id\":'\"$id\"',\"result\":{result}}}'");
    let say = |method: &str, params: serde_json::Value| format!("printf '%s\\n' '{}'", json!({"method": method, "params": params}));
    let arms = [
        ("initialize", answer(json!({"userAgent": "ccm/0.175.0 (Mac OS 27; arm64)"}))),
        ("model/list", answer(models)),
        ("thread/resume", answer(json!({"thread": {"id": thread}, "model": "gpt-6.2-sol", "reasoningEffort": "low"}))),
        ("thread/queue/list", {
            let died = format!("{}.died", at.display());
            let die = if die_once { format!("[ -e '{died}' ] || {{ : > '{died}'; exit 1; }}; ") } else { String::new() };
            format!("{die}{}", answer(rows))
        }),
        (
            "thread/queue/delete",
            [answer(json!({"deleted": true})), say("turn/started", turn("inProgress")), say("turn/completed", turn("completed"))]
                .join("; "),
        ),
        ("turn/start", answer(json!({"turn": {"id": "turn-1", "status": "inProgress", "items": []}}))),
        ("*", answer(json!({}))),
    ];
    let cases: String = arms.iter().map(|(method, then)| format!("    {method}) {then} ;;\n")).collect();
    let body = format!(
        "while IFS= read -r line; do
  printf '%s\\n' \"$line\" >> '{at}.stdin'
  id=$(printf '%s' \"$line\" | sed -n 's/^{{\"id\":\\([0-9]*\\),.*/\\1/p')
  [ -n \"$id\" ] || continue
  method=$(printf '%s' \"$line\" | sed -n 's/^[^}}]*\"method\":\"\\([^\"]*\\)\".*/\\1/p')
  case \"$method\" in
{cases}  esac
done",
        at = at.display()
    );
    script(at, &body)
}

#[test]
fn after_a_crash_the_next_host_takes_off_only_the_queued_row_the_box_got_back() {
    let ours = "5e55a000-0000-4000-8000-00000000c0de";
    let codex = std::cell::RefCell::new(PathBuf::new());
    let mut rig = Rig::with(|dirs, _| {
        let rollout = place(&rollouts("commands", &[COMMANDS])[0], "commands", &dirs.codex_root);
        // A host starts in the session's folder, so it must be one that exists here.
        let text = std::fs::read_to_string(&rollout).unwrap_or_else(|e| panic!("{e}"));
        let work = dirs.work.display().to_string();
        std::fs::write(&rollout, text.replace("/Users/dev/my/Dev/Personal/claude-manager", &work)).unwrap_or_else(|e| panic!("{e}"));
        let pending = json!({COMMANDS: [{"prompt": ours, "text": "queued when it crashed", "pid": 999_999_999}]});
        std::fs::write(dirs.config.join("pending.json"), pending.to_string()).unwrap_or_else(|e| panic!("{e}"));
        *codex.borrow_mut() = queue_keeper(&dirs.bin.join("codex"), COMMANDS, ours, false);
    });
    rig.send(Command::LoadSessions);
    rig.sessions_until("the Codex row", |rows| rows.iter().any(|r| r.id.as_str() == COMMANDS));
    let s = sid(COMMANDS);
    rig.window(super::MAIN);
    rig.chat(&s, ChatCommand::TakeReturned);
    let back = rig.chat_until(&s, "the returned prompt", |e| matches!(e, ChatEvent::Returned { .. }));
    assert!(matches!(&back.event, ChatEvent::Returned { texts, .. } if *texts == ["queued when it crashed"]), "{back:?}");

    rig.prompt(&s, "carry on");
    rig.chat_until(&s, "the turn the stand-in ends once it took the row off", |e| matches!(e, ChatEvent::TurnEnded { .. }));
    rig.backend.shutdown();
    let heard = codex_heard(&codex.borrow());
    let deletes: Vec<&serde_json::Value> = heard.iter().filter(|l| l["method"] == "thread/queue/delete").collect();
    assert_eq!(deletes.len(), 1, "another client's row stays queued: {deletes:?}");
    assert_eq!(deletes[0]["params"], json!({"threadId": COMMANDS, "queuedSubmissionId": "sub-crashed"}));
    // The host forgets what it made sure of as its exit is heard, before the windows hear it.
    rig.chat_until(&s, "the host's exit", |e| matches!(e, ChatEvent::Exit { .. }));
    let left = rig.dirs().config.join("returned-prompts.rune.json");
    assert!(!left.exists(), "the host took the row off, so nothing is noted any more");
}

/// A host that ends before Codex lists the resumed thread's queue never took a row off: the next host is told the
/// same prompts, and they are forgotten only once a host has taken their rows off.
#[test]
fn a_host_that_ends_before_the_queue_is_listed_leaves_the_handed_back_prompts_for_the_next() {
    let ours = "5e55a000-0000-4000-8000-00000000d1ed";
    let codex = std::cell::RefCell::new(PathBuf::new());
    let mut rig = Rig::with(|dirs, _| {
        let rollout = place(&rollouts("commands", &[COMMANDS])[0], "commands", &dirs.codex_root);
        let text = std::fs::read_to_string(&rollout).unwrap_or_else(|e| panic!("{e}"));
        let work = dirs.work.display().to_string();
        std::fs::write(&rollout, text.replace("/Users/dev/my/Dev/Personal/claude-manager", &work)).unwrap_or_else(|e| panic!("{e}"));
        let pending = json!({COMMANDS: [{"prompt": ours, "text": "queued when it crashed", "pid": 999_999_999}]});
        std::fs::write(dirs.config.join("pending.json"), pending.to_string()).unwrap_or_else(|e| panic!("{e}"));
        *codex.borrow_mut() = queue_keeper(&dirs.bin.join("codex"), COMMANDS, ours, true);
    });
    rig.send(Command::LoadSessions);
    rig.sessions_until("the Codex row", |rows| rows.iter().any(|r| r.id.as_str() == COMMANDS));
    let s = sid(COMMANDS);
    rig.window(super::MAIN);
    let left = rig.dirs().config.join("returned-prompts.rune.json");

    rig.prompt(&s, "carry on");
    rig.chat_until(&s, "the host that died before the list", |e| matches!(e, ChatEvent::Exit { .. }));
    assert!(left.exists(), "nothing took the row off, so the prompt is still noted");

    rig.prompt(&s, "carry on again");
    rig.chat_until(&s, "the turn the stand-in ends once it took the row off", |e| matches!(e, ChatEvent::TurnEnded { .. }));
    rig.backend.shutdown();
    let heard = codex_heard(&codex.borrow());
    let deletes: Vec<&serde_json::Value> = heard.iter().filter(|l| l["method"] == "thread/queue/delete").collect();
    assert_eq!(deletes.len(), 1, "the second host takes the row off: {deletes:?}");
    assert_eq!(deletes[0]["params"], json!({"threadId": COMMANDS, "queuedSubmissionId": "sub-crashed"}));
}

/// Which of `Lineage` and the answer `answers` names comes first.
fn first_of(rig: &mut Rig, what: &str, answers: impl Fn(&Event) -> bool) -> Event {
    rig.until(what, |e| matches!(e, Event::Lineage { .. }) || answers(e))
}

#[test]
fn a_slow_codex_archive_holds_up_no_other_command() {
    let (mut rig, rollout) = archiving("one-shot-archive-0.175.0", |home, rollout| {
        format!("sleep 2; mkdir -p '{0}' && mv '{1}' '{0}/'", home.join("archived_sessions").display(), rollout.display())
    });
    let deleting = rig.seen.len();
    rig.send(Command::Delete { sessions: vec![sid(COMMANDS)] });
    rig.send(Command::Lineage { session: sid(PARENT) });
    let first = first_of(&mut rig, "the lineage or the delete", |e| matches!(e, Event::Deleted { .. }));
    assert!(matches!(first, Event::Lineage { .. }), "the lineage is answered while Codex archives: {first:?}");
    let Event::Deleted { sessions, refused, .. } = rig.until("the delete", |e| matches!(e, Event::Deleted { .. })) else { panic!() };
    assert_eq!((sessions, refused), (vec![sid(COMMANDS)], Vec::new()));
    let name = rollout.file_name().unwrap_or_default();
    assert!(rig.dirs().codex_root.join("archived_sessions").join(name).is_file());
    rig.rewind(deleting);
    rig.sessions_until("the list without it", |rows| !rows.iter().any(|r| r.id.as_str() == COMMANDS));
}

#[test]
fn a_slow_codex_fork_holds_up_no_other_command_and_is_listed_before_it_is_answered() {
    let mut rig = Rig::with(|dirs, _| {
        place(&rollouts("fork", &[PARENT])[0], "fork", &dirs.codex_root);
        let fork = &rollouts("fork", &[FORK])[0];
        let day = dirs.codex_root.join(fork.parent().and_then(|d| d.strip_prefix(fixture("fork")).ok()).unwrap_or(Path::new("")));
        let act = format!("sleep 2; mkdir -p '{}' && cp '{}' '{}'", day.display(), fork.display(), day.display());
        let swaps = [(RECORDED_THREAD, PARENT), (RECORDED_FORK, FORK)];
        codex_stand_in_acting(&dirs.bin.join("codex"), &codex_trace("one-shot-fork-0.175.0"), &swaps, &act);
    });
    rig.send(Command::LoadSessions);
    rig.sessions_until("the parent", |rows| rows.iter().any(|r| r.id.as_str() == PARENT));
    let parent = opened(&mut rig, 1, PARENT);
    let last = parent.iter().rev().find(|t| matches!(t.kind, TurnKind::Assistant { .. })).unwrap_or_else(|| panic!("a reply"));
    let turn = last.fork_uuid.clone().unwrap_or_else(|| panic!("a fork point"));
    let mark = rig.seen.len();
    rig.send(Command::Fork { session: sid(PARENT), at_message: turn, ask: 5 });
    rig.send(Command::Lineage { session: sid(PARENT) });
    let first = first_of(&mut rig, "the lineage or the fork", |e| matches!(e, Event::Forked { .. }));
    assert!(matches!(first, Event::Lineage { .. }), "the lineage is answered while Codex forks: {first:?}");
    let Event::Forked { made, .. } = rig.until("the fork", |e| matches!(e, Event::Forked { .. })) else { panic!() };
    assert_eq!(made, Ok(sid(FORK)));
    let listed = rig.seen[mark..].iter().any(|e| matches!(e, Event::Sessions(rows) if rows.iter().any(|r| r.id.as_str() == FORK)));
    assert!(listed, "the fork is listed before the window hears of it");
}

/// A listed session whose rollout left `sessions/` (archived or deleted while its window stayed open) is never carried
/// on as a fresh thread under a new id: the send is refused in words, its text goes back once, and no thread opens.
#[test]
fn a_send_to_a_session_whose_rollout_left_starts_no_new_thread() {
    let codex = std::cell::RefCell::new(PathBuf::new());
    let rollout = std::cell::RefCell::new(PathBuf::new());
    let mut rig = Rig::with(|dirs, _| {
        let placed = place(&rollouts("commands", &[COMMANDS])[0], "commands", &dirs.codex_root);
        let text = std::fs::read_to_string(&placed).unwrap_or_else(|e| panic!("{e}"));
        let work = dirs.work.display().to_string();
        std::fs::write(&placed, text.replace("/Users/dev/my/Dev/Personal/claude-manager", &work)).unwrap_or_else(|e| panic!("{e}"));
        *rollout.borrow_mut() = placed;
        *codex.borrow_mut() = queue_keeper(&dirs.bin.join("codex"), COMMANDS, "none", false);
    });
    rig.send(Command::LoadSessions);
    rig.sessions_until("the Codex row", |rows| rows.iter().any(|r| r.id.as_str() == COMMANDS));
    let s = sid(COMMANDS);
    rig.window(super::MAIN);
    std::fs::remove_file(&*rollout.borrow()).unwrap_or_else(|e| panic!("{e}"));

    rig.prompt(&s, "carry on");
    let exit = rig.chat_until(&s, "the refused start", |e| matches!(e, ChatEvent::Exit { .. }));
    assert!(matches!(&exit.event, ChatEvent::Exit { exit } if exit.spawn_failed && exit.stderr_tail == [GONE]), "{exit:?}");
    let back = rig.chat_until(&s, "the text back", |e| matches!(e, ChatEvent::Returned { .. }));
    assert!(matches!(&back.event, ChatEvent::Returned { texts, .. } if *texts == ["carry on"]), "{back:?}");
    rig.backend.shutdown();
    let heard = codex_heard(&codex.borrow());
    let opens: Vec<&serde_json::Value> = heard.iter().filter(|l| l["method"].as_str().is_some_and(|m| m.starts_with("thread/"))).collect();
    assert!(opens.is_empty(), "no thread opens for it: {opens:?}");
}
