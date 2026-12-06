//! A card's answer goes out once: two Enters in one frame on a question or a permission answer it once and send no
//! prompt; an Enter inside the card's arrival dwell answers nothing and one past it answers, the keys line keyed
//! `card-keys-armed` only past it; the dwell starts again
//! when another window shows the card or the window comes back to the front; a press on a permission row
//! answers with its option and leaves the keys in the box; and two windows answering at once answer once. The recorded
//! `question` and `perm-bash` traces wait at their card until the CLI is sent the answer.

use ccm_ui::State;
use rune::{Key, Runtime};

use super::{ANSWER, HOSTED, PROMPT, enter, hosting, on_wire, past_dwell, queue_key};
use crate::support::{Seed, TestApp, click, focused, frames, type_text};

/// `trace`'s card waiting in `HOSTED`'s pane, its first prompt sent from the box.
fn at_card(seed: Seed, trace: &str) -> TestApp {
    let mut app = hosting(seed, trace);
    type_text(&mut app.rt, "Go on.");
    enter(&mut app.rt);
    app.until_host(HOSTED, ccm_domain::SessionState::AwaitingInput);
    app.pump_until("the card", |rt| rt.find("card-option-0").is_some());
    app
}

fn two_enters_in_one_frame(trace: &str) {
    let mut app = at_card(Seed::new(), trace);
    past_dwell(&mut app);
    queue_key(&mut app.rt, Key::Enter);
    queue_key(&mut app.rt, Key::Enter);
    app.rt.frame(0.0);
    app.until_host(HOSTED, ccm_domain::SessionState::Idle);
    assert_eq!(on_wire(&mut app, HOSTED, ANSWER), 1, "{trace}: answered once");
    assert_eq!(on_wire(&mut app, HOSTED, PROMPT), 1, "{trace}: the first prompt alone, no second from the box");
}

#[test]
fn two_enters_in_one_frame_answer_a_question_once_and_send_no_prompt() {
    two_enters_in_one_frame("claude-wire/question");
}

#[test]
fn two_enters_in_one_frame_answer_a_permission_once_and_send_no_prompt() {
    two_enters_in_one_frame("claude-wire/perm-bash");
}

#[test]
fn an_enter_400_ms_after_the_card_shows_answers_nothing_and_one_at_600_ms_answers() {
    let mut app = at_card(Seed::new(), "claude-wire/perm-bash");
    // Scripts wait on `card-keys-armed` before answering, so the key must follow the lock's own `ready`.
    let armed = |app: &TestApp| (app.rt.find("card-keys").is_some(), app.rt.find("card-keys-armed").is_some());
    app.advance_clock(400);
    app.rt.frame(0.0);
    assert_eq!(armed(&app), (true, false), "inside the dwell the keys line is `card-keys`");
    enter(&mut app.rt);
    assert_eq!((on_wire(&mut app, HOSTED, ANSWER), on_wire(&mut app, HOSTED, PROMPT)), (0, 1), "inside the dwell");
    app.advance_clock(200);
    app.rt.frame(0.0);
    assert_eq!(armed(&app), (false, true), "past the dwell the keys line is `card-keys-armed`");
    enter(&mut app.rt);
    app.until_host(HOSTED, ccm_domain::SessionState::Idle);
    assert_eq!((on_wire(&mut app, HOSTED, ANSWER), on_wire(&mut app, HOSTED, PROMPT)), (1, 1), "past it");
}

#[test]
fn a_press_on_a_permission_row_answers_with_its_option_and_leaves_the_box_focused() {
    let mut app = at_card(Seed::new(), "claude-wire/perm-bash");
    click(&mut app.rt, "card-option-1");
    assert_eq!(on_wire(&mut app, HOSTED, ANSWER), 0, "inside the dwell a press answers nothing");
    past_dwell(&mut app);
    click(&mut app.rt, "card-option-0");
    assert_eq!(focused(&app.rt).as_deref(), Some("composer"), "the press kept the keys in the box");
    app.until_host(HOSTED, ccm_domain::SessionState::Idle);
    assert_eq!(on_wire(&mut app, HOSTED, ANSWER), 1);
    assert!(app.wire(HOSTED).contains("\"behavior\":\"allow\""), "the first row allows: {}", app.wire(HOSTED));
}

#[test]
fn a_card_answered_in_one_window_is_refused_in_the_other() {
    let mut app = at_card(Seed::new(), "claude-wire/perm-bash");
    let (_, mut other) = app.second_window(Some(app.sid(HOSTED)));
    app.pump_with(&mut [&mut other], "the card in both windows", |_, o| o[0].find("card-option-0").is_some());
    crate::support::click(&mut other, "composer");
    frames(&mut [&mut app.rt, &mut other]);
    past_dwell(&mut app);
    other.frame(0.0);
    queue_key(&mut app.rt, Key::Enter);
    queue_key(&mut other, Key::Enter);
    press_queued(&mut other, "card-option-1");
    app.rt.frame(0.0);
    other.frame(0.0);
    frames(&mut [&mut app.rt, &mut other]);
    app.until_host(HOSTED, ccm_domain::SessionState::Idle);
    assert_eq!(on_wire(&mut app, HOSTED, ANSWER), 1, "one window's input, never both");
    assert_eq!(on_wire(&mut app, HOSTED, PROMPT), 1, "no prompt from either");
}

/// A press on `key` delivered without a frame, so it lands in the same frame as keys queued before it.
fn press_queued(rt: &mut Runtime<State>, key: &str) {
    let Some((x, y)) = rt.find(key) else { panic!("no {key}") };
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
}

/// Showing a card in another window, or bringing a window that shows it to the front, starts its dwell again for every
/// window: an Enter inside the new dwell answers nothing, one past it answers.
#[test]
fn a_card_shown_again_anywhere_restarts_its_dwell_in_every_window() {
    for again in ["another window shows it", "the window comes to the front"] {
        let mut app = at_card(Seed::new(), "claude-wire/perm-bash");
        past_dwell(&mut app);
        let other = if again == "another window shows it" {
            let (_, mut other) = app.second_window(Some(app.sid(HOSTED)));
            app.pump_with(&mut [&mut other], "the card in the other window", |_, others| others[0].find("card-option-0").is_some());
            Some(other)
        } else {
            app.rt.window_focus(false);
            app.rt.window_focus(true);
            app.rt.frame(0.0);
            None
        };
        app.rt.frame(0.0);
        enter(&mut app.rt);
        assert_eq!(on_wire(&mut app, HOSTED, ANSWER), 0, "{again}: the dwell started again");
        past_dwell(&mut app);
        enter(&mut app.rt);
        app.until_host(HOSTED, ccm_domain::SessionState::Idle);
        assert_eq!(on_wire(&mut app, HOSTED, ANSWER), 1, "{again}: past it, the Enter answers");
        drop(other);
    }
}
