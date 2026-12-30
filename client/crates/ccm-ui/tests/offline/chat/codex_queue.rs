//! Codex's queue in the window over traces recorded on 0.175.0 (`codex-wire/queue-*`), with Claude's keys: ⌘Enter
//! while a turn runs puts the prompt on the thread's queue (`thread/queue/add`) as a tray row that the next turn
//! takes; ↑ in an empty box takes it back (`thread/queue/delete`) into the box; Enter steers the running turn
//! (`turn/steer`) with no stop on the queue; and a Stop leaves the queue to run next (`thread/queue/start`). After an app crash, a
//! prompt left on Codex's queue comes back to the box and Enter sends it again on a host that takes exactly its row off
//! (`codex-wire/resume-queued-0.175.0`, a real close and resume, played as a contract by `ccm-replay --strict` after
//! the model probe opening the session runs).

use ccm_core::persist::PendingStore;
use ccm_domain::SessionId;
use ccm_domain::backend::chat::{PromptId, RunState};
use rune::{Key, Mods};
use serde_json::Value;

use super::codex::{first_send, seed};
use super::{box_text, enter, queued_texts};
use crate::support::{Replay, TestApp, click, escape, press, reveal, settle, type_text};
use crate::test_app::fixtures::FIXTURES;
use crate::test_app::replay::{run_ended, run_started};

pub(crate) const SLEEP_4: &str = "Run the shell command `sleep 4` first, then reply in one short line listing every message I sent you.";
const SLEEP_6: &str = "Run the shell command `sleep 6` first, then reply in one short line listing every message I sent you.";
const SLEEP_8: &str = "Run the shell command `sleep 8` first, then reply in one short line listing every message I sent you.";
pub(crate) const TWO: &str = "Reply with just: two";

/// What the `codex app-server` replays read.
fn wire(app: &TestApp) -> String {
    std::fs::read_to_string(app.config.path().join("cli/stdin-codex.log")).unwrap_or_default()
}

fn wired(app: &TestApp, what: &str) -> bool {
    ccm_core::timing::poll_until(crate::test_app::NEVER, || wire(app).contains(what))
}

/// A new Codex session whose first turn runs, playing `play`.
fn running(play: Replay, first: &str) -> TestApp {
    let mut app = seed(play).start();
    running_on(&mut app, first);
    app
}

/// `first` sent as a new Codex session's first prompt in `app`, its turn running.
pub(crate) fn running_on(app: &mut TestApp, first: &str) {
    first_send(app, first);
    app.pump_until("the turn running", |rt| rt.state.session().chat().is_some_and(|c| c.run == RunState::Running));
}

/// `text` typed into the box and sent with ⌘Enter while the turn runs: a tray row, which ↑ takes back once Codex
/// named it on its queue.
pub(crate) fn queue(app: &mut TestApp, text: &str) {
    type_text(&mut app.rt, text);
    super::queue(&mut app.rt);
    let row = text.to_owned();
    app.pump_until("the tray row", move |rt| queued_texts(rt).contains(&row));
    let n = queued_texts(&app.rt).len();
    app.pump_until("on Codex's queue", move |rt| rt.state.session().chat().is_some_and(|c| c.withdrawable().len() == n));
}

fn idle(app: &mut TestApp) {
    app.pump_until("the session idle", |rt| {
        rt.state.session().chat().is_some_and(|c| c.run == RunState::Idle && c.queued().next().is_none())
    });
}

#[test]
fn cmd_enter_mid_turn_queues_a_tray_row_on_codex_s_queue_that_the_next_turn_takes() {
    let mut app = running(Replay::new("codex-wire/queue-drain-0.175.0").hold("ended", "turn/completed"), SLEEP_4);
    queue(&mut app, TWO);
    app.hold("ended");
    assert!(wired(&app, "\"method\":\"thread/queue/add\""), "{}", wire(&app));
    assert!(app.rt.find("queue-tray").is_some(), "drawn in the tray");
    app.release("ended");
    idle(&mut app);
    assert_eq!(wire(&app).matches("\"method\":\"turn/start\"").count(), 1, "Codex started the queued turn itself");
    assert_eq!(box_text(&app.rt), "", "taken, never handed back");
}

