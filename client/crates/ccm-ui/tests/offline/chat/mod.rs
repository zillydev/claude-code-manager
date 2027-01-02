//! The chat pane over hosts `ccm-replay` plays from recorded CLI traces, for what the UI does that a live CLI run
//! cannot be made to show on demand or does not exercise: the card races and dwell (in one window and across two); a prompt sent from a second
//! window; the faults (a crash, a rate limit, a retry, the turn's clock); the races (a Stop while the host starts, Send now, a quit
//! or a crash with prompts queued); the stop keys between turns while background work runs; drafts handed back beside
//! a second window; the queue tray's withdraw focus; images into a prompt; and the hand-over from live rows to the
//! session file. Sending, streaming, stopping and resuming a real CLI are `make test-client-live`'s. Each host's stdin
//! is logged, so a case counts what the CLI was sent: its answers and its prompts.

mod agy_steer;
mod agy_waiting;
pub(crate) mod cards;
pub mod codex;
pub mod codex_answers;
pub mod codex_ask;
pub mod codex_queue;
pub mod codex_secret;
mod deny_words;
mod draft_images;
mod elsewhere;
pub mod external_effort;
mod faults;
mod handover;
pub mod images;
mod keys;
pub mod model_chip;
mod model_panel;
mod model_search;
pub mod opencode;
mod queue;
mod races;
mod restart;
mod returned_images;
mod returns;
mod start_panel;
pub mod start_tabs;
mod stash;
mod stash_restore;
pub mod tasks;
mod up_recall;

use ccm_domain::SessionState;
use ccm_domain::backend::chat::RunState;
use ccm_domain::machines::focus::escape::TurnActivity;
use ccm_ui::WindowShell;
use rune::{Key, KeyEvent, Mods, Runtime};

use crate::support::{BEFORE_RUNNING, Replay, Seed, TestApp, click, press, settle, type_text};

/// The session the cases host.
pub const HOSTED: &str = "inbox/dark";

/// What a card's answer and a prompt are on a Claude CLI's stdin.
pub const ANSWER: &str = "\"type\":\"control_response\"";
pub const PROMPT: &str = "\"type\":\"user\"";

/// `seed` with `HOSTED`'s host playing `trace`, shown with the caret in its box.
pub fn hosting(seed: Seed, trace: &str) -> TestApp {
    let mut app = seed.replay(HOSTED, Replay::new(trace)).start();
    show(&mut app, HOSTED);
    app
}

/// `seed` with `HOSTED`'s host playing `play`, shown, `text` sent from its box, and frames until its host is `state` in
/// the list and in the box.
pub fn sent(seed: Seed, play: Replay, text: &str, state: SessionState) -> TestApp {
    let mut app = seed.replay(HOSTED, play).start();
    show(&mut app, HOSTED);
    type_text(&mut app.rt, text);
    enter(&mut app.rt);
    app.until_host(HOSTED, state);
    let turn = match state {
        SessionState::Running => TurnActivity::Running,
        SessionState::AwaitingInput => TurnActivity::AwaitingInput,
        _ => TurnActivity::Idle,
    };
    app.pump_until(&format!("the box to see the turn {turn:?}"), |rt| rt.state.session().turn() == turn);
    app
}

/// `HOSTED`'s host playing `trace` held before its CLI says its first turn runs (hold `running`), `text` sent:
/// the CLI has the prompt and the box's run is still idle, the turn on its way.
pub fn on_its_way(trace: &str, text: &str) -> TestApp {
    let mut app = Seed::new().replay(HOSTED, Replay::new(trace).hold("running", BEFORE_RUNNING)).start();
    show(&mut app, HOSTED);
    type_text(&mut app.rt, text);
    enter(&mut app.rt);
    app.hold("running");
    app.rt.frame(0.0);
    assert_eq!(app.rt.state.session().chat().map(|c| c.run), Some(RunState::Idle), "the box has not heard the turn run");
    app
}

/// How many of `what` fixture `name`'s CLI was sent, once everything sent before now is on its wire.
pub fn on_wire(app: &mut TestApp, name: &str, what: &str) -> usize {
    app.barrier(name);
    app.wire(name).matches(what).count()
}

