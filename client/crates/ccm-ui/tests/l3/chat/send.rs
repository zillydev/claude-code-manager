//! The box on the real input path: Enter sends and empties it, Esc and the stop chords never touch its text (a Stop
//! while the host starts hands the prompt back ahead of it), ↑/↓ walk the session's prompts, ↑ in an empty box takes
//! queued prompts back, and a refused command says why instead of sending.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_core::fake::hooks::LIVE;
use ccm_domain::backend::chat::ChatCommand;
use ccm_domain::backend::transcript::TurnKind;
use ccm_domain::machines::focus::escape::TurnActivity;
use rune::{Key, Mods};

use super::{box_text, chats, count, enter, hosted, parked, sends, settled, show};
use crate::support::{escape, press, runtime, runtime_on, sid, type_text};
use crate::transcript::first_idle;

#[test]
fn enter_sends_the_box_and_empties_it_and_shift_enter_breaks_the_line() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = sid(first_idle());
    show(&mut rt, &id);
    type_text(&mut rt, "Hello");
    press(&mut rt, Key::Enter, crate::support::SHIFT);
    type_text(&mut rt, "there");
    assert_eq!(box_text(&rt), "Hello\nthere");
    enter(&mut rt);
    assert_eq!(sends(&backend), ["Hello\nthere"]);
    assert_eq!(box_text(&rt), "");
    assert_eq!(backend.composer_doc().draft(id.as_str()), "", "nothing left to keep");
}

#[test]
fn esc_with_text_in_the_box_keeps_it() {
    let mut rt = runtime("idle");
    show(&mut rt, &sid(first_idle()));
    type_text(&mut rt, "half a thought");
    escape(&mut rt);
    assert_eq!(box_text(&rt), "half a thought");
}

#[test]
fn a_stop_while_the_host_starts_keeps_the_draft_and_hands_the_prompt_back_ahead_of_it() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = sid(first_idle());
    backend.hooks().hold(&id, LIVE);
    show(&mut rt, &id);
    type_text(&mut rt, "Start the work.");
    enter(&mut rt);
    parked(&backend, &mut rt, &id, LIVE);
    assert_eq!(rt.state.turn(), TurnActivity::Starting);
    type_text(&mut rt, "and then this");
    escape(&mut rt);
    assert_eq!(count(&backend, |c| *c == ChatCommand::Stop), 1, "Esc in the box stops a starting host");
    assert_eq!(box_text(&rt), "and then this", "the Stop leaves the draft alone");
    backend.hooks().release(&id, LIVE);
    settled(&backend, &mut rt, &id);
    assert_eq!(box_text(&rt), "Start the work.\n\nand then this", "the prompt back, ahead of the draft");
}

#[test]
fn up_and_down_step_through_the_sessions_prompts_newest_first() {
    let (_, mut rt) = crate::transcript::long();
    crate::support::click(&mut rt, "composer");
    let prompts: Vec<String> = rt
        .state
        .transcript()
        .map(|t| {
            t.turns
                .iter()
                .filter_map(|turn| if let TurnKind::User { text, .. } = &turn.kind { Some(text.trim().to_owned()) } else { None })
                .collect()
        })
        .unwrap_or_default();
    let [.., older, newest] = prompts.as_slice() else { panic!("two prompts at least: {prompts:?}") };
    press(&mut rt, Key::Up, Mods::default());
    assert_eq!(&box_text(&rt), newest);
    press(&mut rt, Key::Up, Mods::default());
    assert_eq!(&box_text(&rt), older);
    press(&mut rt, Key::Down, Mods::default());
    assert_eq!(&box_text(&rt), newest);
    press(&mut rt, Key::Down, Mods::default());
    assert_eq!(box_text(&rt), "", "past the newest, an empty box");
}

#[test]
fn up_in_an_empty_box_takes_the_queued_prompts_back_oldest_first() {
    let Some(backend) = FakeBackend::scenario("queued-three").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = hosted(&rt);
    show(&mut rt, &id);
    let queued: Vec<String> = rt.state.chat().map(|c| c.queued().map(|p| p.text.clone()).collect()).unwrap_or_default();
    assert_eq!(queued.len(), 3, "{queued:?}");
    press(&mut rt, Key::Up, Mods::default());
    let withdrawn = chats(&backend).iter().filter(|(_, c)| matches!(c, ChatCommand::Withdraw { .. })).count();
    assert_eq!(withdrawn, 3);
    settled(&backend, &mut rt, &id);
    assert_eq!(box_text(&rt), queued.join("\n\n"));
}

#[test]
fn shell_terminal_only_and_new_session_commands_are_refused_with_their_lines() {
    let cases = [
        ("!ls -la", "Shell commands run only in the terminal: use the Terminal tab."),
        ("/login", "/login works only in the Terminal tab."),
        ("/fast", "Fast mode works only in the Terminal tab."),
        ("/new", "/clear isn't available here: use + Claude to start a new session."),
        ("/clear", "/clear isn't available here: use + Claude to start a new session."),
    ];
    for (typed, says) in cases {
        let backend = Arc::new(FakeBackend::new());
        let mut rt = runtime_on(Arc::clone(&backend));
        show(&mut rt, &sid(first_idle()));
        type_text(&mut rt, typed);
        if rt.state.chat.slash.is_some() {
            escape(&mut rt);
        }
        enter(&mut rt);
        assert!(sends(&backend).is_empty(), "{typed} went out");
        assert_eq!(box_text(&rt), typed, "the box keeps {typed}");
        let line = rt.state.chat.line.as_ref().map(|l| (l.text.clone(), l.send_anyway));
        assert_eq!(line, Some((says.to_owned(), false)), "{typed}");
    }
}
