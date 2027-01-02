//! Races the box wins only by its order: a Stop while the host starts keeps the draft and hands the prompt back ahead of
//! it; a new session's first prompt its CLI never took goes back to its folder's draft once the session is left and
//! the failure known (also when the start screen's snapshot lands after the send), with the draft typed behind it,
//! along with what was stashed there, while a draft behind a turn the CLI took stays the session's; ⌃↩ with text interrupts the reply and holds the
//! prompt for after it, also before the CLI says its turn runs; and a command the CLI does not list is refused until
//! Send anyway.

use ccm_core::Command;
use ccm_domain::SessionId;
use ccm_domain::SessionState::{Idle, Running};
use ccm_domain::backend::chat::{ChatCommand, HostPhase, RunState};
use ccm_domain::backend::composer::{ComposerCommand, folder_key, session_key};
use ccm_ui::chat::button::Role;
use rune::{Key, Mods, TextEdit};

use super::{HOSTED, PROMPT, box_text, enter, on_its_way, on_wire, queue_key, sent, show};
use crate::support::{BEFORE_RESULT, INTERRUPT, Replay, Seed, TestApp, click, cmd, elements, escape, press, settle, type_text};

const QUEUE: &str = "claude-wire/queue-send-now";
/// The first prompt `queue-send-now` recorded, and the one it sent now.
const FIRST: &str = "Without using any tool, write the numbers from one";
const NOW: &str = "Reply with exactly: sent-now";

#[test]
fn a_stop_while_the_host_starts_keeps_the_draft_and_hands_the_prompt_back_ahead_of_it() {
    // Held before it answers `initialize`: the host is still starting and has taken no prompt.
    let play = Replay::new("claude-wire/turn-reply").hold("start", "\"commands\":[");
    let mut app = Seed::new().replay(HOSTED, play).start();
    show(&mut app, HOSTED);
    type_text(&mut app.rt, "Start the work.");
    enter(&mut app.rt);
    app.hold("start");
    app.rt.frame(0.0);
    type_text(&mut app.rt, "and then this");
    escape(&mut app.rt);
    assert_eq!(box_text(&app.rt), "and then this", "the Stop leaves the draft alone");
    handed_back(&mut app, "Start the work.\n\nand then this");
}

/// Lets the CLI at hold `start` go once the Stop is in its host: the prompt is back in the box, which holds `want`.
fn handed_back(app: &mut TestApp, want: &str) {
    // The Stop waits in the backend's job queue while the CLI's answers reach the host directly: released first, they
    // make it ready, it writes the prompt as a turn, and the Stop interrupts that turn instead of handing it back.
    app.barrier(HOSTED);
    app.release("start");
    app.pump_until("the prompt back", |rt| box_text(rt).starts_with("Start the work."));
    settle(&mut app.rt);
    assert_eq!(box_text(&app.rt), want, "the prompt back, ahead of any draft");
    assert!(!app.wire(HOSTED).contains("Start the work."), "the CLI never got it");
}

#[test]
fn an_escape_before_the_window_hears_of_the_host_still_stops_the_send() {
    let play = Replay::new("claude-wire/turn-reply").hold("start", COMMANDS);
    let mut app = Seed::new().replay(HOSTED, play).start();
    show(&mut app, HOSTED);
    app.rt.state.shared().hold_events_for_test(true);
    type_text(&mut app.rt, "Start the work.");
    enter(&mut app.rt);
    app.hold("start");
    escape(&mut app.rt);
    app.rt.state.shared().hold_events_for_test(false);
    handed_back(&mut app, "Start the work.");
}

/// `HOSTED` clicked and "Start the work." sent from its box while its transcript is still opening, no backend event
/// folded: the send waits in the app.
fn sent_while_opening() -> TestApp {
    let mut app = Seed::new().replay(HOSTED, Replay::new("claude-wire/turn-reply")).start();
    app.rt.state.shared().hold_events_for_test(true);
    let row = app.row(HOSTED);
    click(&mut app.rt, &row);
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Start the work.");
    enter(&mut app.rt);
    assert_eq!(held(&app), 1, "the send waits for the transcript");
    app
}

/// How many of `HOSTED`'s prompts wait in the app.
fn held(app: &TestApp) -> usize {
    app.rt.state.shared().chat_now(&app.sid(HOSTED)).map_or(0, |c| c.held.len())
}

