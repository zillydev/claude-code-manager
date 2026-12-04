//! A prompt's text is never lost between two windows or at a close: a Send the host refuses comes back to the box that
//! sent it with no row left behind, a text handed back survives another window's save of the same session's draft, a
//! line one session left is not news in another, two start screens parked in one folder keep both texts, and what the
//! backend handed back as the app quits lands in the draft though no frame took it in.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_core::fake::hooks::EXITED;
use ccm_core::timing::FAKE_SCENARIO_START;
use ccm_domain::Provider;
use ccm_domain::backend::chat::ChatCommand;
use ccm_domain::backend::composer::folder_key;
use ccm_ui::State;
use rune::Runtime;

use super::{box_text, enter, hosted, quit, settled, show};
use super::{crash, queued_texts};
use crate::support::{click, frames, runtime_on, second_window, settle, sid, type_text};
use crate::transcript::first_idle;

#[test]
fn a_send_the_host_refuses_comes_back_to_the_box_that_sent_it_and_leaves_no_row() {
    let Some(backend) = FakeBackend::scenario("queued-three").map(Arc::new) else { panic!("no scenario") };
    let mut main = runtime_on(Arc::clone(&backend));
    let id = hosted(&main);
    show(&mut main, &id);
    let (_, mut other) = second_window(&main, Some(id.clone()));
    settle(&mut other);
    click(&mut other, "composer");
    type_text(&mut other, "refactor X");
    enter(&mut other);
    frames(&mut [&mut main, &mut other]);
    frames(&mut [&mut main, &mut other]);
    assert_eq!(box_text(&other), "refactor X", "the text is back where it was typed");
    assert_eq!(backend.composer_doc().draft(id.as_str()), "refactor X", "and stored as the session's draft");
    for rt in [&main, &other] {
        assert!(!queued_texts(rt).iter().any(|t| t == "refactor X"), "no ghost row: {:?}", queued_texts(rt));
    }
    let line = other.state.chat.line.as_ref().map(|l| l.text.clone()).unwrap_or_default();
    assert!(line.contains("hosts this session"), "{line:?}");
}

#[test]
fn a_text_handed_back_survives_another_windows_save_of_the_same_draft() {
    let Some(backend) = FakeBackend::scenario("queued-three").map(Arc::new) else { panic!("no scenario") };
    let mut main = runtime_on(Arc::clone(&backend));
    let id = hosted(&main);
    show(&mut main, &id);
    let texts = queued_texts(&main);
    let (_, mut other) = second_window(&main, Some(id.clone()));
    settle(&mut other);
    click(&mut other, "composer");
    type_text(&mut other, "hello");
    assert!(backend.hooks().inject_exit(&id, crash()), "the CLI runs");
    if !backend.hooks().wait_parked(&id, EXITED, FAKE_SCENARIO_START) {
        panic!("the CLI never exited");
    }
    main.frame(0.0);
    main.frame(0.0);
    assert_eq!(box_text(&main), texts.join("\n\n"), "the window that took them");
    // The other window's typing pause ends now and stores its own box over the session's draft.
    other.frame(0.0);
    other.frame(ccm_ui::tokens::chat::DRAFT_SAVE.as_secs_f64());
    frames(&mut [&mut main, &mut other]);
    let stored = backend.composer_doc().draft(id.as_str()).to_owned();
    for text in &texts {
        assert!(stored.contains(text.as_str()) && box_text(&main).contains(text.as_str()), "{text:?} lost: {stored:?}");
    }
    assert!(stored.contains("hello"), "{stored:?}");
}

#[test]
fn a_handed_back_text_the_box_sent_on_is_not_put_back_by_another_windows_save() {
    let Some(backend) = FakeBackend::scenario("queued-three").map(Arc::new) else { panic!("no scenario") };
    let mut main = runtime_on(Arc::clone(&backend));
    let id = hosted(&main);
    show(&mut main, &id);
    let texts = queued_texts(&main);
    let (_, mut other) = second_window(&main, Some(id.clone()));
    settle(&mut other);
    click(&mut other, "composer");
    type_text(&mut other, "hello");
    assert!(backend.hooks().inject_exit(&id, crash()), "the CLI runs");
    if !backend.hooks().wait_parked(&id, EXITED, FAKE_SCENARIO_START) {
        panic!("the CLI never exited");
    }
    main.frame(0.0);
    main.frame(0.0);
    assert_eq!(box_text(&main), texts.join("\n\n"), "the window that took them");
    enter(&mut main);
    assert_eq!(box_text(&main), "", "sent");
    other.frame(0.0);
    other.frame(ccm_ui::tokens::chat::DRAFT_SAVE.as_secs_f64());
    frames(&mut [&mut main, &mut other]);
    for text in &texts {
        assert!(!box_text(&main).contains(text.as_str()), "{text:?} was sent, yet came back: {:?}", box_text(&main));
    }
}

