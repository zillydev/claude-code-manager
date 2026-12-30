//! ↑ outside the box acts as the box's own ↑, unless a card, field, menu or dialog owns the key.

use ccm_domain::SessionState::{AwaitingInput, Running};
use ccm_domain::machines::focus::escape::KeyFocus;
use ccm_ui::WindowShell;
use rune::{Key, KeyEvent, Mods, Runtime};

use super::tasks::{BEFORE_TASK_ENDS, opt_j, tasks_shown, three_tasks};
use super::{ANSWER, HOSTED, box_text, on_wire, queue, queue_key, queued_texts, sent, show};
use crate::support::{Replay, SHIFT, Seed, TestApp, click, cmd, escape, focused, press, right_click, settle, type_text};

fn up(rt: &mut Runtime<WindowShell>) {
    press(rt, Key::Up, Mods::default());
}

/// `HOSTED` shown, and the two prompts the box's own ↑↑ recalls, put back with ↓↓ and the box left by Esc.
fn shown_and_recalled() -> (TestApp, [String; 2]) {
    let mut app = Seed::new().start();
    show(&mut app, HOSTED);
    up(&mut app.rt);
    let last = box_text(&app.rt);
    up(&mut app.rt);
    let before = box_text(&app.rt);
    assert!(!last.is_empty() && before != last, "the fixture has two prompts to recall: {last:?}, {before:?}");
    press(&mut app.rt, Key::Down, Mods::default());
    press(&mut app.rt, Key::Down, Mods::default());
    assert_eq!(box_text(&app.rt), "", "↓ past the newest empties the box");
    escape(&mut app.rt);
    assert_eq!(app.rt.state.session().focus(), KeyFocus::Body, "Esc leaves the box");
    (app, [last, before])
}

#[test]
fn up_from_the_transcript_focuses_the_box_and_recalls_as_up_in_it_does() {
    let (mut app, [last, before]) = shown_and_recalled();
    up(&mut app.rt);
    settle(&mut app.rt);
    assert_eq!(box_text(&app.rt), last);
    assert_eq!(app.rt.state.session().focus(), KeyFocus::Composer, "the box has the caret");
    up(&mut app.rt);
    assert_eq!(box_text(&app.rt), before, "the next ↑ steps on from the box itself");
}

#[test]
fn up_from_the_transcript_leaves_a_typed_draft_and_the_key_alone() {
    let (mut app, _) = shown_and_recalled();
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "half a thought");
    escape(&mut app.rt);
    assert_eq!(app.rt.state.session().focus(), KeyFocus::Body);
    up(&mut app.rt);
    settle(&mut app.rt);
    assert_eq!(box_text(&app.rt), "half a thought", "history never replaces the user's draft");
    assert_eq!(app.rt.state.session().focus(), KeyFocus::Body, "nothing happened, so the box did not take focus");
}

#[test]
fn up_from_the_transcript_takes_queued_prompts_back_into_the_box() {
    let mut app = sent(Seed::new(), Replay::new("claude-wire/queue-withdraw"), "Count to three hundred.", Running);
    type_text(&mut app.rt, "Then the docs.");
    queue(&mut app.rt);
    app.pump_until("one queued", |rt| queued_texts(rt).len() == 1 && rt.state.session().chat_queued().iter().all(|q| !q.sending));
    click(&mut app.rt, "transcript");
    assert_eq!(app.rt.state.session().focus(), KeyFocus::Body, "a press on the transcript leaves the box");
    up(&mut app.rt);
    app.pump_until("the prompt back in the box", |rt| box_text(rt) == "Then the docs.");
    assert_eq!(app.rt.state.session().focus(), KeyFocus::Composer);
    assert!(queued_texts(&app.rt).is_empty(), "taken out of the queue");
}

#[test]
fn up_with_a_field_menu_or_dialog_focused_stays_there() {
    let (mut app, _) = shown_and_recalled();
    let untouched = |app: &TestApp, what: &str| {
        assert_eq!(box_text(&app.rt), "", "{what}: the box recalled nothing");
        assert_ne!(app.rt.state.session().focus(), KeyFocus::Composer, "{what}: the box did not take focus");
    };

    cmd(&mut app.rt, 'f');
    assert_eq!(app.rt.state.session().focus(), KeyFocus::FindField);
    up(&mut app.rt);
    untouched(&app, "the find bar's field");
    escape(&mut app.rt);
    escape(&mut app.rt);

    let turn = app.rt.elements().into_iter().find_map(|e| e.key.filter(|k| k.starts_with("turn:")));
    let turn = turn.unwrap_or_else(|| panic!("a turn to right-click"));
    right_click(&mut app.rt, &turn);
    assert!(app.rt.state.session().turn_menu().is_some(), "the turn menu is open");
    up(&mut app.rt);
    untouched(&app, "the turn menu");
    assert!(app.rt.state.session().turn_menu().is_some(), "↑ worked the menu, which stays open");
    escape(&mut app.rt);

    click(&mut app.rt, "header-details");
    assert!(app.rt.state.session().details_open());
    up(&mut app.rt);
    untouched(&app, "the Details popover");
    assert!(app.rt.state.session().details_open(), "↑ left the popover open");
    escape(&mut app.rt);

    cmd(&mut app.rt, ',');
    up(&mut app.rt);
    untouched(&app, "Settings");
    escape(&mut app.rt);

    let row = app.row(HOSTED);
    for _ in 0..80 {
        if focused(&app.rt).is_some_and(|k| k.starts_with("session:")) {
            break;
        }
        press(&mut app.rt, Key::Tab, Mods::default());
    }
    let on = focused(&app.rt);
    assert!(on.as_deref().is_some_and(|k| k.starts_with("session:")), "Tab reaches a session row: {on:?} ({row})");
    up(&mut app.rt);
    untouched(&app, "a session row");
    assert!(focused(&app.rt).is_some_and(|k| k.starts_with("session:")), "↑ stays in the list");

    cmd(&mut app.rt, '3');
    up(&mut app.rt);
    untouched(&app, "the sidebar's find field");
}