/// The text of the element keyed `key`, as drawn now.
pub fn text_of(rt: &Runtime<WindowShell>, key: &str) -> Option<String> {
    rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key) && !e.exiting).and_then(|e| e.text)
}

/// The texts of the prompts queued behind the shown session's turn, oldest first.
pub fn queued_texts(rt: &Runtime<WindowShell>) -> Vec<String> {
    rt.state.session().chat().map(|c| c.queued().map(|p| p.text.clone()).collect()).unwrap_or_default()
}

/// `n` prompts queued behind `HOSTED`'s turn, in the box and in its host, which writes each one it holds ahead of its
/// CLI (`pending.json`); their texts. The box draws a row as it sends, so only then does a crash or quit released
/// after this find every one in the host, never a send that reaches it later and starts the next host.
pub fn queued_in_host(app: &mut TestApp, n: usize) -> Vec<String> {
    app.pump_until(&format!("{n} queued"), |rt| queued_texts(rt).len() == n);
    let texts = queued_texts(&app.rt);
    let (store, id) = (ccm_core::persist::PendingStore::new(app.config.pending_json()), app.sid(HOSTED));
    let held = || store.read().unwrap_or_default().get(&id).map(|p| p.iter().map(|(_, t)| t.clone()).collect::<Vec<_>>());
    assert!(ccm_core::timing::poll_until(crate::test_app::NEVER, || held().as_ref() == Some(&texts)), "held by the host: {:?}", held());
    texts
}

/// Shows fixture `name` and puts the caret in its box.
pub fn show(app: &mut TestApp, name: &str) {
    crate::transcript::open(app, name);
    click(&mut app.rt, "composer");
    settle(&mut app.rt);
}

pub fn box_text(rt: &Runtime<WindowShell>) -> String {
    rt.state.session().chat.draft.text.clone()
}

pub fn enter(rt: &mut Runtime<WindowShell>) {
    press(rt, Key::Enter, Mods::default());
}

/// ⌘Enter: queue behind the running turn.
pub fn queue(rt: &mut Runtime<WindowShell>) {
    press(rt, Key::Enter, Mods { cmd: true, ..Mods::default() });
}

/// A key as Rune delivers it, without running a frame: several in a row land in one frame.
pub fn queue_key(rt: &mut Runtime<WindowShell>, key: Key) {
    rt.key(KeyEvent { key, mods: Mods::default() });
}

/// What `on_quit` does before the backend stops (`on_quit` itself also arms Rune's exit deadline, which outside a
/// headless run would end this test binary).
pub fn quit(rt: &mut Runtime<WindowShell>) {
    rt.update(|s, _| {
        s.session_mut().chat_closing();
        s.shutdown();
    });
}

/// Past the card's arrival dwell on the backend's clock.
pub fn past_dwell(app: &mut TestApp) {
    app.advance_clock(i64::try_from(ccm_domain::machines::request::ARRIVAL_DWELL_MS + 1).unwrap_or(i64::MAX));
    app.rt.frame(0.0);
}

/// The next run of the app over what `app`'s run left in the Manager's folder: its settings, meta, drafts, stashes with
/// their images, and the prompts it handed back or left pending.
pub fn next_run(app: &TestApp, seed: Seed) -> Seed {
    let from = app.config.clone();
    seed.files(move |to, _| {
        for (src, dst) in [
            (from.config_json(), to.config_json()),
            (from.meta_json(), to.meta_json()),
            (from.composer_json(), to.composer_json()),
            (from.returned_json(), to.returned_json()),
            (from.pending_json(), to.pending_json()),
        ] {
            if src.is_file() {
                std::fs::copy(&src, &dst).unwrap_or_else(|e| panic!("{}: {e}", src.display()));
            }
        }
        let (blobs, dst) = (from.stash_attachments_dir(), to.stash_attachments_dir());
        for blob in std::fs::read_dir(&blobs).into_iter().flatten().flatten() {
            std::fs::create_dir_all(&dst).unwrap_or_else(|e| panic!("{}: {e}", dst.display()));
            std::fs::copy(blob.path(), dst.join(blob.file_name())).unwrap_or_else(|e| panic!("{}: {e}", blob.path().display()));
        }
    })
}
