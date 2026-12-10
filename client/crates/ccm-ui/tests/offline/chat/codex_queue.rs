//! Codex's queue in the window over traces recorded on 0.175.0 (`codex-wire/queue-*`), with Claude's keys: Enter
//! while a turn runs puts the prompt on the thread's queue (`thread/queue/add`) as a tray row that the next turn
//! takes; ↑ in an empty box takes it back (`thread/queue/delete`) into the box; ⌃Enter steers what waits into the
//! running turn (`turn/steer`); and a Stop leaves the queue to run next (`thread/queue/start`).

use ccm_domain::backend::chat::RunState;
use rune::{Key, Mods};

use super::codex::{first_send, seed};
use super::{box_text, enter, queued_texts};
use crate::support::{Replay, TestApp, escape, press, type_text};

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
    app.pump_until("the turn running", |rt| rt.state.chat().is_some_and(|c| c.run == RunState::Running));
}

/// `text` typed into the box and sent with Enter while the turn runs: a tray row, which ↑ takes back once Codex
/// named it on its queue.
pub(crate) fn queue(app: &mut TestApp, text: &str) {
    type_text(&mut app.rt, text);
    enter(&mut app.rt);
    let row = text.to_owned();
    app.pump_until("the tray row", move |rt| queued_texts(rt).contains(&row));
    let n = queued_texts(&app.rt).len();
    app.pump_until("on Codex's queue", move |rt| rt.state.chat().is_some_and(|c| c.withdrawable().len() == n));
}

fn idle(app: &mut TestApp) {
    app.pump_until("the session idle", |rt| rt.state.chat().is_some_and(|c| c.run == RunState::Idle && c.queued().next().is_none()));
}

#[test]
fn enter_mid_turn_queues_a_tray_row_on_codex_s_queue_that_the_next_turn_takes() {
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
fn ctrl_enter_steers_every_waiting_row_into_the_running_turn_oldest_first() {
    let mut app = running(Replay::new("codex-wire/queue-steer-0.175.0"), SLEEP_6);
    queue(&mut app, "Also say: two");
    type_text(&mut app.rt, "Also say: three");
    press(&mut app.rt, Key::Enter, Mods { ctrl: true, ..Mods::default() });
    assert!(wired(&app, "\"method\":\"turn/steer\""), "⌃Enter steers: {}", wire(&app));
    idle(&mut app);
    let log = wire(&app);
    let steers: Vec<&str> = log.lines().filter(|l| l.contains("\"method\":\"turn/steer\"")).collect();
    assert_eq!(steers.len(), 2, "{log}");
    assert!(steers[0].contains("Also say: two") && steers[1].contains("Also say: three"), "oldest first: {steers:?}");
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