#[test]
fn up_in_an_empty_box_takes_a_codex_queue_row_back_into_the_box() {
    let mut app = running(Replay::new("codex-wire/queue-withdraw-0.175.0"), SLEEP_4);
    queue(&mut app, TWO);
    press(&mut app.rt, Key::Up, Mods::default());
    assert!(wired(&app, "\"method\":\"thread/queue/delete\""), "{}", wire(&app));
    app.pump_until("the text back in the box", |rt| box_text(rt) == TWO);
    idle(&mut app);
    assert_eq!(box_text(&app.rt), TWO);
}

#[test]
fn enter_steers_the_running_turn_straight_away() {
    let mut app = running(Replay::new("codex-wire/queue-steer-0.175.0"), SLEEP_6);
    for text in ["Also say: two", "Also say: three"] {
        type_text(&mut app.rt, text);
        enter(&mut app.rt);
    }
    assert!(wired(&app, "Also say: three"), "Enter steers: {}", wire(&app));
    let rows = app.rt.state.session().chat_queued();
    assert!(rows.iter().all(|q| q.steering || q.sending), "steering, never offered back: {rows:?}");
    assert!(app.rt.state.session().chat().is_some_and(|c| c.withdrawable().is_empty()));
    idle(&mut app);
    let log = wire(&app);
    let steers: Vec<&str> = log.lines().filter(|l| l.contains("\"method\":\"turn/steer\"")).collect();
    assert_eq!(steers.len(), 2, "{log}");
    assert!(steers[0].contains("Also say: two") && steers[1].contains("Also say: three"), "in send order: {steers:?}");
    assert!(!log.contains("thread/queue/add") && !log.contains("thread/queue/delete"), "no detour through the queue: {log}");
    assert_eq!(log.matches("\"method\":\"turn/start\"").count(), 1, "one turn took all three");
}

#[test]
fn a_stop_leaves_codex_s_queue_to_run_next() {
    let mut app = running(Replay::new("codex-wire/queue-stop-0.175.0"), SLEEP_8);
    queue(&mut app, TWO);
    escape(&mut app.rt);
    assert!(wired(&app, "\"method\":\"turn/interrupt\""), "{}", wire(&app));
    assert!(wired(&app, "\"method\":\"thread/queue/start\""), "the stopped turn's queue starts: {}", wire(&app));
    idle(&mut app);
    assert_eq!(box_text(&app.rt), "", "the queued prompt ran rather than coming back");
}

/// The trace's prompt of ours that the crash left on Codex's queue, beside another client's, and its text.
const CRASHED: &str = "5e55a000-0000-4000-8000-00000000c0de";
const RESENT: &str = "queued 0 when it crashed";

/// `resume-queued-0.175.0`'s lines of process `proc`, as JSON.
fn resumed(proc: &str) -> Vec<Value> {
    let path = format!("{FIXTURES}/codex-wire/resume-queued-0.175.0.jsonl");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let records = text.lines().map(|l| serde_json::from_str::<Value>(l).unwrap_or_else(|e| panic!("{e}")));
    records.filter(|r| r["proc"] == proc).map(|r| r["msg"].clone()).collect()
}

