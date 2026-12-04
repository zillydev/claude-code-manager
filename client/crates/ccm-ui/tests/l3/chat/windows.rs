//! Two windows on one session share its fold: a card answered in one is answered once, and the other window's Enter
//! and row press in the same instant meet the flight and send nothing (neither an answer nor a prompt).

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_ui::State;
use rune::{Key, Runtime};

use super::answers;
use super::{past_dwell, queue_key, sends, show};
use crate::session_rows::ns;
use crate::support::{frames, rect, runtime_on, second_window, settle, sid};

/// A press on `key`'s centre, queued for the window's next frame.
fn queue_press(rt: &mut Runtime<State>, key: &str) {
    let [x, y, w, h] = rect(rt, key);
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
}

#[test]
fn a_card_answered_in_one_window_is_refused_in_the_other() {
    for (scenario, ns_id) in [("permission-warning", 0x801), ("agy-interaction-question", 0x601)] {
        let Some(backend) = FakeBackend::scenario(scenario).map(Arc::new) else { panic!("no {scenario}") };
        let id = sid(&ns(ns_id));
        let mut main = runtime_on(Arc::clone(&backend));
        show(&mut main, &id);
        let (_, mut other) = second_window(&main, Some(id.clone()));
        settle(&mut other);
        crate::support::click(&mut other, "composer");
        frames(&mut [&mut main, &mut other]);
        assert!(other.find("card-option-0").is_some(), "{scenario}: both windows show the card");
        past_dwell(&backend, &mut main);
        other.frame(0.0);

        queue_key(&mut main, Key::Enter);
        queue_key(&mut other, Key::Enter);
        queue_press(&mut other, "card-option-1");
        main.frame(0.0);
        other.frame(0.0);
        frames(&mut [&mut main, &mut other]);
        assert_eq!(answers(&backend), 1, "{scenario}: one window's input, never both");
        assert!(sends(&backend).is_empty(), "{scenario}: no prompt from either: {:?}", sends(&backend));
    }
}

/// Showing a card in another window, or bringing a window that shows it to the front, starts its dwell again for every
/// window: an Enter inside the new dwell answers nothing, one past it answers.
#[test]
fn a_card_shown_again_anywhere_restarts_its_dwell_in_every_window() {
    for again in ["another window shows it", "the window comes to the front"] {
        let Some(backend) = FakeBackend::scenario("permission-warning").map(Arc::new) else { panic!("no scenario") };
        let id = sid(&ns(0x801));
        let mut main = runtime_on(Arc::clone(&backend));
        show(&mut main, &id);
        past_dwell(&backend, &mut main);
        let _other = if again == "another window shows it" {
            let (_, mut other) = second_window(&main, Some(id.clone()));
            settle(&mut other);
            Some(other)
        } else {
            main.window_focus(true);
            main.frame(0.0);
            None
        };
        main.frame(0.0);
        super::enter(&mut main);
        assert_eq!(answers(&backend), 0, "{again}: the dwell started again");
        past_dwell(&backend, &mut main);
        super::enter(&mut main);
        assert_eq!(answers(&backend), 1, "{again}: past it, the Enter answers");
    }
}
