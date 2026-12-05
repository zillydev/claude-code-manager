//! Claude's ultracode toggle in the model menu, by real input: U or a press stages it, a pick sends it after any effort
//! and stores it in the session's pick only, the chip says so, and the first send replays it to the host it starts; an
//! open menu follows what the host says until U stages a change, and the pick follows the CLI's own word. Agy's menu
//! never offers it, so U goes on to the box.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_domain::Provider;
use ccm_domain::backend::chat::{Applied, ChatCommand, ChatEvent};
use ccm_domain::backend::composer::default_key;
use ccm_ui::State;
use rune::{Key, Mods, Runtime};

use super::{box_text, chats, enter, hosted, option_p, show, until};
use crate::session_rows::ns;
use crate::support::{click, press, runtime_on, second_window, settle, sid, type_text};

fn has(rt: &Runtime<State>, key: &str) -> bool {
    rt.find(key).is_some()
}

fn u(rt: &mut Runtime<State>) {
    press(rt, Key::Text("u".into()), Mods::default());
    settle(rt);
}

fn toggles(backend: &FakeBackend) -> Vec<bool> {
    chats(backend)
        .into_iter()
        .filter_map(|(_, c)| match c {
            ChatCommand::SetUltracode { on } => Some(on),
            _ => None,
        })
        .collect()
}

/// Opens ⌥P on `id` in `slash-output` (0xc01 runs a host, 0xc02 never ran one), stages ultracode by U and a press and
/// picks the first row by its number.
fn pick_ultracode(id: u32) -> (Arc<FakeBackend>, Runtime<State>) {
    let Some(backend) = FakeBackend::scenario("slash-output").map(Arc::new) else { panic!("no slash-output") };
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(&ns(id)));
    option_p(&mut rt);
    settle(&mut rt);
    assert!(has(&rt, "model-ultracode") && has(&rt, "ultracode-off"), "offered, off");
    u(&mut rt);
    assert!(has(&rt, "ultracode-on") && has(&rt, "model-menu"), "U flips it and the menu stays");
    click(&mut rt, "model-ultracode");
    assert!(has(&rt, "ultracode-off"), "so does a press on its row");
    u(&mut rt);
    assert_eq!(box_text(&rt), "", "U never reached the box");
    assert!(toggles(&backend).is_empty(), "staged, not sent");
    press(&mut rt, Key::Text("1".into()), Mods::default());
    settle(&mut rt);
    assert!(!has(&rt, "model-menu"));
    assert_eq!(toggles(&backend), [true]);
    let doc = backend.composer_doc();
    assert_eq!(doc.picks.get(sid(&ns(id)).as_str()).and_then(|p| p.ultracode), Some(true), "the session's pick holds it");
    let default = doc.picks.get(&default_key(Provider::Claude));
    assert!(default.is_some_and(|p| p.ultracode.is_none()), "never saved as the default: {default:?}");
    (backend, rt)
}

fn host_says(rt: &Runtime<State>, on: bool) -> bool {
    rt.state.chat().is_some_and(|c| c.hosted() && c.settings.ultracode == Some(on))
}

fn host_says_on(rt: &Runtime<State>) -> bool {
    host_says(rt, true)
}

fn picked(backend: &FakeBackend, id: u32) -> Option<bool> {
    backend.composer_doc().picks.get(sid(&ns(id)).as_str()).and_then(|p| p.ultracode)
}

#[test]
fn a_running_host_is_told_and_the_chip_shows_what_it_says() {
    let (_backend, mut rt) = pick_ultracode(0xc01);
    until(&mut rt, "the running host turns ultracode on", host_says_on);
    assert!(rt.state.chat_chip(false).ends_with(" · ultracode"), "{}", rt.state.chat_chip(false));
    assert!(!rt.state.chat_chip(true).contains("ultracode"), "the model alone when narrow");
}

#[test]
fn a_session_with_no_host_shows_its_pick_and_its_first_send_starts_the_host_with_it() {
    let (backend, mut rt) = pick_ultracode(0xc02);
    assert!(rt.state.chat_chip(false).ends_with(" · ultracode"), "the pick's: {}", rt.state.chat_chip(false));
    type_text(&mut rt, "hello");
    enter(&mut rt);
    assert_eq!(toggles(&backend), [true, true], "the first send replays the pick ahead of the prompt: {:?}", chats(&backend));
    until(&mut rt, "the host started with ultracode on", host_says_on);
}

#[test]
fn agys_model_menu_never_offers_ultracode_so_u_is_typing() {
    let Some(backend) = FakeBackend::scenario("agy-streaming").map(Arc::new) else { panic!("no agy-streaming") };
    let mut rt = runtime_on(Arc::clone(&backend));
    let agy = hosted(&rt);
    show(&mut rt, &agy);
    option_p(&mut rt);
    settle(&mut rt);
    assert!(has(&rt, "model-menu") && !has(&rt, "model-ultracode"));
    u(&mut rt);
    assert!(!has(&rt, "model-menu") && box_text(&rt) == "u", "the menu closes and the key lands in the box");
    assert!(toggles(&backend).is_empty());
}

#[test]
fn a_menu_open_in_another_window_follows_the_host_and_its_pick_never_undoes_the_change() {
    let Some(backend) = FakeBackend::scenario("slash-output").map(Arc::new) else { panic!("no slash-output") };
    let id = sid(&ns(0xc01));
    let mut main = runtime_on(Arc::clone(&backend));
    show(&mut main, &id);
    let (_, mut other) = second_window(&main, Some(id.clone()));
    settle(&mut other);
    click(&mut other, "composer");
    option_p(&mut other);
    settle(&mut other);
    assert!(has(&other, "ultracode-off"), "the other window's menu opens with it off");

    option_p(&mut main);
    settle(&mut main);
    u(&mut main);
    enter(&mut main);
    until(&mut other, "the host turns ultracode on", host_says_on);
    settle(&mut other);
    assert!(has(&other, "model-menu") && has(&other, "ultracode-on"), "the open menu draws what answers now");
    enter(&mut other);
    settle(&mut other);
    assert!(!has(&other, "model-menu"));
    assert_eq!(toggles(&backend), [true], "an Enter that never touched U sends no ultracode: {:?}", chats(&backend));
    assert_eq!(picked(&backend, 0xc01), Some(true), "nor stores one over the other window's");
}

#[test]
fn an_ultracode_the_cli_turns_off_is_what_the_sessions_pick_keeps() {
    let (backend, mut rt) = pick_ultracode(0xc01);
    until(&mut rt, "the running host turns ultracode on", host_says_on);
    let id = sid(&ns(0xc01));
    let applied = rt.state.chat().map(|c| c.settings.clone()).unwrap_or_default();
    // What the re-read after a typed `/effort ultracode off` says.
    let off = ChatEvent::Settings(Applied { ultracode: Some(false), ..applied });
    assert!(backend.hooks().inject_event(&id, off), "the CLI runs");
    until(&mut rt, "the host says off", |rt| host_says(rt, false));
    settle(&mut rt);
    assert_eq!(picked(&backend, 0xc01), Some(false), "a restart's replay asks for off");
    assert!(!rt.state.chat_chip(false).contains("ultracode"), "{}", rt.state.chat_chip(false));
}