/// `text` sent from `rt`'s box on the session it shows.
fn send(rt: &mut Runtime<State>, text: &str) {
    click(rt, "composer");
    type_text(rt, text);
    enter(rt);
}

fn line(rt: &Runtime<State>) -> Option<String> {
    rt.state.chat.line.as_ref().map(|l| l.text.clone())
}

#[test]
fn a_line_another_session_numbered_higher_neither_hides_this_ones_nor_shows_again() {
    let backend = Arc::new(FakeBackend::new());
    let mut main = runtime_on(Arc::clone(&backend));
    let (_, mut other) = second_window(&main, None);
    settle(&mut other);
    let (busy, quiet) = (sid(first_idle()), sid(ccm_core::fake::SESSION_IDS[1]));
    show(&mut main, &busy);
    send(&mut main, "a long reply first");
    settled(&backend, &mut main, &busy);
    show(&mut other, &busy);
    send(&mut other, "refused: main hosts it");
    frames(&mut [&mut main, &mut other]);
    assert!(line(&other).is_some_and(|l| l.contains("hosts this session")), "{:?}", line(&other));
    let numbered = |rt: &Runtime<State>| rt.state.chat().and_then(|c| c.line.as_ref().map(|l| l.0)).unwrap_or(0);
    let high = numbered(&other);

    show(&mut main, &quiet);
    send(&mut main, "start here");
    settled(&backend, &mut main, &quiet);
    show(&mut other, &quiet);
    assert!(line(&other).is_none(), "the other session's line is not this one's");
    send(&mut other, "refused here too");
    frames(&mut [&mut main, &mut other]);
    assert!(numbered(&other) < high, "the quiet session numbers its line lower");
    assert!(line(&other).is_some_and(|l| l.contains("hosts this session")), "shown though numbered lower: {:?}", line(&other));

    other.update(|s, _| s.dismiss_line());
    show(&mut other, &busy);
    assert!(line(&other).is_none(), "a line already shown is not shown again on coming back");
}

#[test]
fn two_start_screens_left_unsent_in_one_folder_keep_both_texts() {
    let folder = "/fake/code/core";
    let backend = Arc::new(FakeBackend::new());
    let mut main = runtime_on(Arc::clone(&backend));
    let (_, mut other) = second_window(&main, None);
    settle(&mut other);
    for (rt, text) in [(&mut main, "first idea"), (&mut other, "second idea")] {
        rt.update(|s, _| s.new_session(Provider::Claude, folder));
        settle(rt);
        click(rt, "composer");
        type_text(rt, text);
    }
    crate::transcript::open(&mut main, first_idle());
    crate::transcript::open(&mut other, first_idle());
    let parked = backend.composer_doc().draft(&folder_key(folder)).to_owned();
    assert_eq!(parked, "first idea\n\nsecond idea");
}

#[test]
fn prompts_handed_back_as_the_app_quits_land_in_the_draft_though_no_frame_took_them_in() {
    let Some(backend) = FakeBackend::scenario("queued-three").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = hosted(&rt);
    show(&mut rt, &id);
    let texts = queued_texts(&rt);
    assert!(backend.hooks().inject_exit(&id, crash()), "the CLI runs");
    if !backend.hooks().wait_parked(&id, EXITED, FAKE_SCENARIO_START) {
        panic!("the CLI never exited");
    }
    quit(&mut rt);
    assert_eq!(backend.composer_doc().draft(id.as_str()), texts.join("\n\n"));
    let sent = super::count(&backend, |c| matches!(c, ChatCommand::Send { .. }));
    assert_eq!(sent, 0);
}
