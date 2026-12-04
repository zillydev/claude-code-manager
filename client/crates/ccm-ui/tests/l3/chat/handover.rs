//! Live to settled without drift: when the file takes over from the live tail, the first row on screen keeps its top and the rows their
//! height within 0.5 pt on every frame, following the bottom or scrolled up, for a reply streaming into the last turn and for a new turn's
//! live prompt and reply, and for a local command's printed output joining its command's row.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_core::fake::hooks::{SETTLE, STREAM};
use ccm_domain::SessionId;
use ccm_ui::State;
use ccm_ui::tokens::MIN_WINDOW;
use rune::Runtime;

use super::{enter, hosted, parked, settled, show};
use crate::support::{runtime_with, settle, type_text};
use crate::transcript::{FRAME, at_bottom, drawn_rows, viewport, wheel};

/// The first row drawn in the viewport and its top.
fn first_on_screen(rt: &Runtime<State>) -> (String, f32) {
    let top = viewport(rt)[1];
    let Some((key, rect)) = drawn_rows(rt).into_iter().find(|(_, r)| r[1] + r[3] > top + 0.5) else { panic!("no row on screen") };
    (key, rect[1])
}

/// Releases the held `SETTLE` and checks every frame of the hand-over keeps the first row on screen where it was.
fn holds_through_the_hand_over(backend: &FakeBackend, rt: &mut Runtime<State>, id: &SessionId, case: &str) {
    let (key, top) = first_on_screen(rt);
    let content = |rt: &Runtime<State>| rt.state.transcript_view().scroll.content_h();
    let Some(live_h) = content(rt) else { panic!("{case}: rows laid out") };
    backend.hooks().release(id, SETTLE);
    settled(backend, rt, id);
    for frame in 0..=240 {
        let now = drawn_rows(rt).into_iter().find(|(k, _)| *k == key).map(|(_, r)| r[1]);
        assert!(now.is_some_and(|y| (y - top).abs() <= 0.5), "{case}, frame {frame}: {key} moved from {top} to {now:?}");
        // The settled rows take the live ones' height, so nothing below the first row moves either.
        let h = content(rt);
        assert!(h.is_some_and(|h| (h - live_h).abs() <= 0.5), "{case}, frame {frame}: the rows went from {live_h} to {h:?} high");
        if !rt.frame(FRAME) {
            break;
        }
    }
    assert!(rt.state.transcript_view().live_rows().is_empty(), "{case}: the file holds it all");
}

#[test]
fn a_reply_streaming_into_the_last_turn_hands_over_in_place_at_the_bottom_and_scrolled_up() {
    for scrolled_up in [false, true] {
        let case = if scrolled_up { "scrolled up" } else { "at the bottom" };
        let Some(backend) = FakeBackend::scenario("claude-streaming").map(Arc::new) else { panic!("no scenario") };
        let mut rt = runtime_with(Arc::clone(&backend), MIN_WINDOW, true);
        let id = hosted(&rt);
        show(&mut rt, &id);
        backend.hooks().hold(&id, SETTLE);
        backend.hooks().release(&id, &format!("{STREAM}-2"));
        parked(&backend, &mut rt, &id, SETTLE);
        settle(&mut rt);
        if scrolled_up {
            wheel(&mut rt, 90.0);
            assert!(!at_bottom(&rt), "the reader left the bottom");
        } else {
            assert!(at_bottom(&rt), "the view follows the reply");
        }
        holds_through_the_hand_over(&backend, &mut rt, &id, case);
    }
}

#[test]
fn a_new_turns_live_prompt_and_reply_hand_over_in_place_at_the_bottom_and_scrolled_up() {
    for scrolled_up in [false, true] {
        let case = if scrolled_up { "scrolled up" } else { "at the bottom" };
        let backend = Arc::new(FakeBackend::new());
        let mut rt = runtime_with(Arc::clone(&backend), MIN_WINDOW, true);
        let id = crate::support::sid(crate::transcript::first_idle());
        show(&mut rt, &id);
        // The echo is one block, so the live reply is whole by the time its line is written.
        backend.hooks().hold(&id, SETTLE);
        type_text(&mut rt, "One more question.");
        enter(&mut rt);
        parked(&backend, &mut rt, &id, SETTLE);
        settle(&mut rt);
        assert!(!rt.state.transcript_view().live_rows().is_empty(), "{case}: the turn draws live");
        if scrolled_up {
            wheel(&mut rt, 160.0);
            assert!(!at_bottom(&rt), "the reader left the bottom");
        }
        holds_through_the_hand_over(&backend, &mut rt, &id, case);
    }
}

#[test]
fn a_local_commands_output_hands_over_in_place_at_the_bottom_and_scrolled_up() {
    use ccm_core::fake::{Beat, DriverScript, Reply};
    for scrolled_up in [false, true] {
        let case = if scrolled_up { "scrolled up" } else { "at the bottom" };
        let mut d = crate::support::data("slash-output");
        let id = crate::support::sid(&crate::session_rows::ns(0xc02));
        // Long enough that the pane scrolls with it.
        let lines: Vec<String> = (1..=30).map(|n| format!("  Part {n}: {n}.0k tokens")).collect();
        let output = Beat::Command { output: format!("Context usage\n{}", lines.join("\n")) };
        d.scripts.insert(id.clone(), DriverScript::claude(vec![Reply::new(vec![output])]));
        let backend = Arc::new(FakeBackend::from_data(d));
        let mut rt = runtime_with(Arc::clone(&backend), MIN_WINDOW, true);
        show(&mut rt, &id);
        backend.hooks().hold(&id, SETTLE);
        type_text(&mut rt, "/context");
        if rt.state.chat.slash.is_some() {
            crate::support::escape(&mut rt);
        }
        enter(&mut rt);
        parked(&backend, &mut rt, &id, SETTLE);
        settle(&mut rt);
        let live = rt.state.chat().is_some_and(|c| !c.live.outputs().is_empty());
        assert!(live && !rt.state.transcript_view().live_rows().is_empty(), "{case}: the output draws live before its line");
        if scrolled_up {
            wheel(&mut rt, 120.0);
            assert!(!at_bottom(&rt), "the reader left the bottom");
        }
        holds_through_the_hand_over(&backend, &mut rt, &id, case);
    }
}