#[test]
fn after_a_crash_enter_sends_the_prompt_back_from_codex_s_queue_on_a_host_that_takes_only_its_row_off() {
    let a = resumed("a");
    let thread =
        a.iter().find_map(|m| m.pointer("/result/thread/id").and_then(Value::as_str)).unwrap_or_else(|| panic!("a thread")).to_owned();
    let listed = resumed("b").into_iter().filter_map(|m| m.pointer("/result/data").and_then(Value::as_array).cloned());
    let row = listed.flatten().find(|r| r["clientUserMessageId"] == CRASHED).unwrap_or_else(|| panic!("our queued row"));
    let reports = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let (probed, hosted) = (reports.path().join("probe.report"), reports.path().join("host.report"));
    // Opening the session probes Codex's models in a run of its own (run 0), awaited below, before Enter starts the
    // host (run 1).
    let probe = Replay::new("codex-wire/model-list-0.175.0").flags(&["--strict", &probed.display().to_string()]);
    let host = Replay::new("codex-wire/resume-queued-0.175.0").flags(&["--strict", &hosted.display().to_string(), "--proc", "b"]);
    let play = probe.then(host);
    let (placed, crashed) = (thread.clone(), thread.clone());
    let mut app = seed(play)
        .copy(move |root, _| {
            // The rollout Codex wrote, in a folder that exists here: a host starts in its session's folder.
            let work = root.join("codex-work");
            let day = root.join("codex/sessions/2026/12/11");
            std::fs::create_dir_all(&work).and_then(|()| std::fs::create_dir_all(&day)).unwrap_or_else(|e| panic!("{e}"));
            let rollout = std::fs::read_to_string(format!("{FIXTURES}/codex-wire/resume-queued-0.175.0.rollout.jsonl"))
                .unwrap_or_else(|e| panic!("{e}"));
            let to = day.join(format!("rollout-2026-12-11T12-15-17-{placed}.jsonl"));
            std::fs::write(to, rollout.replace("/sandbox/work", &work.display().to_string())).unwrap_or_else(|e| panic!("{e}"));
        })
        .files(move |config, _| {
            let session = SessionId::new(crashed).unwrap_or_else(|e| panic!("{e}"));
            let left = [(PromptId(CRASHED.into()), RESENT.into())];
            PendingStore::new(config.pending_json()).update(&session, &left, None, &[]).unwrap_or_else(|e| panic!("{e}"));
        })
        .start();
    let key = format!("session:{thread}");
    reveal(&mut app.rt, &key);
    click(&mut app.rt, &key);
    app.until_shown(&SessionId::new(thread.clone()).unwrap_or_else(|e| panic!("{e}")));
    click(&mut app.rt, "composer");
    settle(&mut app.rt);
    app.pump_until("the crashed prompt back in the box", |rt| box_text(rt) == RESENT);
    let cli = app.config.path().join("cli");
    assert_eq!(run_ended(&cli, "codex", 0), Some(0), "the model probe ended before the host starts");
    assert_eq!(std::fs::read_to_string(&probed).unwrap_or_default(), "kept\n", "the probe's every line is the one Codex was sent");

    enter(&mut app.rt);
    // The run is also idle while the resumed host is starting. The sent prompt stays busy through TurnEnded.
    let ended = app.try_pump_until(|rt| rt.state.session().chat().is_some_and(|c| !c.busy()));
    // The host keeps its contract only once it closes Codex's stdin.
    app.backend.shutdown();
    let exit = run_ended(&cli, "codex", 1);
    let said = std::fs::read_to_string(&hosted).unwrap_or_else(|e| format!("{}: {e}", hosted.display()));
    let log = wire(&app);
    assert!(ended, "the resumed turn timed out after {:?}: {said}\n{log}", crate::test_app::NEVER);
    assert_eq!(exit, Some(0), "the host's Codex exited cleanly: {said}\n{log}");
    assert_eq!(said, "kept\n", "the host's every line is the one Codex 0.175.0 was sent");
    assert!(!run_started(&cli, "codex", 2), "one probe and one host");
    assert_eq!(box_text(&app.rt), "", "the resumed turn took the recovered prompt");
    assert!(log.contains("\"method\":\"thread/resume\""), "{log}");
    let deletes: Vec<&str> = log.lines().filter(|l| l.contains("\"method\":\"thread/queue/delete\"")).collect();
    assert_eq!(deletes.len(), 1, "another client's row stays queued: {log}");
    assert!(deletes[0].contains(row["id"].as_str().unwrap_or_default()), "the row of the prompt sent again: {deletes:?}");
}
