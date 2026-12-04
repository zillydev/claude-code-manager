//! The activity row on the virtual clock: the turn's clock moves a second at each 1 Hz wake (and a retry's countdown
//! with it), and the row is the same height empty, running, waiting on a card, counting down and ended, so the box
//! under it never moves.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_core::fake::hooks::STREAM;
use ccm_ui::State;
use ccm_ui::tokens::chat::{ACTIVITY_H, CLOCK_TICK};
use rune::Runtime;

use super::{scenario, text_of};
use super::{settled, show};
use crate::session_rows::ns;
use crate::support::{rect, runtime_on, settle, sid};
use crate::transcript::first_idle;

/// One second passes: the backend's clock moves on, and the window runs the frame its wake asked for.
fn a_second_passes(backend: &FakeBackend, rt: &mut Runtime<State>) {
    let Some(due) = rt.wake_deadline() else { panic!("a clock shows, so a wake is due") };
    assert!(due <= rt.clock + CLOCK_TICK.as_secs_f64() + 1e-6, "the wake is within a second: {due} from {}", rt.clock);
    backend.advance_clock(i64::try_from(CLOCK_TICK.as_millis()).unwrap_or(i64::MAX));
    rt.frame(due - rt.clock);
}

fn secs(clock: Option<String>) -> u64 {
    clock.and_then(|c| c.strip_suffix('s')?.parse().ok()).unwrap_or_else(|| panic!("a clock under a minute"))
}

#[test]
fn the_turn_clock_and_a_retry_countdown_move_a_second_at_each_wake() {
    let backend = scenario("activity-retry");
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(&ns(0xa01)));
    // Half a second in, so each whole second after it shows (the clocks round up).
    backend.advance_clock(500);
    settle(&mut rt);
    let turn = secs(text_of(&rt, "activity-turn"));
    let countdown = secs(text_of(&rt, "activity-countdown"));
    for n in 1..=3 {
        a_second_passes(&backend, &mut rt);
        assert_eq!(secs(text_of(&rt, "activity-turn")), turn + n, "the turn's clock, second {n}");
        assert_eq!(secs(text_of(&rt, "activity-countdown")), countdown - n, "the retry's countdown, second {n}");
    }
}

/// A row whose mark is still (Agy waiting on its card: no spinner to keep frames coming) wakes the window only for its
/// clock: at the next whole second, never at the next animation frame, and never not at all.
#[test]
fn a_clock_with_nothing_animating_wakes_the_window_at_the_next_whole_second() {
    let backend = scenario("permission-warning");
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(&ns(0x801)));
    super::past_dwell(&backend, &mut rt);
    rt.update(|_, tx| tx.blur());
    settle(&mut rt);
    assert!(text_of(&rt, "activity-turn").is_some(), "the row shows the turn's clock");
    let tick = CLOCK_TICK.as_secs_f64();
    // The first wake lands on the clock's next figure, wherever in a second the turn started.
    let Some(due) = rt.wake_deadline() else { panic!("a clock shows, so a wake is due") };
    let left = due - rt.clock;
    assert!(left > 0.0 && left <= tick + 1e-6, "{left}s away");
    backend.advance_clock((left * 1000.0).round() as i64);
    rt.frame(left);
    // The figure's change may animate for a few frames; once that ends, only the clock's wake is left.
    for _ in 0..120 {
        let Some(due) = rt.wake_deadline() else { panic!("the clock still shows, so the next wake is due") };
        if due - rt.clock > tick / 4.0 {
            break;
        }
        let dt = due - rt.clock;
        backend.advance_clock((dt * 1000.0).round() as i64);
        rt.frame(dt);
    }
    let Some(due) = rt.wake_deadline() else { panic!("the clock still shows, so the next wake is due") };
    let left = due - rt.clock;
    assert!(left > tick / 4.0 && left <= tick + 0.01, "the wake is the clock's, within its second, not {left}s away");
}

#[test]
fn the_row_keeps_its_height_empty_running_waiting_counting_down_and_ended() {
    let height = |rt: &Runtime<State>| rect(rt, "activity")[3];
    let cases: [(&str, Option<u32>); 4] =
        [("idle", None), ("claude-streaming", Some(0x201)), ("permission-warning", Some(0x801)), ("activity-retry", Some(0xa01))];
    for (name, session) in cases {
        let backend = scenario(name);
        let mut rt = runtime_on(Arc::clone(&backend));
        let id = session.map_or_else(|| sid(first_idle()), |n| sid(&ns(n)));
        show(&mut rt, &id);
        settle(&mut rt);
        assert!((height(&rt) - ACTIVITY_H).abs() < 0.01, "{name}: {} high", height(&rt));
        if name == "claude-streaming" {
            let box_top = rect(&rt, "composer-box")[1];
            backend.hooks().release(&id, &format!("{STREAM}-2"));
            settled(&backend, &mut rt, &id);
            settle(&mut rt);
            assert!(rt.state.chat().is_some_and(|c| !c.busy()), "the turn ended");
            assert!(rt.find("activity-ended").is_some() && rt.find("activity-line").is_none(), "its end line keys itself so");
            assert!((height(&rt) - ACTIVITY_H).abs() < 0.01, "ended: {} high", height(&rt));
            assert!((rect(&rt, "composer-box")[1] - box_top).abs() < 0.5, "the box stayed where it was");
        }
    }
}
