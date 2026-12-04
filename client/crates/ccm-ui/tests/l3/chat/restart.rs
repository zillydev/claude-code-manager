//! Queued prompts and picks across a restart: a second `FakeBackend` built from the first's stores
//! (`restart_seed`), as the next launch finds them. A quit and a CLI crash hand queued prompts back to the session's
//! box; an app crash leaves them in `pending.json`, which the next backend hands back the same way. A default model
//! pick made with ⌥P and a number goes out before another session's first prompt in the next run.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_core::fake::ScenarioData;
use ccm_domain::backend::chat::ChatCommand;
use ccm_ui::State;
use rune::{Key, Mods, Runtime};

use super::until;
use super::{box_text, chats, enter, hosted, quit, settled, show};
use super::{crash, queued_texts};
use crate::support::{data, runtime_on, settle, sid, type_text};
use crate::transcript::first_idle;

/// What the next launch finds: `name`'s sessions and files with `backend`'s stores, and none of its turns started.
fn next_run(backend: &FakeBackend, name: &str) -> Arc<FakeBackend> {
    let seed = backend.restart_seed(ScenarioData { live: Vec::new(), ..data(name) });
    Arc::new(FakeBackend::from_data(seed))
}

#[test]
fn a_quit_hands_the_queued_prompts_to_the_box_of_the_next_run() {
    let Some(backend) = FakeBackend::scenario("queued-three").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = hosted(&rt);
    show(&mut rt, &id);
    let texts = queued_texts(&rt);
    assert_eq!(texts.len(), 3);
    quit(&mut rt);

    let mut rt = runtime_on(next_run(&backend, "queued-three"));
    show(&mut rt, &id);
    settle(&mut rt);
    assert_eq!(box_text(&rt), texts.join("\n\n"), "each queued prompt, oldest first");
}

#[test]
fn a_cli_crash_hands_the_queued_prompts_to_the_box_and_says_so() {
    let Some(backend) = FakeBackend::scenario("queued-three").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = hosted(&rt);
    show(&mut rt, &id);
    let texts = queued_texts(&rt);
    assert!(backend.hooks().inject_exit(&id, crash()), "the CLI runs");
    until(&mut rt, "the prompts are back", |rt| !box_text(rt).is_empty());
    settle(&mut rt);
    assert_eq!(box_text(&rt), texts.join("\n\n"));
    assert!(crate::support::elements(&rt).has("chat-notice"), "the crash's notice shows");
    assert!(queued_texts(&rt).is_empty(), "nothing is left in the tray");
}

#[test]
fn a_cli_crash_while_no_window_shows_its_session_keeps_the_prompts_for_the_next_run() {
    let Some(backend) = FakeBackend::scenario("queued-three").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = hosted(&rt);
    let texts: Vec<String> = backend.pending().get(&id).map(|p| p.iter().map(|(_, t)| t.clone()).collect()).unwrap_or_default();
    assert_eq!(texts.len(), 3, "the queued prompts, pending");
    assert!(rt.state.active_id().is_none(), "no window shows the session");
    assert!(backend.hooks().inject_exit(&id, crash()), "the CLI runs");
    settled(&backend, &mut rt, &id);
    until(&mut rt, "the prompts are kept", |_| !backend.returned().is_empty() || !backend.composer_doc().draft(id.as_str()).is_empty());
    quit(&mut rt);

    let mut rt = runtime_on(next_run(&backend, "queued-three"));
    show(&mut rt, &id);
    settle(&mut rt);
    assert_eq!(box_text(&rt), texts.join("\n\n"));
}

#[test]
fn an_app_crash_leaves_unsent_prompts_pending_and_the_next_run_hands_them_back() {
    let Some(backend) = FakeBackend::scenario("queued-three").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = hosted(&rt);
    show(&mut rt, &id);
    type_text(&mut rt, "And one more.");
    enter(&mut rt);
    until(&mut rt, "the box's prompt queues", |rt| queued_texts(rt).len() == 4);
    let texts = queued_texts(&rt);
    let pending: Vec<String> = backend.pending().get(&id).map(|p| p.iter().map(|(_, t)| t.clone()).collect()).unwrap_or_default();
    assert_eq!(pending, texts, "written ahead of the CLI");
    // No quit: the app is gone with the prompts still pending.
    let mut rt = runtime_on(next_run(&backend, "queued-three"));
    show(&mut rt, &id);
    settle(&mut rt);
    assert_eq!(box_text(&rt), texts.join("\n\n"));
}

#[test]
fn a_default_pick_made_with_option_p_goes_out_before_another_sessions_first_prompt_next_run() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = sid(first_idle());
    show(&mut rt, &id);
    // The model list is the CLI's own, so a first prompt starts it.
    type_text(&mut rt, "warm up");
    enter(&mut rt);
    settled(&backend, &mut rt, &id);
    press_option_p(&mut rt);
    crate::support::press(&mut rt, Key::Text("2".into()), Mods::default());
    assert!(rt.state.chat.model.is_none(), "a number picks and closes the menu");
    let picked = |b: &FakeBackend| b.composer_doc().picks.get("default:claude").and_then(|p| p.model.clone());
    until(&mut rt, "the store has the pick", |_| picked(&backend).is_some());
    assert_eq!(picked(&backend).as_deref(), Some("claude-sonnet-4-5"), "saved as Claude's default");
    quit(&mut rt);

    let again = next_run(&backend, "idle");
    let mut rt = runtime_on(Arc::clone(&again));
    let other = sid(ccm_core::fake::SESSION_IDS[1]);
    show(&mut rt, &other);
    assert!(rt.state.chat_chip(false).contains("sonnet-4-5"), "the chip names the default: {}", rt.state.chat_chip(false));
    type_text(&mut rt, "Go.");
    enter(&mut rt);
    let sent: Vec<ChatCommand> =
        chats(&again).into_iter().map(|(_, c)| c).filter(|c| !matches!(c, ChatCommand::TakeReturned | ChatCommand::Snapshot)).collect();
    let model = ChatCommand::SetModel { model: Some("claude-sonnet-4-5".into()) };
    assert!(matches!(sent.as_slice(), [m, .., ChatCommand::Send { text, .. }] if *m == model && text == "Go."), "{sent:?}");
}

fn press_option_p(rt: &mut Runtime<State>) {
    crate::support::press(rt, Key::Text("p".into()), Mods { alt: true, ..Mods::default() });
}
