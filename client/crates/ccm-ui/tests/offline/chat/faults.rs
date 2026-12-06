//! Faults a real CLI shows only by chance: a CLI that dies mid-turn says so (its exit under its words) and Retry sends
//! "continue"; a crash hands the prompts queued behind the turn back to the box; a rate limit's notice; and a running
//! turn's clock moving with the backend's while the test waits.

use super::{box_text, enter, queued_texts, sent};
use crate::support::{BEFORE_RESULT, Replay, Seed, click, elements, rect, rect_in, settle, type_text};
use ccm_domain::SessionState::{Idle, Running};

/// `turn-reply` dying with 134 (an abort) before its result: mid-turn. Not logged: behind `tee` its exit would wait on
/// stdin.
fn crashing() -> Replay {
    Replay::new("claude-wire/turn-reply").flags(&["--exit-code", "134", "--before", BEFORE_RESULT])
}

#[test]
fn a_crash_notices_detail_sits_under_its_words_beside_retry_which_sends_continue() {
    let mut app = sent(Seed::new(), crashing(), "Go on.", Running);
    app.pump_until("the crash's notice", |rt| elements(rt).has("notice-retry"));
    settle(&mut app.rt);
    let words = rect_in(&app.rt, "chat-notice", "words");
    let detail = rect_in(&app.rt, "chat-notice", "notice-detail");
    let retry = rect(&app.rt, "notice-retry");
    assert!(detail[1] >= words[1] && detail[1] + detail[3] <= words[1] + words[3] + 0.5, "the detail is in the words' column");
    let centre = |r: [f32; 4]| r[1] + r[3] / 2.0;
    assert!((centre(retry) - centre(words)).abs() <= 0.5, "Retry is centred beside both lines: {retry:?} by {words:?}");
    click(&mut app.rt, "notice-retry");
    let continued =
        |rt: &rune::Runtime<ccm_ui::State>| rt.state.chat().is_some_and(|c| c.live.prompts().iter().any(|p| p.text == "continue"));
    app.pump_until("Retry's continue", continued);
}

#[test]
fn a_cli_crash_hands_the_queued_prompts_to_the_box_and_says_so() {
    let play = Replay::new("claude-wire/turn-reply").hold("end", BEFORE_RESULT).flags(&["--exit-code", "134", "--before", BEFORE_RESULT]);
    let mut app = sent(Seed::new(), play, "Go on.", Running);
    app.hold("end");
    for text in ["Then the docs.", "Then the tests."] {
        type_text(&mut app.rt, text);
        enter(&mut app.rt);
    }
    app.pump_until("two queued", |rt| queued_texts(rt).len() == 2);
    let texts = queued_texts(&app.rt);
    app.release("end");
    app.pump_until("the prompts are back", |rt| !box_text(rt).is_empty());
    settle(&mut app.rt);
    assert_eq!(box_text(&app.rt), texts.join("\n\n"));
    assert!(elements(&app.rt).has("chat-notice"), "the crash's notice shows");
    assert!(queued_texts(&app.rt).is_empty(), "nothing is left in the tray");
}

#[test]
fn a_rate_limit_says_when_it_resets() {
    let mut app = sent(Seed::new(), Replay::new("claude-wire/errors-rate-limit"), "Go on.", Idle);
    app.pump_until("the notice", |rt| elements(rt).has("chat-notice"));
    let says = elements(&app.rt).texts_under("chat-notice").join(" ");
    // The backend's clock is past the reset the CLI named, so the notice says it has reset.
    assert!(says.contains("5-hour limit") && says.contains("Retry"), "{says}");
}

/// A held turn runs on while the test waits: the turn's clock moves with the backend's clock, which the pump moves with
/// Rune's, never Rune's alone, and no faster than the window's own frames (its activity mark animates while it runs).
#[test]
fn a_running_turns_clock_moves_with_the_backends_and_the_pump_never_runs_ahead() {
    let play = Replay::new("claude-wire/turn-reply").hold("end", BEFORE_RESULT);
    let mut app = sent(Seed::new(), play, "Go on.", Running);
    app.hold("end");
    let secs = |rt: &rune::Runtime<ccm_ui::State>| {
        super::text_of(rt, "activity-turn").and_then(|t| t.trim_end_matches('s').rsplit(' ').next()?.parse::<i64>().ok())
    };
    app.pump_until("the turn's clock", |rt| secs(rt).is_some());
    let (rune, backend, from) = (app.rt.clock, app.now_ms(), secs(&app.rt).unwrap_or_default());
    let checks = std::cell::Cell::new(0);
    app.pump_until("three seconds more", |rt| {
        checks.set(checks.get() + 1);
        secs(rt).is_some_and(|s| s >= from + 3)
    });
    let (ran, moved) = (app.rt.clock - rune, (app.now_ms() - backend) as f64 / 1_000.0);
    assert!((ran - moved).abs() < 0.01, "Rune's clock ran {ran} s, the backend's {moved} s");
    assert!(moved <= 4.0, "three seconds on the clock took {moved} s");
    assert!(checks.get() as f64 <= moved * 60.0 + 10.0, "at most a check a 60 fps frame: {} in {moved} s", checks.get());
    app.release("end");
    app.until_host(super::HOSTED, Idle);
}
