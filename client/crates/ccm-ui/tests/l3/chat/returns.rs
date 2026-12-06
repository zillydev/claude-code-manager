//! Prompts a crashed CLI hands back to the box that queued them, beside a second window on the same session whose own
//! typing pause ends after the hand-back: its save keeps the handed-back texts in the stored draft, and never puts back
//! texts the first box has already sent on. The CLI dies (exit 134) before its turn's result with three prompts queued.

use ccm_core::persist::ComposerStore;
use ccm_domain::SessionState::Running;
use ccm_ui::State;
use rune::Runtime;

use super::{HOSTED, box_text, enter, queued_texts, sent};
use crate::support::{BEFORE_RESULT, Replay, Seed, TestApp, click, frames, type_text};
use crate::test_app::NEVER;

/// Three prompts queued behind `HOSTED`'s turn, a second window on the session with "hello" typed in its box (its
/// save still pending), then the CLI's crash: the prompts are back in the first box. Returns the queued texts.
fn handed_back() -> (TestApp, Runtime<State>, Vec<String>) {
    let play = Replay::new("claude-wire/turn-reply").hold("end", BEFORE_RESULT).flags(&["--exit-code", "134", "--before", BEFORE_RESULT]);
    let mut app = sent(Seed::new(), play, "Go on.", Running);
    app.hold("end");
    for text in ["Then the docs.", "Then the tests.", "Then the release notes."] {
        type_text(&mut app.rt, text);
        enter(&mut app.rt);
    }
    app.pump_until("three queued", |rt| queued_texts(rt).len() == 3);
    let texts = queued_texts(&app.rt);
    let (_, mut other) = app.second_window(Some(app.sid(HOSTED)));
    app.pump_with(&mut [&mut other], "the other window's box", |_, others| others[0].find("composer").is_some());
    click(&mut other, "composer");
    type_text(&mut other, "hello");
    app.release("end");
    // Only the first window frames until the hand-back, so the other's typing pause is still running.
    let all = texts.join("\n\n");
    app.pump_until("the prompts handed back", |rt| box_text(rt) == all);
    (app, other, texts)
}

/// The other window's typing pause ends now and stores its box.
fn other_saves(app: &mut TestApp, other: &mut Runtime<State>) {
    other.frame(0.0);
    other.frame(ccm_ui::tokens::chat::DRAFT_SAVE.as_secs_f64());
    frames(&mut [&mut app.rt, other]);
}

/// `HOSTED`'s stored draft once `done` holds for it, else as it stands after `NEVER`: a save is written off the UI
/// thread and merged with what the other window stored, so the draft converges rather than landing in one write.
fn stored(app: &TestApp, done: impl Fn(&str) -> bool) -> String {
    let store = ComposerStore::new(app.config.composer_json());
    let id = app.id(HOSTED).to_owned();
    let read = || store.load(app.now_ms()).map(|s| s.doc.draft(&id).to_owned()).unwrap_or_default();
    ccm_core::timing::poll_until(NEVER, || done(&read()));
    read()
}

#[test]
fn a_text_handed_back_survives_another_windows_save_of_the_same_draft() {
    let (mut app, mut other, texts) = handed_back();
    other_saves(&mut app, &mut other);
    let draft = stored(&app, |d| d.contains("hello") && texts.iter().all(|t| d.contains(t.as_str())));
    assert!(draft.contains("hello"), "the other window's text was stored: {draft:?}");
    for text in &texts {
        assert!(draft.contains(text.as_str()) && box_text(&app.rt).contains(text.as_str()), "{text:?} lost: {draft:?}");
    }
}

#[test]
fn a_handed_back_text_the_box_sent_on_is_not_put_back_by_another_windows_save() {
    let (mut app, mut other, texts) = handed_back();
    enter(&mut app.rt);
    assert_eq!(box_text(&app.rt), "", "sent");
    other_saves(&mut app, &mut other);
    let draft = stored(&app, |d| d == "hello");
    assert_eq!(draft, "hello", "the other window's text alone");
    for text in &texts {
        assert!(!box_text(&app.rt).contains(text.as_str()), "{text:?} was sent, yet came back: {:?}", box_text(&app.rt));
        assert!(!draft.contains(text.as_str()), "{text:?} was sent, yet is stored again: {draft:?}");
    }
}