/// The prompt is back in the box while its transcript is still opening, and once that opens no host was ever asked for.
fn taken_back_unsent(app: &mut TestApp) {
    settle(&mut app.rt);
    assert_eq!((box_text(&app.rt).as_str(), held(app)), ("Start the work.", 0), "back before anything was sent");
    app.rt.state.shared().hold_events_for_test(false);
    app.until_shown(&app.sid(HOSTED));
    // The backend takes commands in order, so once this draft is on disk it has taken any send too.
    let marker = ComposerCommand::SetDraft { key: "barrier".into(), text: "past any send".into(), attachments: Vec::new() };
    app.rt.state.shared().compose_for_test(marker);
    let file = app.config.path().join("composer.json");
    let written = || std::fs::read_to_string(&file).is_ok_and(|t| t.contains("past any send"));
    assert!(ccm_core::timing::poll_until(crate::test_app::NEVER, written));
    app.quiet();
    let phase = app.rt.state.session().chat().map(|c| c.phase);
    assert_eq!((phase, app.wire(HOSTED).as_str()), (Some(HostPhase::None), ""), "no host started");
    assert_eq!(box_text(&app.rt), "Start the work.", "in the box once");
}

#[test]
fn an_escape_while_a_send_waits_for_the_transcript_takes_it_back_unsent() {
    let mut app = sent_while_opening();
    escape(&mut app.rt);
    taken_back_unsent(&mut app);
}

#[test]
fn two_escapes_while_a_send_waits_for_the_transcript_take_it_back_once() {
    let mut app = sent_while_opening();
    queue_key(&mut app.rt, Key::Escape);
    queue_key(&mut app.rt, Key::Escape);
    app.rt.frame(0.0);
    taken_back_unsent(&mut app);
}

#[test]
fn a_stop_with_a_turn_running_goes_to_it_at_once_and_leaves_a_held_send_waiting() {
    let play = Replay::new("claude-wire/turn-reply").hold("end", BEFORE_RESULT);
    let mut app = Seed::new().replay(HOSTED, play).start();
    let id = app.sid(HOSTED);
    let open = id.clone();
    app.rt.update(move |s, _| {
        let s = s.session_mut();
        s.select(&open);
        s.chat.draft = TextEdit::new("Start the work.");
        assert!(s.submit(false).is_some(), "sent");
    });
    assert_eq!(held(&app), 1, "the send waits for the transcript");
    app.send(HOSTED, "Go on.");
    app.hold("end");
    // Folded with no frame, so the transcript's answer stays unread and the send held.
    let shared = std::sync::Arc::clone(app.rt.state.shared());
    let running = ccm_core::timing::poll_until(crate::test_app::NEVER, || {
        shared.absorb_checking(None);
        shared.chat_now(&id).is_some_and(|c| c.run == RunState::Running)
    });
    assert!(running, "the turn sent elsewhere runs");
    app.rt.update(|s, _| s.session_mut().press_chat_button(Role::Stop));
    let stopped = ccm_core::timing::poll_until(crate::test_app::NEVER, || app.wire(HOSTED).contains(INTERRUPT));
    assert!(stopped, "the Stop reached the running turn");
    assert_eq!((held(&app), app.wire(HOSTED).contains("Start the work.")), (1, false), "the held send waits on");
}

/// What a Claude CLI prints answering `initialize`.
const COMMANDS: &str = "\"commands\":[";

/// A new Claude session in `HOSTED`'s folder, on its start screen with the caret in its box and its chat fold from the
/// snapshot the showing asked for (answered apart from the screen, so later under load): its id and folder.
fn started(app: &mut TestApp) -> (SessionId, String) {
    let cwd = app.listed(HOSTED).cwd.unwrap_or_default();
    app.rt.update(|s, _| s.session_mut().new_session(&cwd));
    app.pump_until("the start screen", |rt| elements(rt).has("start-title"));
    let fresh = app.rt.state.session().active_id().cloned().unwrap_or_else(|| panic!("no new session"));
    let id = fresh.clone();
    app.pump_until("the start screen's snapshot", move |rt| rt.state.session().data().chat_of(&id).is_some());
    click(&mut app.rt, "composer");
    (fresh, cwd)
}

