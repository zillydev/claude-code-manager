//! What hangs over the dock, by real input: the `/` menu's rows run on a press and Tab leaves the argument hint after
//! the caret until the box holds more; the model menu picks a row by a press or a number (the chip opening it with
//! the box focused, so the number reaches it) and hangs over the chip however tall the box, its max note keeping room
//! only while a shown row is on max; the ⌘/ sheet closes on Esc.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_domain::backend::chat::ChatCommand;
use ccm_ui::State;
use ccm_ui::tokens::size::MENU_GAP;
use rune::{Key, Mods, Runtime};

use super::{chats, sends, show};
use crate::session_rows::ns;
use crate::support::{click, cmd, escape, focused, press, rect, runtime_on, settle, sid, type_text};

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
fn the_model_menu_opens_over_its_chip_however_tall_the_box() {
    let (_backend, mut rt) = command_session();
    type_text(&mut rt, &["A draft that runs on."; 12].join("\n"));
    settle(&mut rt);
    click(&mut rt, "model-chip");
    settle(&mut rt);
    let ([mx, my, _, mh], [cx, cy, ..], [_, by, ..]) = (rect(&rt, "model-menu"), rect(&rt, "model-chip"), rect(&rt, "composer-box"));
    assert!((my + mh - (cy - MENU_GAP)).abs() < 1.0 && (mx - cx).abs() < 1.0, "a gap over the chip: menu y {my} h {mh}, chip y {cy}");
    assert!(my + mh > by, "over the tall box, not above it: menu foot {}, box top {by}", my + mh);
    escape(&mut rt);
    cmd(&mut rt, 'a');
    type_text(&mut rt, "/co");
    settle(&mut rt);
    let ([_, sy, _, sh], [_, by, ..]) = (rect(&rt, "slash-menu"), rect(&rt, "composer-box"));
    assert!((sy + sh - (by - MENU_GAP)).abs() < 1.0, "the / menu still hangs over the box: foot {}, box top {by}", sy + sh);
}

#[test]
fn the_max_note_keeps_room_only_while_a_shown_row_is_on_max() {
    let (_backend, mut rt) = command_session();
    click(&mut rt, "model-chip");
    settle(&mut rt);
    assert!(!has(&rt, "model-max"), "no row shows max, so no blank room under Effort");
    let Some(at) = rt.state.model_rows().0.iter().position(|r| r.efforts.iter().any(|e| e == "max")) else { panic!("no max row") };
    assert_eq!(rt.state.chat.model.as_ref().and_then(|m| m.active), Some(0), "opened on the session's row");
    // Keys, not the pointer: the note's line grows the menu upward under a resting pointer.
    for _ in 0..at {
        press(&mut rt, Key::Down, Mods::default());
    }
    for _ in 0..5 {
        press(&mut rt, Key::Right, Mods::default());
    }
    settle(&mut rt);
    let note =
        |rt: &Runtime<State>| rt.elements().into_iter().find(|e| e.key.as_deref() == Some("model-max") && !e.exiting).map(|e| e.opacity);
    assert_eq!(note(&rt), Some(1.0), "stepped to max, the note shows");
    let tall = rect(&rt, "model-menu")[3];
    for _ in 0..at {
        press(&mut rt, Key::Up, Mods::default());
    }
    settle(&mut rt);
    assert_eq!(note(&rt), Some(0.0), "a row off max keeps the note's room, unseen");
    assert_eq!(rect(&rt, "model-menu")[3], tall, "so the menu keeps its height");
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

#[test]
fn the_slash_rows_show_no_tooltip_and_describe_their_keys_for_assistive_tech() {
    let (_, mut rt) = command_session();
    type_text(&mut rt, "/co");
    settle(&mut rt);
    let rows: Vec<_> = rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("slash:"))).collect();
    assert!(!rows.is_empty(), "the menu lists commands");
    for e in &rows {
        assert_eq!(e.help, None, "{:?} shows no tooltip", e.key);
    }
    let compact = rows.iter().find(|e| e.key.as_deref() == Some("slash:compact")).and_then(|e| e.description.as_deref());
    assert_eq!(compact, Some("/compact: Enter runs it, Tab completes it"));
}