/// A waiting card owns ↑ from the box and from itself: from the transcript ↑ neither recalls nor takes the card's key.
#[test]
fn up_with_a_card_up_is_never_a_recall() {
    let mut app = sent(Seed::new(), Replay::new("claude-wire/question"), "Go on.", AwaitingInput);
    app.pump_until("the card", |rt| rt.find("card-option-0").is_some());
    click(&mut app.rt, "transcript");
    assert_eq!(app.rt.state.session().focus(), KeyFocus::Body);
    up(&mut app.rt);
    assert_eq!(box_text(&app.rt), "", "from the transcript");
    assert_eq!(app.rt.state.session().focus(), KeyFocus::Body, "the box did not take focus");
    click(&mut app.rt, "composer");
    press(&mut app.rt, Key::Tab, SHIFT);
    assert_eq!(app.rt.state.session().focus(), KeyFocus::Dock, "Shift+Tab gives the card focus");
    up(&mut app.rt);
    assert_eq!(box_text(&app.rt), "", "from the card");
    assert_eq!(app.rt.state.session().focus(), KeyFocus::Dock, "the card kept its ↑");
    assert_eq!(on_wire(&mut app, HOSTED, ANSWER), 0, "and no ↑ answered it");
}

/// ⌥P from the transcript opens the model menu and hands the box focus before the next key: an ↑ in the same frame is
/// the menu's, never a recall under it.
#[test]
fn up_queued_behind_option_p_leaves_the_box_under_the_model_menu_alone() {
    let (mut app, _) = shown_and_recalled();
    app.rt.key(KeyEvent { key: Key::Text("p".into()), mods: Mods { alt: true, ..Mods::default() } });
    queue_key(&mut app.rt, Key::Up);
    app.rt.frame(0.0);
    assert!(app.rt.state.session().chat.model.is_some(), "the model menu is open");
    assert_eq!(box_text(&app.rt), "", "the box recalled nothing under the menu");
}

/// A press on a session row leaves focus nowhere, where a typed letter goes to the box: ↑ recalls there too.
#[test]
fn up_after_opening_a_session_recalls_into_its_box() {
    let (mut app, [last, _]) = shown_and_recalled();
    let row = app.row(HOSTED);
    click(&mut app.rt, &row);
    up(&mut app.rt);
    settle(&mut app.rt);
    assert_eq!(box_text(&app.rt), last);
    assert_eq!(app.rt.state.session().focus(), KeyFocus::Composer);
}

/// The tasks panel takes no Tab, so Shift+Tab walks focus out to a transcript button with the panel still open: ↑
/// there neither recalls under the panel nor closes it.
#[test]
fn up_from_the_transcript_with_the_tasks_panel_open_recalls_nothing() {
    let mut app = tasks_shown(three_tasks(), "task", BEFORE_TASK_ENDS, 3);
    opt_j(&mut app.rt);
    app.settle();
    let key_focus = |app: &mut TestApp| {
        let mut at = KeyFocus::Body;
        app.rt.update_retained(|s, tx| at = s.session_mut().key_focus(tx));
        at
    };
    for _ in 0..8 {
        if key_focus(&mut app) == KeyFocus::Transcript {
            break;
        }
        press(&mut app.rt, Key::Tab, SHIFT);
    }
    assert_eq!(key_focus(&mut app), KeyFocus::Transcript, "Shift+Tab reaches a transcript button: {:?}", focused(&app.rt));
    assert!(app.rt.state.session().chat.tasks.is_some(), "the panel is still open");
    up(&mut app.rt);
    assert_eq!(box_text(&app.rt), "", "nothing recalled under the panel");
    assert_ne!(app.rt.state.session().focus(), KeyFocus::Composer, "the box did not take focus");
    assert!(app.rt.state.session().chat.tasks.is_some(), "↑ left the panel open");
}