/// The drafts stored under `fresh`'s folder and under `fresh`.
fn drafts(app: &TestApp, fresh: &SessionId, cwd: &str) -> (String, String) {
    let doc = app.rt.state.shared().composer_doc();
    (doc.draft(&folder_key(cwd)).to_owned(), doc.draft(&session_key(fresh)).to_owned())
}

/// Every Claude CLI exits before it answers `initialize`: a new session's host dies at its start, its prompt untaken.
fn cli_never_takes_a_prompt() -> TestApp {
    Seed::new().replay_any(Replay::new("claude-wire/turn-reply").flags(&["--exit-code", "1", "--before", COMMANDS])).start()
}

/// Leaves `fresh` once its failed first prompt is back in the box: the drafts under its folder and under it.
fn left_after_the_prompt_came_back(app: &mut TestApp, fresh: &SessionId, cwd: &str) -> (String, String) {
    app.pump_until("the prompt back", |rt| box_text(rt) == "Start the work.");
    show(app, HOSTED);
    settle(&mut app.rt);
    drafts(app, fresh, cwd)
}

#[test]
fn a_new_sessions_first_prompt_its_cli_failed_to_take_goes_back_to_its_folders_draft_when_left() {
    let mut app = cli_never_takes_a_prompt();
    let (fresh, cwd) = started(&mut app);
    type_text(&mut app.rt, "Start the work.");
    enter(&mut app.rt);
    let parked = left_after_the_prompt_came_back(&mut app, &fresh, &cwd);
    assert_eq!(parked, ("Start the work.".into(), String::new()), "the next new session in the folder finds it");
}

#[test]
fn a_failed_start_with_an_empty_draft_still_hands_its_stashes_to_its_folder() {
    let mut app = cli_never_takes_a_prompt();
    let (fresh, cwd) = started(&mut app);
    type_text(&mut app.rt, "Start the work.");
    enter(&mut app.rt);
    app.pump_until("the prompt back", |rt| box_text(rt) == "Start the work.");
    cmd(&mut app.rt, 's');
    settle(&mut app.rt);
    assert_eq!(box_text(&app.rt), "", "stashed, the box is empty");
    show(&mut app, HOSTED);
    settle(&mut app.rt);
    let doc = app.rt.state.shared().composer_doc();
    let texts = |key: &str| doc.stashes(key).iter().map(|e| e.text.clone()).collect::<Vec<_>>();
    assert_eq!(texts(&folder_key(&cwd)), ["Start the work."], "the next new session in the folder finds the stash");
    assert!(texts(&session_key(&fresh)).is_empty(), "nothing is left under a session that never existed");
}

#[test]
fn a_start_screen_snapshot_landing_after_the_first_send_leaves_the_prompt_the_folders() {
    // A send within the start screen's snapshot round trip: an empty snapshot like it (asked before the send, so made
    // before any host) folds after the send drew its prompt taken, which only the host can confirm.
    let mut app = cli_never_takes_a_prompt();
    let (fresh, cwd) = started(&mut app);
    type_text(&mut app.rt, "Start the work.");
    app.rt.state.shared().hold_events_for_test(true);
    let window = app.rt.state.key().to_string();
    app.backend.send(Command::Chat { session: fresh.clone(), window, command: ChatCommand::Snapshot });
    enter(&mut app.rt);
    app.rt.state.shared().hold_events_for_test(false);
    let parked = left_after_the_prompt_came_back(&mut app, &fresh, &cwd);
    assert_eq!(parked, ("Start the work.".into(), String::new()), "the late snapshot leaves the prompt the folder's");
}

#[test]
fn a_new_sessions_first_prompt_failing_after_it_was_left_goes_back_to_its_folder_with_the_draft_behind_it() {
    // Every Claude CLI waits before it answers `initialize`, then exits: first the start screen's probe, then the host.
    let play = Replay::new("claude-wire/turn-reply").hold("start", COMMANDS).flags(&["--exit-code", "1", "--before", COMMANDS]);
    let mut app = Seed::new().replay_any(play).start();
    let (fresh, cwd) = started(&mut app);
    app.hold("start");
    app.release("start");
    type_text(&mut app.rt, "Start the work.");
    enter(&mut app.rt);
    app.hold("start");
    type_text(&mut app.rt, "and then this");
    show(&mut app, HOSTED);
    settle(&mut app.rt);
    assert_eq!(drafts(&app, &fresh, &cwd), (String::new(), "and then this".into()), "left while starting, nothing is parked yet");
    app.release("start");
    app.pump_until("the prompt parked", |rt| !rt.state.shared().composer_doc().draft(&folder_key(&cwd)).is_empty());
    let parked = ("Start the work.\n\nand then this".into(), String::new());
    assert_eq!(drafts(&app, &fresh, &cwd), parked, "the failed start's prompt, then the draft typed behind it");
}

