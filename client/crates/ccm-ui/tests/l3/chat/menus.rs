//! What hangs over the dock, by real input: the `/` menu's rows run on a press and Tab leaves the argument hint after
//! the caret until the box holds more; the model menu picks a row by a press or a number (the chip opening it with
//! the box focused, so the number reaches it); the ⌘/ sheet closes on Esc.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_domain::backend::chat::ChatCommand;
use ccm_ui::State;
use rune::{Key, Mods, Runtime};

use super::{chats, sends, show};
use crate::session_rows::ns;
use crate::support::{click, cmd, escape, focused, press, runtime_on, settle, sid, type_text};

fn has(rt: &Runtime<State>, key: &str) -> bool {
    rt.find(key).is_some()
}

fn command_session() -> (Arc<FakeBackend>, Runtime<State>) {
    let Some(backend) = FakeBackend::scenario("slash-output").map(Arc::new) else { panic!("no slash-output") };
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(&ns(0xc01)));
    (backend, rt)
}

fn models_set(backend: &FakeBackend) -> Vec<Option<String>> {
    chats(backend)
        .into_iter()
        .filter_map(|(_, c)| match c {
            ChatCommand::SetModel { model } => Some(model),
            _ => None,
        })
        .collect()
}

#[test]
fn tab_completes_a_command_and_leaves_its_hint_and_a_press_on_a_row_runs_it() {
    let (backend, mut rt) = command_session();
    type_text(&mut rt, "/comp");
    settle(&mut rt);
    assert!(has(&rt, "slash-menu") && has(&rt, "slash:compact"), "the menu lists /compact");
    press(&mut rt, Key::Tab, Mods::default());
    settle(&mut rt);
    assert_eq!(rt.state.chat.draft.text, "/compact ");
    assert!(!has(&rt, "slash-menu"), "Tab closes the menu");
    let hint = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("slash-ghost")).and_then(|e| e.text);
    assert_eq!(hint.as_deref(), Some("<optional custom summarization instructions>"));
    type_text(&mut rt, "x");
    settle(&mut rt);
    assert!(!has(&rt, "slash-ghost"), "the hint goes once the box holds more");
    for _ in 0.."/compact x".len() {
        press(&mut rt, Key::Backspace, Mods::default());
    }
    type_text(&mut rt, "/cos");
    settle(&mut rt);
    click(&mut rt, "slash:cost");
    assert_eq!(sends(&backend), ["/cost"]);
    assert_eq!(focused(&rt).as_deref(), Some("composer"), "the press left the caret in the box");
}

#[test]
fn the_model_menu_picks_by_a_press_and_by_a_number_after_the_chip_opens_it() {
    let (backend, mut rt) = command_session();
    press(&mut rt, Key::Text("p".into()), Mods { alt: true, ..Mods::default() });
    settle(&mut rt);
    assert!(has(&rt, "model-menu") && has(&rt, "model-more"), "five rows, then More models");
    click(&mut rt, "model-row-1");
    assert!(!has(&rt, "model-menu"), "a pick closes the menu");
    assert_eq!(models_set(&backend), [Some("claude-sonnet-4-5".to_owned())]);
    click(&mut rt, "model-chip");
    settle(&mut rt);
    assert!(has(&rt, "model-menu"), "the chip opens it");
    assert_eq!(focused(&rt).as_deref(), Some("composer"), "with the box focused, whose keys it takes");
    press(&mut rt, Key::Text("3".into()), Mods::default());
    settle(&mut rt);
    assert_eq!(models_set(&backend).last().cloned().flatten().as_deref(), Some("claude-haiku-4-5"));
    assert_eq!(rt.state.chat.draft.text, "", "the number never reached the box");
}

#[test]
fn the_keys_sheet_shows_the_pane_keys_and_esc_closes_it() {
    let (_backend, mut rt) = command_session();
    cmd(&mut rt, '/');
    settle(&mut rt);
    assert!(has(&rt, "keys-sheet") && has(&rt, "keys-row:⌥P"));
    escape(&mut rt);
    settle(&mut rt);
    assert!(!has(&rt, "keys-sheet") && !rt.state.chat.keys_open);
}

/// A session never hosted borrows its provider's cached list: Claude's own commands and every one of Agy's (its ACP
/// list names no folder's), never only the client's /model.
#[test]
fn a_session_never_hosted_offers_its_providers_own_commands() {
    let Some(backend) = FakeBackend::scenario("slash-output").map(Arc::new) else { panic!("no slash-output") };
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(&ns(0xc02)));
    type_text(&mut rt, "/");
    settle(&mut rt);
    let names: Vec<String> = rt.state.slash_rows().into_iter().map(|r| r.name).collect();
    assert!(names.iter().any(|n| n == "compact") && names.iter().any(|n| n == "review"), "{names:?}");

    let Some(backend) = FakeBackend::scenario("agy-streaming").map(Arc::new) else { panic!("no agy-streaming") };
    let mut rt = runtime_on(Arc::clone(&backend));
    let hosted = super::hosted(&rt);
    show(&mut rt, &hosted);
    settle(&mut rt);
    let own: Vec<String> = rt.state.slash_rows().into_iter().map(|r| r.name).collect();
    let info = rt.state.chat().and_then(|c| c.info.clone()).unwrap_or_else(|| panic!("agy said what it has"));
    let borrowed = ccm_ui::chat::slash::list(Some(&info), false).map(|l| l.rows.into_iter().map(|r| r.name).collect::<Vec<_>>());
    assert_eq!(borrowed, Some(own.clone()), "a borrowed Agy list offers all of it: {own:?}");
    assert!(own.len() > 1, "more than the client's /model: {own:?}");
}
