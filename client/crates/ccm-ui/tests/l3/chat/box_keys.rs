//! The rest of the spec's Keys table on the real input path: ⌥Enter, ⌃J and a `\` before Enter break the line and
//! send nothing; ⌘. and Esc stop a running turn and keep the draft; ⌃Enter with text queues it and sends it now;
//! PageUp and PageDown scroll the transcript from the box; a letter typed with the transcript pressed lands in the box.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_domain::backend::chat::ChatCommand;
use ccm_domain::machines::focus::escape::KeyFocus;
use rune::{Key, Mods};

use super::scenario;
use super::{box_text, chats, count, enter, hosted, sends, show};
use crate::support::{CMD, click, escape, focused, press, runtime_on, sid, type_text};
use crate::transcript::first_idle;

const ALT: Mods = Mods { alt: true, cmd: false, logo: false, ctrl: false, shift: false };
const CTRL: Mods = Mods { ctrl: true, cmd: false, logo: false, alt: false, shift: false };

#[test]
fn option_enter_ctrl_j_and_a_backslash_before_enter_break_the_line_and_send_nothing() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(first_idle()));
    type_text(&mut rt, "one");
    press(&mut rt, Key::Enter, ALT);
    type_text(&mut rt, "two");
    press(&mut rt, Key::Text("j".into()), CTRL);
    type_text(&mut rt, "three\\");
    enter(&mut rt);
    type_text(&mut rt, "four");
    assert_eq!(box_text(&rt), "one\ntwo\nthree\nfour", "the backslash gave way to the break");
    assert!(sends(&backend).is_empty(), "no break sent anything");
    enter(&mut rt);
    assert_eq!(sends(&backend), ["one\ntwo\nthree\nfour"]);
}

#[test]
fn cmd_period_and_esc_each_stop_a_running_turn_and_keep_the_draft() {
    for (chord, name) in [(Some(Key::Command('.')), "⌘."), (None, "Esc")] {
        let backend = scenario("claude-streaming");
        let mut rt = runtime_on(Arc::clone(&backend));
        let id = hosted(&rt);
        show(&mut rt, &id);
        type_text(&mut rt, "half a thought");
        match &chord {
            Some(key) => press(&mut rt, key.clone(), CMD),
            None => escape(&mut rt),
        }
        assert_eq!(count(&backend, |c| *c == ChatCommand::Stop), 1, "{name} stops the reply");
        assert_eq!(box_text(&rt), "half a thought", "{name} keeps the draft");
        assert_eq!(rt.state.focus(), KeyFocus::Composer, "{name} leaves the caret in the box");
    }
}

#[test]
fn ctrl_enter_with_text_while_a_turn_runs_queues_it_and_sends_it_now() {
    let backend = scenario("queued-three");
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = hosted(&rt);
    show(&mut rt, &id);
    type_text(&mut rt, "Do this first.");
    press(&mut rt, Key::Enter, CTRL);
    let after: Vec<ChatCommand> = chats(&backend)
        .into_iter()
        .map(|(_, c)| c)
        .filter(|c| matches!(c, ChatCommand::Send { .. } | ChatCommand::SendNow { .. }))
        .skip_while(|c| !matches!(c, ChatCommand::Send { text, .. } if text == "Do this first."))
        .collect();
    let [ChatCommand::Send { prompt, .. }, ChatCommand::SendNow { prompt: Some(armed) }] = after.as_slice() else {
        panic!("the prompt, then Send now armed with it: {after:?}")
    };
    assert_eq!(prompt, armed, "Send now names the prompt it just sent");
    assert_eq!(box_text(&rt), "");
}

#[test]
fn page_up_and_page_down_in_the_box_scroll_the_transcript() {
    let (_, mut rt) = crate::transcript::long();
    click(&mut rt, "composer");
    let offset = |rt: &rune::Runtime<ccm_ui::State>| rt.state.transcript_view().scroll.offset().unwrap_or_else(|| panic!("laid out"));
    let bottom = offset(&rt);
    press(&mut rt, Key::PageUp, Mods::default());
    crate::support::settle(&mut rt);
    let up = offset(&rt);
    assert!(up < bottom - 100.0, "PageUp scrolled up a page: {bottom} to {up}");
    assert_eq!(focused(&rt).as_deref(), Some("composer"), "the caret stays in the box");
    press(&mut rt, Key::PageDown, Mods::default());
    crate::support::settle(&mut rt);
    assert!(offset(&rt) > up + 100.0, "PageDown scrolled back down: {up} to {}", offset(&rt));
}

#[test]
fn a_letter_typed_after_a_press_on_the_transcript_goes_into_the_box() {
    let (_, mut rt) = crate::transcript::long();
    click(&mut rt, "composer");
    type_text(&mut rt, "a");
    click(&mut rt, "transcript-scroll");
    assert_ne!(focused(&rt).as_deref(), Some("composer"), "the press took the caret out of the box");
    type_text(&mut rt, "b");
    assert_eq!(box_text(&rt), "ab");
    assert_eq!(focused(&rt).as_deref(), Some("composer"), "and the box has the caret again");
}
