//! Races the box wins only by its order: a Stop while the host starts keeps the draft and hands the prompt back ahead of
//! it; ⌃↩ with text queues it and interrupts the reply so it runs, also before the CLI says its turn runs; and a command
//! the CLI does not list is refused until Send anyway. The recorded `queue-send-now` trace expects the queued prompt and
//! then the interrupt, in that order.

use ccm_domain::SessionState::{Idle, Running};
use rune::{Key, Mods};

use super::{HOSTED, PROMPT, box_text, enter, on_its_way, on_wire, sent, show};
use crate::support::{INTERRUPT, Replay, Seed, click, escape, press, settle, type_text};

const QUEUE: &str = "claude-wire/queue-send-now";
/// The first prompt `queue-send-now` recorded, and the one it sent now.
const FIRST: &str = "Without using any tool, write the numbers from one";
const NOW: &str = "Reply with exactly: sent-now";

#[test]
fn a_stop_while_the_host_starts_keeps_the_draft_and_hands_the_prompt_back_ahead_of_it() {
    // Held before it answers `initialize`: the host is still starting and has taken no prompt.
    let play = Replay::new("claude-wire/turn-reply").hold("start", "\"commands\":[").logged();
    let mut app = Seed::new().replay(HOSTED, play).start();
    show(&mut app, HOSTED);
    type_text(&mut app.rt, "Start the work.");
    enter(&mut app.rt);
    app.hold("start");
    app.rt.frame(0.0);
    type_text(&mut app.rt, "and then this");
    escape(&mut app.rt);
    assert_eq!(box_text(&app.rt), "and then this", "the Stop leaves the draft alone");
    app.release("start");
    app.pump_until("the prompt back", |rt| box_text(rt).starts_with("Start the work."));
    settle(&mut app.rt);
    assert_eq!(box_text(&app.rt), "Start the work.\n\nand then this", "the prompt back, ahead of the draft");
}

#[test]
fn ctrl_enter_with_text_while_a_turn_runs_queues_it_and_sends_it_now() {
    let mut app = sent(Seed::new(), Replay::new(QUEUE).logged(), FIRST, Running);
    type_text(&mut app.rt, NOW);
    press(&mut app.rt, Key::Enter, Mods { ctrl: true, ..Mods::default() });
    let stopped = ccm_core::timing::poll_until(crate::test_app::NEVER, || app.wire(HOSTED).contains(INTERRUPT));
    assert!(stopped, "⌃↩ sends it now: {}", app.wire(HOSTED));
    assert_eq!(on_wire(&mut app, HOSTED, PROMPT), 2, "the first prompt and the one sent now");
}

#[test]
fn ctrl_enter_before_the_cli_says_its_turn_runs_still_sends_it_now() {
    let mut app = on_its_way(QUEUE, FIRST);
    type_text(&mut app.rt, NOW);
    press(&mut app.rt, Key::Enter, Mods { ctrl: true, ..Mods::default() });
    app.release("running");
    let stopped = ccm_core::timing::poll_until(crate::test_app::NEVER, || app.wire(HOSTED).contains(INTERRUPT));
    assert!(stopped, "⌃↩ on the turn on its way sends it now: {}", app.wire(HOSTED));
}

/// A turn on the session's own host, so it knows the commands that CLI listed; a word it does not list is refused.
#[test]
fn a_command_claude_does_not_list_goes_out_by_send_anyway() {
    let mut app = sent(Seed::new(), Replay::new("claude-wire/turn-reply").logged(), "Go on.", Idle);
    app.pump_until("the commands its CLI listed", |rt| rt.state.chat().is_some_and(|c| c.own_info));
    type_text(&mut app.rt, "/frobnicate now");
    assert!(app.rt.state.chat.slash.is_none(), "the caret left the command word, so the menu closed");
    enter(&mut app.rt);
    app.pump_until("the refusal", |rt| rt.find("line-send-anyway").is_some());
    assert_eq!(on_wire(&mut app, HOSTED, "/frobnicate now"), 0, "refused first");
    click(&mut app.rt, "line-send-anyway");
    let anyway = ccm_core::timing::poll_until(crate::test_app::NEVER, || app.wire(HOSTED).contains("/frobnicate now"));
    assert!(anyway, "sent anyway: {}", app.wire(HOSTED));
}
