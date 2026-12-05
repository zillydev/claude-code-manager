//! A card's answer leaves the app once: the flight is set in the same handler as the answer, so a second Enter in the
//! same frame meets it and is swallowed, never sent as a prompt; nothing answers inside the arrival dwell. The card's
//! rows answer on a press without taking the keys from the box; Shift+Tab gives the card the keys and Tab takes them
//! back, its keys line saying which.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_domain::backend::request::RequestAnswer;
use ccm_ui::State;
use ccm_ui::state::chat::reveal::CARD_OWN;
use rune::{Key, Mods, Runtime};

use super::{answer_sent, answers};
use super::{enter, hosted, past_dwell, queue_key, sends, show};
use crate::session_rows::ns;
use crate::support::{SHIFT, click, focused, press, runtime_on, settle, sid};

/// The head card's part on screen and how many it has.
fn part(rt: &Runtime<State>) -> (usize, usize) {
    rt.state.chat().and_then(|c| c.lock.head()).map_or((0, 0), |(_, s)| (s.part, s.answers.len()))
}

fn two_enters_in_one_frame(scenario: &str) {
    let Some(backend) = FakeBackend::scenario(scenario).map(Arc::new) else { panic!("no {scenario}") };
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = hosted(&rt);
    show(&mut rt, &id);
    assert!(rt.state.esc_snapshot().card_shown, "{scenario}: the card is up");
    past_dwell(&backend, &mut rt);
    // A question of several parts takes Enter on each but the last as moving on.
    for _ in 0..4 {
        if part(&rt).0 + 1 >= part(&rt).1 {
            break;
        }
        enter(&mut rt);
    }
    assert_eq!(answers(&backend), 0, "{scenario}: nothing answered before the last part");
    queue_key(&mut rt, Key::Enter);
    queue_key(&mut rt, Key::Enter);
    rt.frame(0.0);
    assert_eq!(answers(&backend), 1, "{scenario}: one answer");
    assert!(sends(&backend).is_empty(), "{scenario}: no prompt: {:?}", sends(&backend));
}

#[test]
fn two_enters_in_one_frame_answer_a_question_once_and_send_no_prompt() {
    two_enters_in_one_frame("claude-question");
}

#[test]
fn two_enters_in_one_frame_answer_a_permission_once_and_send_no_prompt() {
    two_enters_in_one_frame("permission-warning");
}

#[test]
fn two_enters_in_one_frame_answer_an_agy_choice_once_and_send_no_prompt() {
    two_enters_in_one_frame("agy-interaction-question");
}

#[test]
fn two_enters_in_one_frame_answer_an_agy_form_once_and_send_no_prompt() {
    two_enters_in_one_frame("agy-elicitation-form");
}

#[test]
fn an_enter_400_ms_after_the_card_shows_answers_nothing_and_one_at_600_ms_answers() {
    let Some(backend) = FakeBackend::scenario("permission-warning").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = hosted(&rt);
    show(&mut rt, &id);
    backend.advance_clock(400);
    rt.frame(0.0);
    enter(&mut rt);
    assert_eq!((answers(&backend), sends(&backend).len()), (0, 0), "inside the dwell");
    backend.advance_clock(200);
    rt.frame(0.0);
    enter(&mut rt);
    assert_eq!((answers(&backend), sends(&backend).len()), (1, 0), "past it");
}

#[test]
fn a_press_on_a_permission_row_answers_with_its_option_and_leaves_the_box_focused() {
    let Some(backend) = FakeBackend::scenario("permission-warning").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(&ns(0x801)));
    let text = |rt: &Runtime<State>, key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).and_then(|e| e.text);
    assert!(text(&rt, "card-warning").is_some_and(|w| w.starts_with("Always allow shell commands?")), "the warning shows");
    click(&mut rt, "card-option-2");
    assert_eq!(answer_sent(&backend), None, "inside the dwell a press answers nothing");
    past_dwell(&backend, &mut rt);
    click(&mut rt, "card-option-1");
    assert_eq!(answer_sent(&backend), Some(RequestAnswer::Permit { option: "allow_always".into(), reason: None }));
    assert_eq!(focused(&rt).as_deref(), Some("composer"), "the press kept the keys in the box");
}

#[test]
fn shift_tab_gives_the_card_the_keys_its_line_names_and_tab_gives_them_back() {
    let Some(backend) = FakeBackend::scenario("claude-question").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(&ns(0x501)));
    let keys = |rt: &Runtime<State>| rt.elements().into_iter().find(|e| e.key.as_deref() == Some("card-keys")).and_then(|e| e.text);
    assert!(keys(&rt).is_some_and(|k| k.contains("Shift+Tab to the card")), "{:?}", keys(&rt));
    press(&mut rt, Key::Tab, SHIFT);
    settle(&mut rt);
    assert_eq!(focused(&rt).as_deref(), Some("chat-card"));
    assert!(keys(&rt).is_some_and(|k| k.ends_with("Tab to go back to the box")), "{:?}", keys(&rt));
    click(&mut rt, "card-next");
    assert_eq!(part(&rt).0, 1, "the pager's → moves to the next question");
    assert!(rt.find("card-preview").is_none(), "the second question's options have no preview");
    press(&mut rt, Key::Text(" ".into()), Mods::default());
    assert_eq!(rt.state.chat().and_then(|c| c.lock.head()).map(|(_, s)| s.picks[1].clone()), Some(vec![0]), "Space ticks");
    press(&mut rt, Key::Tab, Mods::default());
    settle(&mut rt);
    assert_eq!(focused(&rt).as_deref(), Some("composer"));
    assert!(keys(&rt).is_some_and(|k| !k.contains("Tab to go back")), "{:?}", keys(&rt));
}

#[test]
fn a_cards_rows_show_no_tooltip_and_keep_their_keys_for_assistive_tech() {
    for (scenario, id) in [("claude-question", 0x501), ("permission-warning", 0x801)] {
        let Some(backend) = FakeBackend::scenario(scenario).map(Arc::new) else { panic!("no {scenario}") };
        let mut rt = runtime_on(backend);
        show(&mut rt, &sid(&ns(id)));
        let rows: Vec<_> = rt
            .elements()
            .into_iter()
            .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("card-option-") || k == CARD_OWN))
            .collect();
        assert!(rows.len() >= 2, "{scenario}: the card shows its rows");
        for e in rows {
            assert_eq!(e.help, None, "{scenario}: {:?} shows no tooltip", e.key);
            assert!(e.label.is_some_and(|l| l.contains("Enter") || l.contains("Space")), "{scenario}: {:?} names its key", e.key);
        }
    }
}