#[test]
fn a_draft_typed_behind_a_new_sessions_first_turn_stays_with_the_session_when_left() {
    // Held before its result: the CLI took the prompt, so the session is its own though no list shows it yet.
    let mut app = Seed::new().replay_any(Replay::new("claude-wire/turn-reply").hold("end", BEFORE_RESULT)).start();
    let (fresh, cwd) = started(&mut app);
    type_text(&mut app.rt, "Start the work.");
    enter(&mut app.rt);
    app.hold("end");
    app.pump_until("the turn running", |rt| rt.state.session().chat().is_some_and(|c| c.run == RunState::Running));
    type_text(&mut app.rt, "and then this");
    show(&mut app, HOSTED);
    settle(&mut app.rt);
    assert_eq!(drafts(&app, &fresh, &cwd), (String::new(), "and then this".into()), "no other session in the folder gets it");
}

/// Interrupt & send: ⌃Enter with text stops the running turn at once and holds the prompt until the stopped turn
/// ends, so it never lands in Claude's queue ahead of the stop.
#[test]
fn ctrl_enter_with_text_while_a_turn_runs_interrupts_it_and_holds_the_prompt_for_after() {
    let mut app = sent(Seed::new(), Replay::new(QUEUE), FIRST, Running);
    type_text(&mut app.rt, NOW);
    press(&mut app.rt, Key::Enter, Mods { ctrl: true, ..Mods::default() });
    let stopped = ccm_core::timing::poll_until(crate::test_app::NEVER, || app.wire(HOSTED).contains(INTERRUPT));
    assert!(stopped, "⌃↩ stops the turn: {}", app.wire(HOSTED));
    assert_eq!(on_wire(&mut app, HOSTED, PROMPT), 1, "the prompt waits for the stopped turn's end: {}", app.wire(HOSTED));
    let rows = app.rt.state.session().chat_queued();
    assert_eq!((rows.len(), rows.first().map(|r| r.sending)), (1, Some(true)), "on its way, not offered back: {rows:?}");
}

#[test]
fn ctrl_enter_before_the_cli_says_its_turn_runs_still_sends_it_now() {
    let mut app = on_its_way(QUEUE, FIRST);
    type_text(&mut app.rt, NOW);
    press(&mut app.rt, Key::Enter, Mods { ctrl: true, ..Mods::default() });
    app.release("running");
    let stopped = ccm_core::timing::poll_until(crate::test_app::NEVER, || app.wire(HOSTED).contains(INTERRUPT));
    assert!(stopped, "⌃↩ on the turn on its way stops it: {}", app.wire(HOSTED));
}

/// A turn on the session's own host, so it knows the commands that CLI listed; a word it does not list is refused.
#[test]
fn a_command_claude_does_not_list_goes_out_by_send_anyway() {
    let mut app = sent(Seed::new(), Replay::new("claude-wire/turn-reply"), "Go on.", Idle);
    app.pump_until("the commands its CLI listed", |rt| rt.state.session().chat().is_some_and(|c| c.own_info));
    type_text(&mut app.rt, "/frobnicate now");
    assert!(app.rt.state.session().chat.slash.is_none(), "the caret left the command word, so the menu closed");
    enter(&mut app.rt);
    app.pump_until("the refusal", |rt| rt.find("line-send-anyway").is_some());
    assert_eq!(on_wire(&mut app, HOSTED, "/frobnicate now"), 0, "refused first");
    click(&mut app.rt, "line-send-anyway");
    let anyway = ccm_core::timing::poll_until(crate::test_app::NEVER, || app.wire(HOSTED).contains("/frobnicate now"));
    assert!(anyway, "sent anyway: {}", app.wire(HOSTED));
}
